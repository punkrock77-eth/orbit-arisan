// OrbitArisan v4 testnet proof: deposit-backed default enforcement.
//
// 3 members, 10 XLM contribution, 20 XLM deposit ((n-1) x contribution),
// 45-second rounds. Member 3 never contributes. Their deposit fills the
// round-0 and round-1 pots so honest members receive full 30 XLM pots;
// in round 2 the deposit is exhausted and member 3 receives only the
// 20 XLM actually collected. Honest members then reclaim their deposits.
// Net effect (before tx fees): everyone ends where they started — the
// defaulter cannot profit and honest members are made whole.
//
// Throwaway in-memory keys, Friendbot-funded, testnet only. Writes
// ../testnet-proof-v4.json; refuses to overwrite a completed proof unless
// ORBIT_FORCE_PROOF_OVERWRITE=1.
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import {
  Address, Asset, BASE_FEE, Horizon, Keypair, Networks, Operation,
  TransactionBuilder, nativeToScVal, rpc, scValToNative,
} from "@stellar/stellar-sdk";

const RPC_URL = process.env.STELLAR_RPC_URL || "https://soroban-testnet.stellar.org";
const server = new rpc.Server(RPC_URL);
const horizon = new Horizon.Server("https://horizon-testnet.stellar.org");
const here = dirname(fileURLToPath(import.meta.url));
const CONTRIBUTION = 100_000_000n; // 10 XLM
const DEPOSIT = 200_000_000n; // 20 XLM = (3-1) x contribution
const INTERVAL = 45n; // seconds, so deadline payouts are demonstrable

const proofPath = join(here, "..", "testnet-proof-v4.json");
if (existsSync(proofPath) && process.env.ORBIT_FORCE_PROOF_OVERWRITE !== "1") {
  try {
    const existing = JSON.parse(readFileSync(proofPath, "utf8"));
    if (existing.finalState?.status === "Completed") {
      console.error(`testnet-proof-v4.json already holds a completed proof (${existing.contractId}). Refusing to overwrite.`);
      process.exit(1);
    }
  } catch { /* proceed */ }
}

const organizer = Keypair.random();
const member2 = Keypair.random();
const member3 = Keypair.random(); // the defaulter: never contributes
const members = [organizer, member2, member3];
const labels = ["organizer", "member2", "member3-defaulter"];

async function friendbot(kp, label) {
  const res = await fetch(`https://friendbot.stellar.org?addr=${kp.publicKey()}`);
  if (!res.ok) throw new Error(`Friendbot failed for ${label}: ${res.status}`);
  console.log(`funded ${label} ${kp.publicKey()}`);
}

async function submitSoroban(kp, operation, label) {
  const account = await server.getAccount(kp.publicKey());
  const tx = new TransactionBuilder(account, { fee: BASE_FEE, networkPassphrase: Networks.TESTNET })
    .addOperation(operation).setTimeout(120).build();
  const sim = await server.simulateTransaction(tx);
  if (rpc.Api.isSimulationError(sim)) throw new Error(`${label} simulation failed: ${sim.error}`);
  // Pad resources (simulation under-counted write bytes on v3 branches).
  const res = sim.transactionData.build().resources;
  sim.transactionData.setResources(res.instructions + 1_000_000, res.diskReadBytes + 8_192, res.writeBytes + 8_192);
  const paddedFee = BigInt(sim.minResourceFee) + 500_000n;
  sim.transactionData.setResourceFee(paddedFee);
  sim.minResourceFee = paddedFee.toString();
  const prepared = rpc.assembleTransaction(tx, sim).build();
  prepared.sign(kp);
  const sent = await server.sendTransaction(prepared);
  if (sent.status === "ERROR") throw new Error(`${label} send failed: ${JSON.stringify(sent.errorResult)}`);
  for (let i = 0; i < 40; i++) {
    await new Promise((r) => setTimeout(r, 2000));
    const got = await server.getTransaction(sent.hash);
    if (got.status === "SUCCESS") { console.log(`${label}: tx ${sent.hash}`); return { hash: sent.hash, returnValue: got.returnValue }; }
    if (got.status === "FAILED") throw new Error(`${label} tx failed: ${sent.hash}`);
  }
  throw new Error(`${label} timed out`);
}

