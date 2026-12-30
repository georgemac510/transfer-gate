//! The hook together with Permanent Delegate, Permissioned Burn and freezing,
//! all on one mint. This is the mix a regulated token usually needs.

mod common;

use common::*;
use solana_signer::Signer;
use spl_token_2022_interface::{
    error::TokenError, extension::permissioned_burn, instruction as token_ix,
};
use transfer_gate::GateError;

const ALL: Features = Features {
    permanent_delegate: true,
    permissioned_burn: true,
    start_frozen: true,
};

/// Approve and unfreeze: the two steps to bring in a new holder.
fn onboard(w: &mut World) -> Person {
    let person = w.person();
    w.approve(&person.key());
    w.thaw(&person.account);
    person
}

#[test]
fn all_four_features_work_on_one_mint() {
    let mut w = World::new(ALL);
    let alice = onboard(&mut w);
    let bob = onboard(&mut w);
    w.mint_to(&alice, 1_000).unwrap();
    w.transfer(&alice, &bob, 250).unwrap();
    assert_eq!((w.balance(&alice), w.balance(&bob)), (750, 250));
}

#[test]
fn minting_skips_the_hook() {
    // Transfer hooks run on transfers only. The gate alone does not stop the
    // issuer from minting to a wallet that was never approved.
    let mut w = World::new(Features::default());
    let stranger = w.person();
    w.mint_to(&stranger, 500).unwrap();
    assert_eq!(w.balance(&stranger), 500);
}

#[test]
fn starting_frozen_closes_the_minting_gap() {
    let mut w = World::new(ALL);
    let stranger = w.person();
    blocked_by_token(w.mint_to(&stranger, 500), TokenError::AccountFrozen);
}

#[test]
fn frozen_holder_can_neither_send_nor_receive() {
    let mut w = World::new(ALL);
    let alice = onboard(&mut w);
    let bob = onboard(&mut w);
    w.mint_to(&alice, 100).unwrap();
    w.mint_to(&bob, 100).unwrap();
    w.freeze(&bob.account);
    blocked_by_token(w.transfer(&alice, &bob, 1), TokenError::AccountFrozen);
    blocked_by_token(w.transfer(&bob, &alice, 1), TokenError::AccountFrozen);
}

#[test]
fn issuer_can_recover_tokens_to_an_approved_wallet_only() {
    let mut w = World::new(ALL);
    let holder = onboard(&mut w);
    let treasury = w.person();
    w.thaw(&treasury.account);
    w.mint_to(&holder, 100).unwrap();
    let issuer = w.issuer.insecure_clone();

    // The hook applies to the permanent delegate too.
    let take = |w: &mut World| w.transfer_as(&issuer, &holder.account, &treasury.account, 100);
    blocked_by_gate(take(&mut w), GateError::WalletNotApproved);
    w.approve(&treasury.key());
    take(&mut w).unwrap();
    assert_eq!((w.balance(&holder), w.balance(&treasury)), (0, 100));
}

#[test]
fn frozen_tokens_must_be_thawed_before_recovery() {
    let mut w = World::new(ALL);
    let holder = onboard(&mut w);
    let treasury = onboard(&mut w);
    w.mint_to(&holder, 100).unwrap();
    w.freeze(&holder.account);
    let issuer = w.issuer.insecure_clone();
    let result = w.transfer_as(&issuer, &holder.account, &treasury.account, 100);
    blocked_by_token(result, TokenError::AccountFrozen);
    w.thaw(&holder.account);
    w.transfer_as(&issuer, &holder.account, &treasury.account, 100).unwrap();
}

#[test]
fn holder_cannot_burn_without_the_issuer() {
    let mut w = World::new(ALL);
    let holder = onboard(&mut w);
    w.mint_to(&holder, 100).unwrap();
    let burn =
        token_ix::burn(&TOKEN, &holder.account, &w.mint, &holder.key(), &[], 40).unwrap();
    blocked_by_token(w.send(&[burn], &[&holder.wallet]), TokenError::InvalidInstruction);
    assert_eq!((w.balance(&holder), w.supply()), (100, 100));
}

#[test]
fn redemption_needs_both_holder_and_issuer() {
    let mut w = World::new(ALL);
    let holder = onboard(&mut w);
    w.mint_to(&holder, 100).unwrap();
    let issuer = w.issuer.insecure_clone();
    let redeem = permissioned_burn::instruction::burn(
        &TOKEN, &holder.account, &w.mint, &issuer.pubkey(), &holder.key(), &[], 40,
    )
    .unwrap();
    w.send(&[redeem], &[&holder.wallet, &issuer]).unwrap();
    assert_eq!((w.balance(&holder), w.supply()), (60, 60));
}

#[test]
fn stranger_cannot_stand_in_for_the_issuer_on_a_burn() {
    let mut w = World::new(ALL);
    let holder = onboard(&mut w);
    let stranger = w.person();
    w.mint_to(&holder, 100).unwrap();
    let burn = permissioned_burn::instruction::burn(
        &TOKEN, &holder.account, &w.mint, &stranger.key(), &holder.key(), &[], 40,
    )
    .unwrap();
    blocked_as_invalid_account(w.send(&[burn], &[&holder.wallet, &stranger.wallet]));
    assert_eq!(w.supply(), 100);
}
