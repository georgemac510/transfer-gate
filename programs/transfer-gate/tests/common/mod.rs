//! Shared setup. Tests run the compiled program and the real Token-2022
//! program inside LiteSVM, a small Solana engine that needs no network.
#![allow(dead_code)]

use anchor_lang::{
    prelude::Pubkey,
    solana_program::{instruction::Instruction, system_program},
    AccountDeserialize, InstructionData, ToAccountMetas,
};
use litesvm::LiteSVM;
use solana_instruction_error::InstructionError;
use solana_keypair::Keypair;
use solana_message::{AccountMeta, Message, VersionedMessage};
use solana_signer::Signer;
use solana_transaction::versioned::VersionedTransaction;
use solana_transaction_error::TransactionError;
use spl_token_2022_interface::{
    extension::{
        default_account_state, permissioned_burn, transfer_hook, ExtensionType, StateWithExtensions,
    },
    instruction as token_ix,
    state::{Account, AccountState, Mint},
};
use transfer_gate::{GateError, APPROVAL_SEED, EXTRA_METAS_SEED, GATE_SEED};

pub const TOKEN: Pubkey = spl_token_2022_interface::ID;
pub const DECIMALS: u8 = 2;

/// Extra Token-2022 features to switch on beside the hook.
#[derive(Clone, Copy, Default)]
pub struct Features {
    pub permanent_delegate: bool,
    pub permissioned_burn: bool,
    pub start_frozen: bool,
}

pub struct World {
    pub svm: LiteSVM,
    pub issuer: Keypair,
    pub mint: Pubkey,
}

pub type Outcome = Result<(), TransactionError>;

impl World {
    /// A mint with the hook attached and the gate already set up.
    pub fn new(features: Features) -> Self {
        let mut world = Self::without_gate(features, Some(transfer_gate::ID));
        let issuer = world.issuer.insecure_clone();
        world.initialize_gate(&issuer).unwrap();
        world
    }

    pub fn without_gate(features: Features, hook: Option<Pubkey>) -> Self {
        let mut svm = LiteSVM::new();
        let program = include_bytes!(concat!(
            env!("CARGO_TARGET_TMPDIR"),
            "/../deploy/transfer_gate.so"
        ));
        svm.add_program(transfer_gate::ID, program).unwrap();
        let issuer = Keypair::new();
        svm.airdrop(&issuer.pubkey(), 10_000_000_000).unwrap();
        let mint = Keypair::new();
        let mut world = World {
            svm,
            issuer: issuer.insecure_clone(),
            mint: mint.pubkey(),
        };

        // Extensions must be added before the mint itself is initialized.
        let (key, admin) = (mint.pubkey(), issuer.pubkey());
        let mut kinds = vec![ExtensionType::TransferHook];
        let mut setup = vec![transfer_hook::instruction::initialize(&TOKEN, &key, Some(admin), hook)];
        if features.permanent_delegate {
            kinds.push(ExtensionType::PermanentDelegate);
            setup.push(token_ix::initialize_permanent_delegate(&TOKEN, &key, &admin));
        }
        if features.permissioned_burn {
            kinds.push(ExtensionType::PermissionedBurn);
            setup.push(permissioned_burn::instruction::initialize(&TOKEN, &key, &admin));
        }
        if features.start_frozen {
            kinds.push(ExtensionType::DefaultAccountState);
            setup.push(default_account_state::instruction::initialize_default_account_state(
                &TOKEN, &key, &AccountState::Frozen,
            ));
        }
        setup.push(token_ix::initialize_mint2(&TOKEN, &key, &admin, Some(&admin), DECIMALS));

        let size = ExtensionType::try_calculate_account_len::<Mint>(&kinds).unwrap();
        let mut ixs = vec![world.create_account(&key, size)];
        ixs.extend(setup.into_iter().map(Result::unwrap));
        world.send(&ixs, &[&issuer, &mint]).unwrap();
        world
    }

    fn create_account(&self, key: &Pubkey, size: usize) -> Instruction {
        let rent = self.svm.minimum_balance_for_rent_exemption(size);
        solana_system_interface::instruction::create_account(
            &self.issuer.pubkey(), key, rent, size as u64, &TOKEN,
        )
    }

