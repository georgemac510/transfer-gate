# Transfer Gate

A Solana Token-2022 transfer hook, written in Rust and Anchor, that only lets approved wallets receive a token. It shows the core control behind a regulated or real-world asset token, and tests it beside the other Token-2022 features such a token usually needs.

## How it works

Token-2022 calls this program in the middle of every transfer. The program looks for an approval account that belongs to the receiving wallet and the token. If there isn't one, it returns an error and the whole transfer is undone.

| Instruction | Who can call it | What it does |
| --- | --- | --- |
| `initialize` | The mint authority | Sets up the gate for one token |
| `approve` | The gate authority | Lets a wallet receive the token |
| `revoke` | The gate authority | Withdraws that approval |
| `transfer_hook` | Token-2022, during a transfer | Allows or blocks the transfer |

Only the receiver is checked. A holder whose approval is withdrawn can still send tokens back to an approved wallet.

## What the tests found

The tests run the compiled program against the Token-2022 program inside LiteSVM.

1. **Handing over an account skips the hook.** A token account can change owners with no transfer at all, so an approved wallet could pass its tokens to someone unapproved. This hook only accepts accounts whose owner can never change. Standard associated token accounts already meet that rule.
2. **Minting skips the hook.** The issuer can mint to a wallet that was never approved. Starting every account frozen closes that gap.
3. **The hook applies to the permanent delegate.** The issuer can recover tokens, but only to an approved wallet, so the treasury needs approval too.
4. **Frozen tokens can't be recovered directly.** The account has to be thawed first, even for the permanent delegate.
5. **Permissioned Burn needs two signatures.** A holder can't burn alone. Redemption takes both the holder and the issuer.

Transfer Hook, Permanent Delegate, Permissioned Burn and frozen-by-default accounts all work together on one mint.

## Run the tests

You need Rust, Anchor 1.2.2 and `cargo-build-sbf`.

```
anchor keys sync
anchor build
cargo test
```

`anchor keys sync` gives your copy its own program ID.

## Try it on devnet

You need Node.js 20 or newer and about 2 devnet SOL.

```
anchor deploy --provider.cluster devnet
npm install
npm run demo
```

The demo creates a new token, approves Alice but not Bob, sends tokens to Alice, and shows the transfer to Bob being blocked. It refuses to run on mainnet.

`npm install` reports known issues in packages used by Solana's own JavaScript libraries. They affect the demo script only, not the on-chain program.

## Limits

This is an example, and it has not been audited. Before real use:

1. Put the gate authority, mint authority and hook authority behind a multisig. Whoever holds the hook authority can point the token at a different hook and remove the gate.
2. Decide how the gate authority would be changed. This version has no way to do it.
3. Check that Permissioned Burn is live on the network you plan to use. The tests use the Token-2022 version bundled with LiteSVM, and a network may run an older one.
4. Test with the wallets and exchanges you need. Some don't support transfer hooks.
