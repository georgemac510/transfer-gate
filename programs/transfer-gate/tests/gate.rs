//! The gate by itself: who can receive, and every way around it we tried.

mod common;

use anchor_lang::{error::ErrorCode, prelude::Pubkey};
use common::*;
use solana_keypair::Keypair;
use solana_signer::Signer;
use spl_token_2022_interface::instruction::{self as token_ix, AuthorityType};
use spl_tlv_account_resolution::error::AccountResolutionError;
use spl_transfer_hook_interface::instruction::execute_with_extra_account_metas;
use transfer_gate::GateError;

/// Alice is approved and holds 1,000. Bob has an account but no approval.
fn alice_and_bob() -> (World, Person, Person) {
    let mut w = World::new(Features::default());
    let alice = w.person();
    let bob = w.person();
    w.approve(&alice.key());
    w.mint_to(&alice, 1_000).unwrap();
    (w, alice, bob)
}

#[test]
fn setup_records_the_authority() {
    let w = World::new(Features::default());
    assert_eq!(w.gate_state().authority, w.issuer.pubkey());
    assert_eq!(w.gate_state().mint, w.mint);
}

#[test]
fn approved_wallet_can_receive() {
    let (mut w, alice, bob) = alice_and_bob();
    w.approve(&bob.key());
    w.transfer(&alice, &bob, 400).unwrap();
    assert_eq!((w.balance(&alice), w.balance(&bob)), (600, 400));
}

#[test]
fn unapproved_wallet_cannot_receive() {
    let (mut w, alice, bob) = alice_and_bob();
    blocked_by_gate(w.transfer(&alice, &bob, 400), GateError::WalletNotApproved);
    assert_eq!((w.balance(&alice), w.balance(&bob)), (1_000, 0));
}

#[test]
fn revoked_wallet_can_send_but_not_receive() {
    let (mut w, alice, bob) = alice_and_bob();
    w.approve(&bob.key());
    w.transfer(&alice, &bob, 400).unwrap();
    w.revoke(&bob.key());
    blocked_by_gate(w.transfer(&alice, &bob, 1), GateError::WalletNotApproved);
    w.transfer(&bob, &alice, 400).unwrap();
    assert_eq!(w.balance(&alice), 1_000);
}

#[test]
fn revoked_wallet_can_be_approved_again() {
    let (mut w, alice, bob) = alice_and_bob();
    w.approve(&bob.key());
    w.revoke(&bob.key());
    w.approve(&bob.key());
    w.transfer(&alice, &bob, 1).unwrap();
}

#[test]
fn cannot_borrow_someone_elses_approval() {
    let (mut w, alice, bob) = alice_and_bob();
    let alices = w.approval(&alice.key());
    let result = w.transfer_with_approval(&alice.wallet, &alice.account, &bob.account, 1, alices);
    // Token-2022 works out the right address itself and refuses the swap.
    fails_with(result, AccountResolutionError::IncorrectAccount as u32);
    assert_eq!(w.balance(&bob), 0);
}

#[test]
fn sending_sol_to_an_approval_address_does_not_approve_it() {
    let (mut w, alice, bob) = alice_and_bob();
    let approval = w.approval(&bob.key());
    w.svm.airdrop(&approval, 1_000_000_000).unwrap();
    blocked_by_gate(w.transfer(&alice, &bob, 1), GateError::WalletNotApproved);
    w.approve(&bob.key());
    w.transfer(&alice, &bob, 1).unwrap();
}

#[test]
fn receiver_account_must_have_a_fixed_owner() {
    let (mut w, alice, _) = alice_and_bob();
    let carol = w.person_with_account(false);
    w.approve(&carol.key());
    blocked_by_gate(w.transfer(&alice, &carol, 1), GateError::OwnerNotFixed);
}

#[test]
fn accepted_accounts_cannot_be_handed_to_someone_else() {
    let (mut w, alice, bob) = alice_and_bob();
    let ix = token_ix::set_authority(
        &TOKEN, &alice.account, Some(&bob.key()), AuthorityType::AccountOwner, &alice.key(), &[],
    )
    .unwrap();
    blocked_by_token(
        w.send(&[ix], &[&alice.wallet]),
        spl_token_2022_interface::error::TokenError::ImmutableOwner,
    );
}

#[test]
fn hook_cannot_be_called_outside_a_transfer() {
    let (mut w, alice, bob) = alice_and_bob();
    w.approve(&bob.key());
    let approval = w.approval(&bob.key());
    let ix = execute_with_extra_account_metas(
        &transfer_gate::ID, &alice.account, &w.mint, &bob.account, &alice.key(),
        &w.extra_metas(),
        &[solana_message::AccountMeta::new_readonly(approval, false)],
        1,
    );
    blocked_by_gate(w.send(&[ix], &[&alice.wallet]), GateError::NotTransferring);
}

#[test]
fn strangers_cannot_approve_or_revoke() {
    let (mut w, alice, bob) = alice_and_bob();
    blocked_by_gate(w.approve_as(&bob.wallet, &bob.key()), GateError::NotGateAuthority);
    blocked_by_gate(w.revoke_as(&bob.wallet, &alice.key()), GateError::NotGateAuthority);
}

#[test]
fn stranger_cannot_set_up_the_gate_first() {
    let mut w = World::without_gate(Features::default(), Some(transfer_gate::ID));
    let stranger = Keypair::new();
    w.svm.airdrop(&stranger.pubkey(), 1_000_000_000).unwrap();
    blocked_by_anchor(w.initialize_gate(&stranger), ErrorCode::ConstraintMintMintAuthority);
}

#[test]
fn mint_must_point_to_this_hook() {
    let mut w = World::without_gate(Features::default(), Some(Pubkey::new_unique()));
    let issuer = w.issuer.insecure_clone();
    blocked_by_anchor(
        w.initialize_gate(&issuer),
        ErrorCode::ConstraintMintTransferHookExtensionProgramId,
    );
}

#[test]
fn transfers_stay_blocked_until_the_gate_is_set_up() {
    let mut w = World::without_gate(Features::default(), Some(transfer_gate::ID));
    let (alice, bob) = (w.person(), w.person());
    w.mint_to(&alice, 10).unwrap();
    blocked_as_invalid_account(w.transfer(&alice, &bob, 1));
}
