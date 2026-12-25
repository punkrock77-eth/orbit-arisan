// OrbitArisan end-to-end testnet demo via the Stellar JS SDK.
// Deploys the contract, runs round 0 of a 3-member circle (the circle stays
// Active; run complete-circle.mjs to finish it), and writes public on-chain
// proof (contract ID + tx hashes) to ../testnet-proof.json. Refuses to
// overwrite an existing completed proof unless ORBIT_FORCE_PROOF_OVERWRITE=1.
// Secrets are read from ~/.stellar-orbit/*.secret and never printed.
// Testnet only.
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import {
  Address,
  Asset,
  BASE_FEE,
  Keypair,
  Networks,
  Operation,
  TransactionBuilder,
  nativeToScVal,
  rpc,
  scValToNative,
} from "@stellar/stellar-sdk";

const RPC_URL = process.env.STELLAR_RPC_URL || "https://soroban-testnet.stellar.org";
const server = new rpc.Server(RPC_URL);
const here = dirname(fileURLToPath(import.meta.url));
const CONTRIBUTION = 100_000_000n; // 10 XLM in stroops
const INTERVAL = 604_800n; // 7 days

function loadKeypair(name) {
  const secret = readFileSync(join(homedir(), ".stellar-orbit", `${name}.secret`), "utf8").trim();
  return Keypair.fromSecret(secret);
}

async function ensureFunded(kp) {
  try {
    await server.getAccount(kp.publicKey());
  } catch {
    const res = await fetch(`https://friendbot.stellar.org?addr=${kp.publicKey()}`);
    if (!res.ok) throw new Error(`Friendbot failed for ${kp.publicKey()}: ${res.status}`);
    console.log(`funded ${kp.publicKey()} via Friendbot`);
  }
}

async function submit(kp, operation, label) {
  const account = await server.getAccount(kp.publicKey());
  const tx = new TransactionBuilder(account, {
    fee: BASE_FEE,
    networkPassphrase: Networks.TESTNET,
  })
    .addOperation(operation)
    .setTimeout(120)
    .build();
  const sim = await server.simulateTransaction(tx);
  if (rpc.Api.isSimulationError(sim)) {
    throw new Error(`${label} simulation failed: ${sim.error}`);
  }
  const prepared = rpc.assembleTransaction(tx, sim).build();
  prepared.sign(kp);
  const sent = await server.sendTransaction(prepared);
  if (sent.status === "ERROR") {
    throw new Error(`${label} send failed: ${JSON.stringify(sent.errorResult)}`);
  }
  for (let i = 0; i < 40; i++) {
    await new Promise((r) => setTimeout(r, 2000));
    const got = await server.getTransaction(sent.hash);
    if (got.status === "SUCCESS") {
      console.log(`${label}: tx ${sent.hash}`);
      return { hash: sent.hash, returnValue: got.returnValue };
    }
    if (got.status === "FAILED") throw new Error(`${label} tx failed: ${sent.hash}`);
  }
  throw new Error(`${label} timed out waiting for confirmation`);
}

const addr = (a) => new Address(a).toScVal();
const u64 = (n) => nativeToScVal(BigInt(n), { type: "u64" });
const u32 = (n) => nativeToScVal(Number(n), { type: "u32" });
const i128 = (n) => nativeToScVal(BigInt(n), { type: "i128" });

async function invoke(kp, contractId, fn, args, label) {
  const { hash, returnValue } = await submit(
    kp,
    Operation.invokeContractFunction({ contract: contractId, function: fn, args }),
    label,
  );
  return { hash, value: returnValue ? scValToNative(returnValue) : null };
}

async function view(kp, contractId, fn, args) {
  const account = await server.getAccount(kp.publicKey());
  const tx = new TransactionBuilder(account, {
    fee: BASE_FEE,
    networkPassphrase: Networks.TESTNET,
  })
    .addOperation(Operation.invokeContractFunction({ contract: contractId, function: fn, args }))
    .setTimeout(120)
    .build();
  const sim = await server.simulateTransaction(tx);
  if (rpc.Api.isSimulationError(sim)) throw new Error(`${fn} simulation failed: ${sim.error}`);
  return scValToNative(sim.result.retval);
}

