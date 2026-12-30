//! Transfer Gate: a Token-2022 transfer hook that only lets approved wallets
//! receive a token.
//!
//! Token-2022 calls `transfer_hook` in the middle of every transfer. If the
//! hook returns an error, the whole transfer is undone.
//!
//! Only the receiver is checked. A holder whose approval is withdrawn can
//! still send tokens back to an approved wallet, but cannot receive more.

use anchor_lang::prelude::*;
use anchor_spl::token_2022::spl_token_2022::{
    extension::{
        immutable_owner::ImmutableOwner, transfer_hook::TransferHookAccount,
        BaseStateWithExtensions, StateWithExtensions,
    },
    state::Account as TokenAccountState,
};
use anchor_spl::token_2022::Token2022;
use anchor_spl::token_interface::{Mint, TokenAccount};
use spl_discriminator::SplDiscriminate;
use spl_tlv_account_resolution::{
    account::ExtraAccountMeta, seeds::Seed, state::ExtraAccountMetaList,
};
use spl_transfer_hook_interface::instruction::ExecuteInstruction;

declare_id!("Dhz4BmQxt5q6fscz6Z7sTYBSaj2upqwb8GuUtmoa3zRZ");

#[constant]
pub const GATE_SEED: &[u8] = b"gate";
#[constant]
pub const APPROVAL_SEED: &[u8] = b"approval";
/// This seed is fixed by the transfer hook standard. Wallets look for it.
#[constant]
pub const EXTRA_METAS_SEED: &[u8] = b"extra-account-metas";

/// Where a token account stores its owner: right after the 32-byte mint.
const TOKEN_ACCOUNT_OWNER_OFFSET: u8 = 32;

#[program]
pub mod transfer_gate {
    use super::*;

    /// Set up the gate for one mint. Only the mint authority can do this, and
    /// the mint must already point to this program as its transfer hook.
    pub fn initialize(ctx: Context<Initialize>) -> Result<()> {
        ctx.accounts.gate.set_inner(Gate {
            authority: ctx.accounts.authority.key(),
            mint: ctx.accounts.mint.key(),
            bump: ctx.bumps.gate,
        });

        // Tell wallets and Token-2022 which extra account the hook needs.
        let mut data = ctx.accounts.extra_metas.try_borrow_mut_data()?;
        ExtraAccountMetaList::init::<ExecuteInstruction>(&mut data, &extra_metas()?)?;
        Ok(())
    }

    /// Let a wallet receive the token.
    pub fn approve(ctx: Context<Approve>, wallet: Pubkey) -> Result<()> {
        ctx.accounts.approval.set_inner(Approval {
            mint: ctx.accounts.gate.mint,
            wallet,
        });
        emit!(ApprovalChanged {
            mint: ctx.accounts.gate.mint,
            wallet,
            approved: true,
        });
        Ok(())
    }

    /// Withdraw a wallet's approval. Closing the account is what revokes it.
    pub fn revoke(ctx: Context<Revoke>) -> Result<()> {
        emit!(ApprovalChanged {
            mint: ctx.accounts.gate.mint,
            wallet: ctx.accounts.approval.wallet,
            approved: false,
        });
        Ok(())
    }

    /// Called by Token-2022 during every transfer.
    #[instruction(discriminator = ExecuteInstruction::SPL_DISCRIMINATOR_SLICE)]
    pub fn transfer_hook(ctx: Context<TransferHook>, _amount: u64) -> Result<()> {
        // Token-2022 raises this flag only while a transfer is running, so
        // nobody can call the hook directly and pretend a transfer happened.
        {
            let info = ctx.accounts.source.to_account_info();
            let data = info.try_borrow_data()?;
            let source = StateWithExtensions::<TokenAccountState>::unpack(&data)?;
            let flag = source.get_extension::<TransferHookAccount>()?;
            require!(bool::from(flag.transferring), GateError::NotTransferring);
        }

        // Without a fixed owner, an approved wallet could receive tokens and
        // then hand the whole token account to someone who is not approved.
        {
            let info = ctx.accounts.destination.to_account_info();
            let data = info.try_borrow_data()?;
            let destination = StateWithExtensions::<TokenAccountState>::unpack(&data)?;
            require!(
                destination.get_extension::<ImmutableOwner>().is_ok(),
                GateError::OwnerNotFixed
            );
        }

        // The address was already checked by the seeds below. A real approval
        // is owned by this program; a missing or closed one is not.
        require_keys_eq!(
            *ctx.accounts.approval.owner,
            crate::ID,
            GateError::WalletNotApproved
        );
        Ok(())
    }
}

