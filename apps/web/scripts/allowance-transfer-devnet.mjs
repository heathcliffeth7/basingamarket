#!/usr/bin/env node

import fs from 'node:fs';
import process from 'node:process';
import {
  AccountRole,
  address,
  appendTransactionMessageInstructions,
  createKeyPairSignerFromBytes,
  createSolanaRpc,
  createSolanaRpcSubscriptions,
  createTransactionMessage,
  getAddressEncoder,
  getProgramDerivedAddress,
  getSignatureFromTransaction,
  getUtf8Encoder,
  pipe,
  sendAndConfirmTransactionFactory,
  setTransactionMessageFeePayerSigner,
  setTransactionMessageLifetimeUsingBlockhash,
  signTransactionMessageWithSigners
} from '@solana/kit';
import {
  findAssociatedTokenPda,
  TOKEN_PROGRAM_ADDRESS
} from '@solana-program/token';
import {
  isSolanaPubkey,
  parseTokenAmountToBaseUnits,
  resolveFilesystemPath
} from './setup-devnet-cash.mjs';

const DEFAULT_ENV_PATH = '../../.env';
const DEFAULT_RPC_URL = 'https://api.devnet.solana.com';
const DEFAULT_WS_URL = 'wss://api.devnet.solana.com';
const DEFAULT_DELEGATEE_KEYPAIR = '~/.config/solana/basingamarket-devnet-vault-owner.json';
const DEFAULT_SUBSCRIPTIONS_PROGRAM_ID = 'De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44';
const TRANSFER_FIXED_DISCRIMINATOR = 4;
const ADDRESS_ENCODER = getAddressEncoder();
const UTF8_ENCODER = getUtf8Encoder();

export function parseArgs(argv) {
  const options = {
    delegateeKeypair: DEFAULT_DELEGATEE_KEYPAIR,
    env: DEFAULT_ENV_PATH,
    rpcUrl: null,
    wsUrl: null,
    subscriptionsProgramId: DEFAULT_SUBSCRIPTIONS_PROGRAM_ID
  };

  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index];
    const next = argv[index + 1];
    if (flag === '--help' || flag === '-h') return { ...options, help: true };
    if (!flag?.startsWith('--')) throw new Error(`Unexpected argument: ${flag}`);
    if (!next || next.startsWith('--')) throw new Error(`Missing value for ${flag}`);

    if (flag === '--delegator') options.delegator = next;
    else if (flag === '--cash-mint') options.cashMint = next;
    else if (flag === '--receiver-token-account') options.receiverTokenAccount = next;
    else if (flag === '--delegatee-keypair') options.delegateeKeypair = next;
    else if (flag === '--subscriptions-program-id') options.subscriptionsProgramId = next;
    else if (flag === '--delegation-nonce') options.delegationNonce = parseUnsignedBigInt(next, flag);
    else if (flag === '--amount') options.amount = parseAmount(next);
    else if (flag === '--env') options.env = next;
    else if (flag === '--rpc-url') options.rpcUrl = next;
    else if (flag === '--ws-url') options.wsUrl = next;
    else throw new Error(`Unknown option: ${flag}`);
    index += 1;
  }

  if (!options.help) validateOptions(options);
  return options;
}

async function allowanceTransferDevnet(options) {
  const env = await loadEnvValues(options.env);
  const cashMint = options.cashMint ?? env.SOLANA_CASH_MINT;
  const rpcUrl = options.rpcUrl ?? env.SOLANA_RPC_URL ?? DEFAULT_RPC_URL;
  const wsUrl = options.wsUrl ?? env.SOLANA_WS_URL ?? DEFAULT_WS_URL;
  const subscriptionsProgramId = options.subscriptionsProgramId ?? env.SOLANA_SUBSCRIPTIONS_PROGRAM_ID ?? DEFAULT_SUBSCRIPTIONS_PROGRAM_ID;
  const delegatee = await loadKeypairSigner(options.delegateeKeypair);
  const mint = address(cashMint);
  const delegator = address(options.delegator);
  const receiverAta = address(options.receiverTokenAccount);
  const subscriptionsProgram = address(subscriptionsProgramId);
  const [delegatorAta] = await findAssociatedTokenPda({
    owner: delegator,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
    mint
  });
  const [subscriptionAuthority] = await getProgramDerivedAddress({
    programAddress: subscriptionsProgram,
    seeds: [
      UTF8_ENCODER.encode('SubscriptionAuthority'),
      ADDRESS_ENCODER.encode(delegator),
      ADDRESS_ENCODER.encode(mint)
    ]
  });
  const [delegationPda] = await getProgramDerivedAddress({
    programAddress: subscriptionsProgram,
    seeds: [
      UTF8_ENCODER.encode('delegation'),
      ADDRESS_ENCODER.encode(subscriptionAuthority),
      ADDRESS_ENCODER.encode(delegator),
      ADDRESS_ENCODER.encode(delegatee.address),
      u64Bytes(options.delegationNonce)
    ]
  });
  const [eventAuthority] = await getProgramDerivedAddress({
    programAddress: subscriptionsProgram,
    seeds: [UTF8_ENCODER.encode('event_authority')]
  });

  const rpc = createSolanaRpc(rpcUrl);
  const rpcSubscriptions = createSolanaRpcSubscriptions(wsUrl);
  const { value: latestBlockhash } = await rpc.getLatestBlockhash({ commitment: 'confirmed' }).send();
  const instructions = [
    {
      programAddress: subscriptionsProgram,
      accounts: [
        writable(delegationPda, false),
        readonly(subscriptionAuthority, false),
        writable(delegatorAta, false),
        writable(receiverAta, false),
        readonly(mint, false),
        readonly(TOKEN_PROGRAM_ADDRESS, false),
        readonly(delegatee.address, true),
        readonly(eventAuthority, false),
        readonly(subscriptionsProgram, false)
      ],
      data: transferFixedData({
        amount: options.amount,
        delegator,
        mint
      })
    }
  ];
  const message = pipe(
    createTransactionMessage({ version: 0 }),
    (transactionMessage) => setTransactionMessageFeePayerSigner(delegatee, transactionMessage),
    (transactionMessage) => setTransactionMessageLifetimeUsingBlockhash(latestBlockhash, transactionMessage),
    (transactionMessage) => appendTransactionMessageInstructions(instructions, transactionMessage)
  );
  const signedTransaction = await signTransactionMessageWithSigners(message);
  const sendAndConfirm = sendAndConfirmTransactionFactory({ rpc, rpcSubscriptions });
  await sendAndConfirm(signedTransaction, { commitment: 'confirmed' });

  return {
    signature: getSignatureFromTransaction(signedTransaction),
    delegator,
    delegatee: delegatee.address,
    delegationPda,
    sourceTokenAccount: delegatorAta,
    receiverTokenAccount: receiverAta,
    mint,
    amount: options.amount.toString()
  };
}