    /// The first signer pays the fee.
    pub fn send(&mut self, ixs: &[Instruction], signers: &[&Keypair]) -> Outcome {
        self.svm.expire_blockhash();
        let hash = self.svm.latest_blockhash();
        let message = Message::new_with_blockhash(ixs, Some(&signers[0].pubkey()), &hash);
        let tx =
            VersionedTransaction::try_new(VersionedMessage::Legacy(message), signers).unwrap();
        self.svm.send_transaction(tx).map(|_| ()).map_err(|e| e.err)
    }

    // ---- addresses

    pub fn gate(&self) -> Pubkey {
        pda(&[GATE_SEED, self.mint.as_ref()])
    }
    pub fn extra_metas(&self) -> Pubkey {
        pda(&[EXTRA_METAS_SEED, self.mint.as_ref()])
    }
    pub fn approval(&self, wallet: &Pubkey) -> Pubkey {
        pda(&[APPROVAL_SEED, self.mint.as_ref(), wallet.as_ref()])
    }

    // ---- gate actions

    pub fn initialize_gate(&mut self, authority: &Keypair) -> Outcome {
        let ix = Instruction::new_with_bytes(
            transfer_gate::ID,
            &transfer_gate::instruction::Initialize {}.data(),
            transfer_gate::accounts::Initialize {
                authority: authority.pubkey(),
                mint: self.mint,
                gate: self.gate(),
                extra_metas: self.extra_metas(),
                token_program: TOKEN,
                system_program: system_program::ID,
            }
            .to_account_metas(None),
        );
        self.send(&[ix], &[authority])
    }

    pub fn approve_as(&mut self, authority: &Keypair, wallet: &Pubkey) -> Outcome {
        let ix = Instruction::new_with_bytes(
            transfer_gate::ID,
            &transfer_gate::instruction::Approve { wallet: *wallet }.data(),
            transfer_gate::accounts::Approve {
                authority: authority.pubkey(),
                gate: self.gate(),
                approval: self.approval(wallet),
                system_program: system_program::ID,
            }
            .to_account_metas(None),
        );
        self.send(&[ix], &[authority])
    }

    pub fn revoke_as(&mut self, authority: &Keypair, wallet: &Pubkey) -> Outcome {
        let ix = Instruction::new_with_bytes(
            transfer_gate::ID,
            &transfer_gate::instruction::Revoke {}.data(),
            transfer_gate::accounts::Revoke {
                authority: authority.pubkey(),
                gate: self.gate(),
                approval: self.approval(wallet),
            }
            .to_account_metas(None),
        );
        self.send(&[ix], &[authority])
    }

    pub fn approve(&mut self, wallet: &Pubkey) {
        let issuer = self.issuer.insecure_clone();
        self.approve_as(&issuer, wallet).unwrap();
    }

    pub fn revoke(&mut self, wallet: &Pubkey) {
        let issuer = self.issuer.insecure_clone();
        self.revoke_as(&issuer, wallet).unwrap();
    }

    // ---- token actions

    /// A funded wallet with a token account, like the ones wallet apps make.
    pub fn person(&mut self) -> Person {
        self.person_with_account(true)
    }

    /// `fixed_owner: false` makes the older kind that can be handed over.
    pub fn person_with_account(&mut self, fixed_owner: bool) -> Person {
        let wallet = Keypair::new();
        self.svm.airdrop(&wallet.pubkey(), 1_000_000_000).unwrap();
        let account = self.token_account(&wallet.pubkey(), fixed_owner);
        Person { wallet, account }
    }

    pub fn token_account(&mut self, owner: &Pubkey, fixed_owner: bool) -> Pubkey {
        let account = Keypair::new();
        let key = account.pubkey();
        let mut kinds = vec![ExtensionType::TransferHookAccount];
        let mut setup = vec![];
        if fixed_owner {
            kinds.push(ExtensionType::ImmutableOwner);
            setup.push(token_ix::initialize_immutable_owner(&TOKEN, &key).unwrap());
        }
        setup.push(token_ix::initialize_account3(&TOKEN, &key, &self.mint, owner).unwrap());
        let size = ExtensionType::try_calculate_account_len::<Account>(&kinds).unwrap();
        let mut ixs = vec![self.create_account(&key, size)];
        ixs.append(&mut setup);
        let issuer = self.issuer.insecure_clone();
        self.send(&ixs, &[&issuer, &account]).unwrap();
        key
    }

