// Walks through the gate on devnet with a brand new token:
//   1. create the token and set up the gate
//   2. approve Alice, but not Bob
//   3. send to Alice (works), then to Bob (blocked)
//
// Run with: npm run demo
// It pays with your Solana CLI wallet. Set RPC_URL to use another network.

import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import anchor from "@anchor-lang/core";
import {
  createAssociatedTokenAccountIdempotentInstruction,
  createInitializeMint2Instruction,
  createInitializeTransferHookInstruction,
  createMintToInstruction,
  createTransferCheckedWithTransferHookInstruction,
  ExtensionType,
  getAssociatedTokenAddressSync,
  getMintLen,
  TOKEN_2022_PROGRAM_ID,
} from "@solana/spl-token";
import {
  Connection,
  Keypair,
  PublicKey,
  sendAndConfirmTransaction,
  SystemProgram,
  Transaction,
  TransactionInstruction,
} from "@solana/web3.js";

const DECIMALS = 2;
const rpcUrl = process.env.RPC_URL ?? "https://api.devnet.solana.com";
const walletPath = process.env.WALLET ?? `${homedir()}/.config/solana/id.json`;

const connection = new Connection(rpcUrl, "confirmed");

// A script that spends from your wallet should never run on mainnet by mistake.
const MAINNET = "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d";
if ((await connection.getGenesisHash()) === MAINNET) {
  throw new Error("This demo is for devnet or a local validator, not mainnet.");
}

const issuer = Keypair.fromSecretKey(
  Uint8Array.from(JSON.parse(readFileSync(walletPath, "utf8"))),
);
const provider = new anchor.AnchorProvider(connection, new anchor.Wallet(issuer), {
  commitment: "confirmed",
});
const idl = JSON.parse(readFileSync("target/idl/transfer_gate.json", "utf8"));
const program = new anchor.Program(idl, provider);

const send = (instructions: TransactionInstruction[], signers: Keypair[] = []) =>
  sendAndConfirmTransaction(
    connection,
    new Transaction().add(...instructions),
    [issuer, ...signers],
    { commitment: "confirmed" },
  );

const onDevnet = rpcUrl.includes("devnet");
const show = (step: string, signature: string) =>
  console.log(
    `${step}\n  ${onDevnet ? `https://explorer.solana.com/tx/${signature}?cluster=devnet` : signature}`,
  );

// 1. Create the token, pointing it at the gate program, then set up the gate.
const mint = Keypair.generate();
const space = getMintLen([ExtensionType.TransferHook]);
await send(
  [
    SystemProgram.createAccount({
      fromPubkey: issuer.publicKey,
      newAccountPubkey: mint.publicKey,
      space,
      lamports: await connection.getMinimumBalanceForRentExemption(space),
      programId: TOKEN_2022_PROGRAM_ID,
    }),
    createInitializeTransferHookInstruction(
      mint.publicKey,
      issuer.publicKey,
      program.programId,
      TOKEN_2022_PROGRAM_ID,
    ),
    createInitializeMint2Instruction(
      mint.publicKey,
      DECIMALS,
      issuer.publicKey,
      null,
      TOKEN_2022_PROGRAM_ID,
    ),
  ],
  [mint],
);
const setup = await program.methods
  .initialize()
  .accounts({ authority: issuer.publicKey, mint: mint.publicKey })
  .rpc();
show(`Created token ${mint.publicKey.toBase58()} and set up its gate`, setup);

// 2. Give the issuer, Alice and Bob token accounts. Approve only Alice.
const alice = Keypair.generate().publicKey;
const bob = Keypair.generate().publicKey;
const accountOf = (owner: PublicKey) =>
  getAssociatedTokenAddressSync(mint.publicKey, owner, false, TOKEN_2022_PROGRAM_ID);

await send([
  ...[issuer.publicKey, alice, bob].map((owner) =>
    createAssociatedTokenAccountIdempotentInstruction(
      issuer.publicKey,
      accountOf(owner),
      owner,
      mint.publicKey,
      TOKEN_2022_PROGRAM_ID,
    ),
  ),
  createMintToInstruction(
    mint.publicKey,
    accountOf(issuer.publicKey),
    issuer.publicKey,
    1_000_00,
    [],
    TOKEN_2022_PROGRAM_ID,
  ),
]);
const [gate] = PublicKey.findProgramAddressSync(
  [Buffer.from("gate"), mint.publicKey.toBuffer()],
  program.programId,
);
const approved = await program.methods
  .approve(alice)
  .accountsPartial({ authority: issuer.publicKey, gate })
  .rpc();
show("Approved Alice, but not Bob", approved);

// 3. The library reads the gate's account list and adds what the hook needs.
const transferTo = async (owner: PublicKey) =>
  createTransferCheckedWithTransferHookInstruction(
    connection,
    accountOf(issuer.publicKey),
    mint.publicKey,
    accountOf(owner),
    issuer.publicKey,
    25_00n,
    DECIMALS,
    [],
    "confirmed",
    TOKEN_2022_PROGRAM_ID,
  );

show("Sent 25 tokens to Alice", await send([await transferTo(alice)]));

const attempt = new Transaction().add(await transferTo(bob));
attempt.feePayer = issuer.publicKey;
const { value } = await connection.simulateTransaction(attempt, [issuer]);
const blocked = value.logs?.some((line) => line.includes("WalletNotApproved"));
if (!blocked) {
  console.error(value.logs?.join("\n"));
  throw new Error("Expected the transfer to Bob to be blocked by the gate");
}
console.log("Tried to send 25 tokens to Bob: blocked, WalletNotApproved");