async function loadEnvValues(envPath) {
  const resolved = resolveFilesystemPath(envPath);
  if (!fs.existsSync(resolved)) return {};
  return parseEnvText(await fs.promises.readFile(resolved, 'utf8'));
}

function parseEnvText(text) {
  const values = {};
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith('#')) continue;
    const match = line.match(/^([A-Z0-9_]+)=(.*)$/);
    if (!match) continue;
    values[match[1]] = match[2].replace(/^['"]|['"]$/g, '');
  }
  return values;
}

async function loadKeypairSigner(keypairPath) {
  const resolved = resolveFilesystemPath(keypairPath);
  const bytes = JSON.parse(await fs.promises.readFile(resolved, 'utf8'));
  if (!Array.isArray(bytes) || bytes.length !== 64) {
    throw new Error(`${resolved} must point to a 64-byte Solana keypair JSON file`);
  }
  return createKeyPairSignerFromBytes(new Uint8Array(bytes));
}

function validateOptions(options) {
  const pubkeyFields = ['delegator', 'cashMint', 'receiverTokenAccount', 'subscriptionsProgramId'];
  for (const field of pubkeyFields) {
    if (!options[field] || !isSolanaPubkey(options[field])) {
      throw new Error(`--${kebab(field)} must be a valid Solana pubkey`);
    }
  }
  if (typeof options.delegationNonce !== 'bigint' || options.delegationNonce < 0n) {
    throw new Error('--delegation-nonce must be a non-negative integer');
  }
  if (typeof options.amount !== 'bigint' || options.amount <= 0n) {
    throw new Error('--amount must be a positive integer');
  }
}

function parseUnsignedBigInt(value, flag) {
  if (!/^\d+$/.test(value)) throw new Error(`${flag} must be a positive integer`);
  return BigInt(value);
}

function parseAmount(value) {
  return parseTokenAmountToBaseUnits(value);
}

function transferFixedData({ amount, delegator, mint }) {
  return concatBytes(
    new Uint8Array([TRANSFER_FIXED_DISCRIMINATOR]),
    u64Bytes(amount),
    ADDRESS_ENCODER.encode(delegator),
    ADDRESS_ENCODER.encode(mint)
  );
}

function u64Bytes(value) {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, value, true);
  return bytes;
}

function concatBytes(...parts) {
  const length = parts.reduce((sum, part) => sum + part.length, 0);
  const bytes = new Uint8Array(length);
  let offset = 0;
  for (const part of parts) {
    bytes.set(part, offset);
    offset += part.length;
  }
  return bytes;
}

function writable(pubkey, isSigner) {
  return {
    address: address(pubkey),
    role: isSigner ? AccountRole.WRITABLE_SIGNER : AccountRole.WRITABLE
  };
}

function readonly(pubkey, isSigner) {
  return {
    address: address(pubkey),
    role: isSigner ? AccountRole.READONLY_SIGNER : AccountRole.READONLY
  };
}

function kebab(value) {
  return value.replace(/[A-Z]/g, (letter) => `-${letter.toLowerCase()}`);
}

function printHelp() {
  console.log(`Usage:
  node scripts/allowance-transfer-devnet.mjs --delegator <wallet_pubkey> --cash-mint <mint> --receiver-token-account <vault_ata> --delegation-nonce <nonce> --amount <base_units>

Transfers BUSDC through the Solana Subscriptions fixed delegation program. The delegator must have created the fixed delegation before this script is run.`);
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  if (options.help) {
    printHelp();
    return;
  }

  const result = await allowanceTransferDevnet(options);
  console.log('Allowance transfer complete.');
  console.log(`Transaction: ${result.signature}`);
  console.log(`Delegation PDA: ${result.delegationPda}`);
  console.log(`Source token account: ${result.sourceTokenAccount}`);
  console.log(`Receiver token account: ${result.receiverTokenAccount}`);
  console.log(`Mint: ${result.mint}`);
  console.log(`Transferred base units: ${result.amount}`);
  console.log(`Delegator: ${result.delegator}`);
  console.log(`Delegatee: ${result.delegatee}`);
}

if (import.meta.url === `file://${process.argv[1]}`) {
  main().catch((error) => {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
  });
}