const addr = (a) => new Address(a).toScVal();
const u64 = (n) => nativeToScVal(BigInt(n), { type: "u64" });
const u32 = (n) => nativeToScVal(Number(n), { type: "u32" });
const i128 = (n) => nativeToScVal(BigInt(n), { type: "i128" });

async function invoke(kp, contractId, fn, args, label) {
  const { hash, returnValue } = await submitSoroban(kp,
    Operation.invokeContractFunction({ contract: contractId, function: fn, args }), label);
  return { hash, value: returnValue ? scValToNative(returnValue) : null };
}

async function view(kp, contractId, fn, args) {
  const account = await server.getAccount(kp.publicKey());
  const tx = new TransactionBuilder(account, { fee: BASE_FEE, networkPassphrase: Networks.TESTNET })
    .addOperation(Operation.invokeContractFunction({ contract: contractId, function: fn, args }))
    .setTimeout(120).build();
  const sim = await server.simulateTransaction(tx);
  if (rpc.Api.isSimulationError(sim)) throw new Error(`${fn} simulation failed: ${sim.error}`);
  return scValToNative(sim.result.retval);
}

async function balanceXlm(kp) {
  const acct = await horizon.loadAccount(kp.publicKey());
  return acct.balances.find((b) => b.asset_type === "native").balance;
}

const plain = (v) => JSON.parse(JSON.stringify(v, (_, x) => (typeof x === "bigint" ? x.toString() : x)));
const STATUS = ["Open", "Active", "Completed", "Cancelled"];
const txs = {};

for (const [i, kp] of members.entries()) await friendbot(kp, labels[i]);
let startBalances = {};

const wasm = readFileSync(join(here, "..", "target/wasm32v1-none/release/orbit_arisan.wasm"));
const upload = await submitSoroban(organizer, Operation.uploadContractWasm({ wasm }), "upload wasm");
const wasmHash = Buffer.from(scValToNative(upload.returnValue)).toString("hex");
txs.uploadWasm = upload.hash;
const create = await submitSoroban(organizer,
  Operation.createCustomContract({ address: new Address(organizer.publicKey()), wasmHash: scValToNative(upload.returnValue) }),
  "create contract");
const contractId = Address.fromScVal(create.returnValue).toString();
txs.createContract = create.hash;
console.log(`CONTRACT_ID=${contractId} wasm=${wasmHash}`);
// Measure from after deployment: organizer paid upload/create resource
// fees, which are not part of circle economics.
for (const [i, kp] of members.entries()) startBalances[labels[i]] = await balanceXlm(kp);
console.log("start balances after deploy (XLM):", startBalances);

const nativeSac = Asset.native().contractId(Networks.TESTNET);
const created = await invoke(organizer, contractId, "create_circle",
  [addr(organizer.publicKey()), addr(nativeSac), i128(CONTRIBUTION), i128(DEPOSIT), u32(3), u64(INTERVAL)],
  "create_circle (deposit 20 XLM escrowed)");
const circleId = created.value;
txs.createCircle = created.hash;
txs.joinMember2 = (await invoke(member2, contractId, "join", [u64(circleId), addr(member2.publicKey())], "join member2 (deposit escrowed)")).hash;
txs.joinMember3 = (await invoke(member3, contractId, "join", [u64(circleId), addr(member3.publicKey())], "join member3 defaulter (deposit escrowed)")).hash;
txs.start = (await invoke(organizer, contractId, "start_circle", [u64(circleId), addr(organizer.publicKey())], "start_circle")).hash;