const proofPath = join(here, "..", "testnet-proof.json");
if (existsSync(proofPath) && process.env.ORBIT_FORCE_PROOF_OVERWRITE !== "1") {
  try {
    const existing = JSON.parse(readFileSync(proofPath, "utf8"));
    if (existing.finalState && existing.finalState.status === "Completed") {
      console.error(
        "testnet-proof.json already holds a completed proof " +
        `(contract ${existing.contractId}). Refusing to overwrite it; ` +
        "set ORBIT_FORCE_PROOF_OVERWRITE=1 if you really mean to replace it."
      );
      process.exit(1);
    }
  } catch { /* unreadable proof file: proceed and replace it */ }
}

const organizer = loadKeypair("orbit-organizer");
const member2 = loadKeypair("orbit-member2");
const member3 = loadKeypair("orbit-member3");
for (const kp of [organizer, member2, member3]) {
  console.log(`account ${kp.publicKey()}`);
  await ensureFunded(kp);
}

const wasm = readFileSync(join(here, "..", "target/wasm32v1-none/release/orbit_arisan.wasm"));
const upload = await submit(organizer, Operation.uploadContractWasm({ wasm }), "upload wasm");
const wasmHash = scValToNative(upload.returnValue);
console.log(`wasm hash ${Buffer.from(wasmHash).toString("hex")}`);

const create = await submit(
  organizer,
  Operation.createCustomContract({
    address: new Address(organizer.publicKey()),
    wasmHash,
  }),
  "create contract",
);
const contractId = Address.fromScVal(create.returnValue).toString();
console.log(`CONTRACT_ID=${contractId}`);

const tokenId = Asset.native().contractId(Networks.TESTNET);
console.log(`native XLM SAC=${tokenId}`);

const txs = { uploadWasm: upload.hash, createContract: create.hash };

const created = await invoke(
  organizer, contractId, "create_circle",
  [addr(organizer.publicKey()), addr(tokenId), i128(CONTRIBUTION), u32(3), u64(INTERVAL)],
  "create_circle",
);
const circleId = created.value;
txs.createCircle = created.hash;
console.log(`CIRCLE_ID=${circleId}`);

txs.joinMember2 = (await invoke(member2, contractId, "join", [u64(circleId), addr(member2.publicKey())], "join member2")).hash;
txs.joinMember3 = (await invoke(member3, contractId, "join", [u64(circleId), addr(member3.publicKey())], "join member3")).hash;
txs.start = (await invoke(organizer, contractId, "start_circle", [u64(circleId), addr(organizer.publicKey())], "start_circle")).hash;
txs.contributeOrganizer = (await invoke(organizer, contractId, "contribute", [u64(circleId), addr(organizer.publicKey())], "contribute organizer")).hash;
txs.contributeMember2 = (await invoke(member2, contractId, "contribute", [u64(circleId), addr(member2.publicKey())], "contribute member2")).hash;
txs.contributeMember3 = (await invoke(member3, contractId, "contribute", [u64(circleId), addr(member3.publicKey())], "contribute member3")).hash;

const before = await view(organizer, contractId, "get_circle", [u64(circleId)]);
console.log("state before payout:", JSON.stringify(before, (_, v) => (typeof v === "bigint" ? v.toString() : v)));

const payout = await invoke(organizer, contractId, "payout_round", [u64(circleId)], "payout_round");
txs.payoutRound0 = payout.hash;
console.log(`payout recipient=${payout.value}`);

const after = await view(organizer, contractId, "get_circle", [u64(circleId)]);
console.log("state after payout:", JSON.stringify(after, (_, v) => (typeof v === "bigint" ? v.toString() : v)));

const proof = {
  network: "testnet",
  rpc: RPC_URL,
  contractId,
  circleId: circleId.toString(),
  wasmHash: Buffer.from(wasmHash).toString("hex"),
  tokenSac: tokenId,
  accounts: {
    organizer: organizer.publicKey(),
    member2: member2.publicKey(),
    member3: member3.publicKey(),
  },
  contributionStroops: CONTRIBUTION.toString(),
  txs,
  explorer: `https://stellar.expert/explorer/testnet/contract/${contractId}`,
  ranAt: new Date().toISOString(),
};
writeFileSync(proofPath, JSON.stringify(proof, null, 2) + "\n");
console.log("proof written to testnet-proof.json");
console.log(JSON.stringify(proof, null, 2));