    pub fn mint_to(&mut self, person: &Person, amount: u64) -> Outcome {
        let issuer = self.issuer.insecure_clone();
        let ix = token_ix::mint_to(
            &TOKEN, &self.mint, &person.account, &issuer.pubkey(), &[], amount,
        )
        .unwrap();
        self.send(&[ix], &[&issuer])
    }

    /// `sender` is the owner, or a delegate such as the permanent delegate.
    pub fn transfer_as(
        &mut self, sender: &Keypair, from: &Pubkey, to: &Pubkey, amount: u64,
    ) -> Outcome {
        let owner = self.owner_of(to);
        let approval = self.approval(&owner);
        self.transfer_with_approval(sender, from, to, amount, approval)
    }

    /// Lets a test pass the wrong approval account on purpose.
    pub fn transfer_with_approval(
        &mut self, sender: &Keypair, from: &Pubkey, to: &Pubkey, amount: u64, approval: Pubkey,
    ) -> Outcome {
        let mut ix = token_ix::transfer_checked(
            &TOKEN, from, &self.mint, to, &sender.pubkey(), &[], amount, DECIMALS,
        )
        .unwrap();
        ix.accounts.extend([
            AccountMeta::new_readonly(approval, false),
            AccountMeta::new_readonly(transfer_gate::ID, false),
            AccountMeta::new_readonly(self.extra_metas(), false),
        ]);
        self.send(&[ix], &[sender])
    }

    pub fn transfer(&mut self, from: &Person, to: &Person, amount: u64) -> Outcome {
        self.transfer_as(&from.wallet, &from.account, &to.account, amount)
    }

    pub fn freeze(&mut self, account: &Pubkey) {
        let issuer = self.issuer.insecure_clone();
        let ix = token_ix::freeze_account(&TOKEN, account, &self.mint, &issuer.pubkey(), &[]);
        self.send(&[ix.unwrap()], &[&issuer]).unwrap();
    }

    pub fn thaw(&mut self, account: &Pubkey) {
        let issuer = self.issuer.insecure_clone();
        let ix = token_ix::thaw_account(&TOKEN, account, &self.mint, &issuer.pubkey(), &[]);
        self.send(&[ix.unwrap()], &[&issuer]).unwrap();
    }

    pub fn balance(&self, person: &Person) -> u64 {
        self.token_state(&person.account).amount
    }

    pub fn owner_of(&self, account: &Pubkey) -> Pubkey {
        self.token_state(account).owner
    }

    pub fn supply(&self) -> u64 {
        let data = self.svm.get_account(&self.mint).unwrap().data;
        StateWithExtensions::<Mint>::unpack(&data).unwrap().base.supply
    }

    fn token_state(&self, account: &Pubkey) -> Account {
        let data = self.svm.get_account(account).unwrap().data;
        StateWithExtensions::<Account>::unpack(&data).unwrap().base
    }

    pub fn gate_state(&self) -> transfer_gate::Gate {
        let data = self.svm.get_account(&self.gate()).unwrap().data;
        transfer_gate::Gate::try_deserialize(&mut data.as_slice()).unwrap()
    }
}

pub struct Person {
    pub wallet: Keypair,
    pub account: Pubkey,
}

impl Person {
    pub fn key(&self) -> Pubkey {
        self.wallet.pubkey()
    }
}

fn pda(seeds: &[&[u8]]) -> Pubkey {
    Pubkey::find_program_address(seeds, &transfer_gate::ID).0
}

/// Each failing test names the exact error, so it cannot pass by accident.
#[track_caller]
pub fn fails_with(outcome: Outcome, code: u32) {
    match outcome {
        Err(TransactionError::InstructionError(_, InstructionError::Custom(got))) => {
            assert_eq!(got, code, "failed with a different error")
        }
        other => panic!("expected error {code}, got {other:?}"),
    }
}

#[track_caller]
pub fn blocked_by_gate(outcome: Outcome, error: GateError) {
    fails_with(outcome, error.into());
}

#[track_caller]
pub fn blocked_by_token(outcome: Outcome, error: spl_token_2022_interface::error::TokenError) {
    fails_with(outcome, error as u32);
}

#[track_caller]
pub fn blocked_by_anchor(outcome: Outcome, error: anchor_lang::error::ErrorCode) {
    fails_with(outcome, error.into());
}

#[track_caller]
pub fn blocked_as_invalid_account(outcome: Outcome) {
    assert_eq!(
        outcome,
        Err(TransactionError::InstructionError(0, InstructionError::InvalidAccountData))
    );
}