txs.rounds = [];
for (let round = 0; round < 3; round++) {
  const r = {};
  r.contributeOrganizer = (await invoke(organizer, contractId, "contribute", [u64(circleId), addr(organizer.publicKey())], `round ${round} contribute organizer`)).hash;
  r.contributeMember2 = (await invoke(member2, contractId, "contribute", [u64(circleId), addr(member2.publicKey())], `round ${round} contribute member2`)).hash;
  // Member 3 never contributes. Wait past the round deadline, then payout:
  // the contract draws the missed contribution from member 3's deposit
  // (rounds 0-1) or records it uncovered (round 2, deposit exhausted).
  console.log(`waiting ${Number(INTERVAL) + 5}s for round ${round} deadline (member3 defaults)…`);
  await new Promise((res) => setTimeout(res, (Number(INTERVAL) + 5) * 1000));
  r.payout = (await invoke(member2, contractId, "payout_round", [u64(circleId)], `round ${round} payout_round (deadline, deposit draw)`)).hash;
  const circle = plain(await view(organizer, contractId, "get_circle", [u64(circleId)]));
  r.stateAfter = { current_round: circle.current_round, total_paid_out: circle.total_paid_out, total_deposits_held: circle.total_deposits_held };
  console.log(`after round ${round}:`, r.stateAfter);
  txs.rounds.push(r);
}

txs.claimDepositOrganizer = (await invoke(organizer, contractId, "claim_deposit", [u64(circleId), addr(organizer.publicKey())], "claim_deposit organizer")).hash;
txs.claimDepositMember2 = (await invoke(member2, contractId, "claim_deposit", [u64(circleId), addr(member2.publicKey())], "claim_deposit member2")).hash;

const finalCircle = plain(await view(organizer, contractId, "get_circle", [u64(circleId)]));
finalCircle.status = STATUS[Number(finalCircle.status)];
const stats = {};
for (const [i, kp] of members.entries()) {
  stats[labels[i]] = plain(await view(organizer, contractId, "get_member_stats", [u64(circleId), addr(kp.publicKey())]));
}
const endBalances = {};
for (const [i, kp] of members.entries()) endBalances[labels[i]] = await balanceXlm(kp);
console.log("final:", JSON.stringify(finalCircle));
console.log("stats:", JSON.stringify(stats));
console.log("end balances (XLM):", endBalances);

if (finalCircle.status !== "Completed" || finalCircle.total_paid_out !== "800000000"
    || finalCircle.total_deposits_held !== "0" || stats["member3-defaulter"].rounds_paid !== 0
    || stats["member3-defaulter"].rounds_missed !== 3
    || stats["member3-defaulter"].deposit_drawn !== "200000000") {
  throw new Error("final state mismatch");
}
// Honest members made whole: end balance within 1 XLM of start (fees only).
for (const label of ["organizer", "member2"]) {
  const delta = Math.abs(parseFloat(endBalances[label]) - parseFloat(startBalances[label]));
  if (delta > 1) throw new Error(`${label} not made whole: delta ${delta} XLM`);
}

const proof = {
  network: "testnet", rpc: RPC_URL, contractId, circleId: circleId.toString(), wasmHash,
  accounts: { organizer: organizer.publicKey(), member2: member2.publicKey(), member3Defaulter: member3.publicKey() },
  contributionStroops: CONTRIBUTION.toString(), depositStroops: DEPOSIT.toString(),
  roundIntervalSecs: INTERVAL.toString(),
  scenario: "Member 3 never contributed. Deposit (20 XLM) filled round 0-1 pots to full 30 XLM; round 2 pot was the 20 XLM collected. Honest members reclaimed deposits and ended whole (fees aside); defaulter gained nothing.",
  startBalancesXlm: startBalances, endBalancesXlm: endBalances, stats, txs,
  finalState: finalCircle,
  explorer: `https://stellar.expert/explorer/testnet/contract/${contractId}`,
  ranAt: new Date().toISOString(),
};
writeFileSync(proofPath, JSON.stringify(proof, null, 2) + "\n");
console.log("proof written to testnet-proof-v4.json");
console.log(JSON.stringify(proof, null, 2));
