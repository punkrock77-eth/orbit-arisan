// OrbitArisan: finish the remaining rounds of the demo circle on testnet.
// Reads contract/circle from ../testnet-proof.json, contributes for every
// member who has not paid the current round, pays out, repeats until the
// circle is Completed, then merges the new tx hashes + final state back
// into testnet-proof.json. Idempotent: already-paid members are skipped,
// so re-running after a partial failure is safe.
// Secrets are read from ~/.stellar-orbit/*.secret and never printed.
// Testnet only.
import { readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import {
  Address,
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
const proofPath = join(here, "..", "testnet-proof.json");
const proof = JSON.parse(readFileSync(proofPath, "utf8"));
const CONTRACT_ID = proof.contractId;
const CIRCLE_ID = BigInt(proof.circleId);

function loadKeypair(name) {
  const secret = readFileSync(join(homedir(), ".stellar-orbit", `${name}.secret`), "utf8").trim();
  return Keypair.fromSecret(secret);
}

const members = [
  { label: "Organizer", key: "organizer", kp: loadKeypair("orbit-organizer") },
  { label: "Member2", key: "member2", kp: loadKeypair("orbit-member2") },
  { label: "Member3", key: "member3", kp: loadKeypair("orbit-member3") },
];
for (const m of members) {
  if (m.kp.publicKey() !== proof.accounts[m.key]) {
    throw new Error(`secret for ${m.key} does not match proof account`);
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

async function invoke(kp, fn, args, label) {
  const { hash, returnValue } = await submit(
    kp,
    Operation.invokeContractFunction({ contract: CONTRACT_ID, function: fn, args }),
    label,
  );
  return { hash, value: returnValue ? scValToNative(returnValue) : null };
}

async function view(fn, args) {
  const kp = members[0].kp;
  const account = await server.getAccount(kp.publicKey());
  const tx = new TransactionBuilder(account, {
    fee: BASE_FEE,
    networkPassphrase: Networks.TESTNET,
  })
    .addOperation(Operation.invokeContractFunction({ contract: CONTRACT_ID, function: fn, args }))
    .setTimeout(120)
    .build();
  const sim = await server.simulateTransaction(tx);
  if (rpc.Api.isSimulationError(sim)) throw new Error(`${fn} simulation failed: ${sim.error}`);
  return scValToNative(sim.result.retval);
}

const STATUS = ["Open", "Active", "Completed", "Cancelled"];
const plain = (v) => JSON.parse(JSON.stringify(v, (_, x) => (typeof x === "bigint" ? x.toString() : x)));

let circle = await view("get_circle", [u64(CIRCLE_ID)]);
console.log(`circle ${CIRCLE_ID}: status=${STATUS[Number(circle.status)]} round=${circle.current_round} members=${circle.members.length}`);
if (STATUS[Number(circle.status)] === "Completed") {
  console.log("circle already Completed; leaving testnet-proof.json unchanged.");
  process.exit(0);
}

while (STATUS[Number(circle.status)] === "Active") {
  const round = Number(circle.current_round);
  for (const m of members) {
    const paid = await view("has_paid", [u64(CIRCLE_ID), u32(round), addr(m.kp.publicKey())]);
    if (paid) {
      console.log(`round ${round}: ${m.label} already paid, skipping`);
      continue;
    }
    const { hash } = await invoke(
      m.kp, "contribute", [u64(CIRCLE_ID), addr(m.kp.publicKey())],
      `round ${round} contribute ${m.label}`,
    );
    proof.txs[`contributeRound${round}${m.label}`] = hash;
  }
  const payout = await invoke(members[0].kp, "payout_round", [u64(CIRCLE_ID)], `payout round ${round}`);
  proof.txs[`payoutRound${round}`] = payout.hash;
  console.log(`round ${round} pot recipient: ${payout.value}`);
  circle = await view("get_circle", [u64(CIRCLE_ID)]);
  console.log(`circle now: status=${STATUS[Number(circle.status)]} round=${circle.current_round} total_contributed=${circle.total_contributed} total_paid_out=${circle.total_paid_out}`);
}

const finalState = plain(circle);
finalState.status = STATUS[Number(circle.status)];
const memberStats = {};
for (const m of members) {
  memberStats[m.key] = plain(await view("get_member_stats", [u64(CIRCLE_ID), addr(m.kp.publicKey())]));
  console.log(`stats ${m.key}:`, JSON.stringify(memberStats[m.key]));
}

proof.finalState = finalState;
proof.memberStats = memberStats;
proof.completedAt = new Date().toISOString();
writeFileSync(proofPath, JSON.stringify(proof, null, 2) + "\n");
console.log("proof updated:", proofPath);
console.log(JSON.stringify({ finalState, memberStats }, null, 2));