/// The hook needs one extra account: the receiver's approval. Its address is
/// worked out from accounts that are already in the transfer.
fn extra_metas() -> Result<Vec<ExtraAccountMeta>> {
    // Position in the hook's account list: 0 source, 1 mint, 2 destination.
    Ok(vec![ExtraAccountMeta::new_with_seeds(
        &[
            Seed::Literal {
                bytes: APPROVAL_SEED.to_vec(),
            },
            Seed::AccountKey { index: 1 },
            Seed::AccountData {
                account_index: 2,
                data_index: TOKEN_ACCOUNT_OWNER_OFFSET,
                length: 32,
            },
        ],
        false, // not a signer
        false, // not writable
    )?])
}

#[derive(Accounts)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(
        mint::authority = authority,
        mint::token_program = token_program,
        extensions::transfer_hook::program_id = crate::ID,
    )]
    pub mint: InterfaceAccount<'info, Mint>,
    #[account(
        init,
        payer = authority,
        space = 8 + Gate::INIT_SPACE,
        seeds = [GATE_SEED, mint.key().as_ref()],
        bump
    )]
    pub gate: Account<'info, Gate>,
    /// CHECK: created here at a fixed address and filled in by the handler.
    #[account(
        init,
        payer = authority,
        space = ExtraAccountMetaList::size_of(1)?,
        owner = crate::ID,
        seeds = [EXTRA_METAS_SEED, mint.key().as_ref()],
        bump
    )]
    pub extra_metas: UncheckedAccount<'info>,
    pub token_program: Program<'info, Token2022>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(wallet: Pubkey)]
pub struct Approve<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(
        has_one = authority @ GateError::NotGateAuthority,
        seeds = [GATE_SEED, gate.mint.as_ref()],
        bump = gate.bump
    )]
    pub gate: Account<'info, Gate>,
    #[account(
        init,
        payer = authority,
        space = 8 + Approval::INIT_SPACE,
        seeds = [APPROVAL_SEED, gate.mint.as_ref(), wallet.as_ref()],
        bump
    )]
    pub approval: Account<'info, Approval>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Revoke<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(
        has_one = authority @ GateError::NotGateAuthority,
        seeds = [GATE_SEED, gate.mint.as_ref()],
        bump = gate.bump
    )]
    pub gate: Account<'info, Gate>,
    #[account(
        mut,
        close = authority,
        seeds = [APPROVAL_SEED, gate.mint.as_ref(), approval.wallet.as_ref()],
        bump
    )]
    pub approval: Account<'info, Approval>,
}

/// The first five accounts and their order are fixed by the standard.
#[derive(Accounts)]
pub struct TransferHook<'info> {
    #[account(token::mint = mint, token::token_program = Token2022::id())]
    pub source: InterfaceAccount<'info, TokenAccount>,
    pub mint: InterfaceAccount<'info, Mint>,
    #[account(token::mint = mint, token::token_program = Token2022::id())]
    pub destination: InterfaceAccount<'info, TokenAccount>,
    /// CHECK: the owner or delegate sending the tokens. Token-2022 has already
    /// checked their signature, and this hook gives them no extra power.
    pub sender: UncheckedAccount<'info>,
    /// CHECK: address checked by the seeds.
    #[account(seeds = [EXTRA_METAS_SEED, mint.key().as_ref()], bump)]
    pub extra_metas: UncheckedAccount<'info>,
    /// CHECK: may not exist, which means "not approved". Checked in the handler.
    #[account(
        seeds = [APPROVAL_SEED, mint.key().as_ref(), destination.owner.as_ref()],
        bump
    )]
    pub approval: UncheckedAccount<'info>,
}

/// One per mint. Records who may approve and revoke wallets.
#[account]
#[derive(InitSpace)]
pub struct Gate {
    pub authority: Pubkey,
    pub mint: Pubkey,
    pub bump: u8,
}

/// One per approved wallet per mint. If it exists, the wallet is approved.
#[account]
#[derive(InitSpace)]
pub struct Approval {
    pub mint: Pubkey,
    pub wallet: Pubkey,
}

#[event]
pub struct ApprovalChanged {
    pub mint: Pubkey,
    pub wallet: Pubkey,
    pub approved: bool,
}

#[error_code]
pub enum GateError {
    #[msg("The receiving wallet is not approved for this token")]
    WalletNotApproved,
    #[msg("The receiving token account must have a fixed owner")]
    OwnerNotFixed,
    #[msg("The hook can only run during a transfer")]
    NotTransferring,
    #[msg("Only the gate authority can approve or revoke wallets")]
    NotGateAuthority,
}
