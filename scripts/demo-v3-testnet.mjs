// OrbitArisan v3 testnet proof: payout-failure fallback, end to end.
//
// Deploys the v3 contract plus a custom-asset Stellar Asset Contract
// (ARISAN, throwaway issuer), runs a 3-member circle, and forces the exact
// failure v3 exists for: the round-0 recipient (organizer) removes their
// trustline before payout, so the pot transfer cannot land. payout_round
// must still succeed, advance the round, and record the pot as a pending
// payout; claim_payout must fail (typed PayoutTransferFailed) while the
// trustline is missing and pay exactly the pot once it is restored.
// Rounds 1-2 then complete the circle normally.
//
// All keypairs are generated in memory, funded by Friendbot, and never
// written to disk or printed. Testnet only, no real funds. Writes public
// proof (contract ID + tx hashes + observed state) to
// ../testnet-proof-v3.json and refuses to overwrite an existing completed
// v3 proof unless ORBIT_FORCE_PROOF_OVERWRITE=1.
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import {
  Address,
  Asset,
  BASE_FEE,
  Horizon,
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
const horizon = new Horizon.Server("https://horizon-testnet.stellar.org");
const here = dirname(fileURLToPath(import.meta.url));
const CONTRIBUTION = 100_000_000n; // 10 ARISAN in smallest units (7 decimals)
const INTERVAL = 604_800n; // 7 days

const proofPath = join(here, "..", "testnet-proof-v3.json");
if (existsSync(proofPath) && process.env.ORBIT_FORCE_PROOF_OVERWRITE !== "1") {
  try {
    const existing = JSON.parse(readFileSync(proofPath, "utf8"));
    if (existing.finalState && existing.finalState.status === "Completed") {
      console.error(
        "testnet-proof-v3.json already holds a completed proof " +
        `(contract ${existing.contractId}). Refusing to overwrite it; ` +
        "set ORBIT_FORCE_PROOF_OVERWRITE=1 if you really mean to replace it."
      );
      process.exit(1);
    }
  } catch { /* unreadable proof file: proceed and replace it */ }
}

// Throwaway identities: secrets exist only in this process.
const issuer = Keypair.random();
const organizer = Keypair.random();
const member2 = Keypair.random();
const member3 = Keypair.random();
const members = [organizer, member2, member3];
const asset = new Asset("ARISAN", issuer.publicKey());

async function friendbot(kp, label) {
  const res = await fetch(`https://friendbot.stellar.org?addr=${kp.publicKey()}`);
  if (!res.ok) throw new Error(`Friendbot failed for ${label}: ${res.status}`);
  console.log(`funded ${label} ${kp.publicKey()}`);
}

async function submitSoroban(kp, operation, label) {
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
  // Pad simulated resources. Observed on testnet: simulation under-counted
  // write bytes for payout_round's transfer-failure branch (1000 specified
  // vs 1224 actually written; the contract returned successfully but the
  // tx failed its byte-write budget). Clients calling payout_round /
  // claim_payout should pad likewise; unused budget is not charged beyond
  // the resource fee actually consumed.
  const res = sim.transactionData.build().resources;
  sim.transactionData.setResources(
    res.instructions + 1_000_000,
    res.diskReadBytes + 8_192,
    res.writeBytes + 8_192,
  );
  const paddedFee = BigInt(sim.minResourceFee) + 500_000n;
  sim.transactionData.setResourceFee(paddedFee);
  sim.minResourceFee = paddedFee.toString();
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

async function submitClassic(kp, operation, label) {
  const account = await horizon.loadAccount(kp.publicKey());
  const tx = new TransactionBuilder(account, {
    fee: BASE_FEE,
    networkPassphrase: Networks.TESTNET,
  })
    .addOperation(operation)
    .setTimeout(120)
    .build();
  tx.sign(kp);
  const res = await horizon.submitTransaction(tx);
  console.log(`${label}: tx ${res.hash}`);
  return res.hash;
}

const addr = (a) => new Address(a).toScVal();
const u64 = (n) => nativeToScVal(BigInt(n), { type: "u64" });
const u32 = (n) => nativeToScVal(Number(n), { type: "u32" });
const i128 = (n) => nativeToScVal(BigInt(n), { type: "i128" });

async function invoke(kp, contractId, fn, args, label) {
  const { hash, returnValue } = await submitSoroban(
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

// Simulate a call that must fail; returns the simulation error string.
async function expectSimFailure(kp, contractId, fn, args, label) {
  const account = await server.getAccount(kp.publicKey());
  const tx = new TransactionBuilder(account, {
    fee: BASE_FEE,
    networkPassphrase: Networks.TESTNET,
  })
    .addOperation(Operation.invokeContractFunction({ contract: contractId, function: fn, args }))
    .setTimeout(120)
    .build();
  const sim = await server.simulateTransaction(tx);
  if (!rpc.Api.isSimulationError(sim)) {
    throw new Error(`${label}: expected simulation failure, but it succeeded`);
  }
  console.log(`${label}: failed as expected (${sim.error})`);
  return sim.error;
}

const plain = (v) => JSON.parse(JSON.stringify(v, (_, x) => (typeof x === "bigint" ? x.toString() : x)));
const STATUS = ["Open", "Active", "Completed", "Cancelled"];

for (const [kp, label] of [[issuer, "issuer"], [organizer, "organizer"], [member2, "member2"], [member3, "member3"]]) {
  await friendbot(kp, label);
}

const txs = {};

// Classic asset setup: trustlines, then issuer funds each member with
// 30 ARISAN (three rounds of 10).
for (const [kp, label] of [[organizer, "organizer"], [member2, "member2"], [member3, "member3"]]) {
  txs[`trustline_${label}`] = await submitClassic(
    kp, Operation.changeTrust({ asset }), `trustline ${label}`);
  txs[`fund_${label}`] = await submitClassic(
    issuer,
    Operation.payment({ destination: kp.publicKey(), asset, amount: "30" }),
    `issuer funds ${label} 30 ARISAN`);
}

// Deploy the asset's SAC and the v3 OrbitArisan contract.
const sacId = asset.contractId(Networks.TESTNET);
txs.deploySac = (await submitSoroban(
  issuer, Operation.createStellarAssetContract({ asset }), "deploy ARISAN SAC")).hash;
console.log(`ARISAN SAC=${sacId}`);

const wasm = readFileSync(join(here, "..", "target/wasm32v1-none/release/orbit_arisan.wasm"));
const upload = await submitSoroban(organizer, Operation.uploadContractWasm({ wasm }), "upload wasm");
const wasmHash = Buffer.from(scValToNative(upload.returnValue)).toString("hex");
txs.uploadWasm = upload.hash;
console.log(`wasm hash ${wasmHash}`);

const create = await submitSoroban(
  organizer,
  Operation.createCustomContract({ address: new Address(organizer.publicKey()), wasmHash: scValToNative(upload.returnValue) }),
  "create contract",
);
const contractId = Address.fromScVal(create.returnValue).toString();
txs.createContract = create.hash;
console.log(`CONTRACT_ID=${contractId}`);

const created = await invoke(
  organizer, contractId, "create_circle",
  [addr(organizer.publicKey()), addr(sacId), i128(CONTRIBUTION), u32(3), u64(INTERVAL)],
  "create_circle",
);
const circleId = created.value;
txs.createCircle = created.hash;
console.log(`CIRCLE_ID=${circleId}`);

txs.joinMember2 = (await invoke(member2, contractId, "join", [u64(circleId), addr(member2.publicKey())], "join member2")).hash;
txs.joinMember3 = (await invoke(member3, contractId, "join", [u64(circleId), addr(member3.publicKey())], "join member3")).hash;
txs.start = (await invoke(organizer, contractId, "start_circle", [u64(circleId), addr(organizer.publicKey())], "start_circle")).hash;

async function contributeRound(round) {
  const hashes = [];
  for (const [i, kp] of members.entries()) {
    hashes.push((await invoke(
      kp, contractId, "contribute", [u64(circleId), addr(kp.publicKey())],
      `contribute round ${round} member ${i}`)).hash);
  }
  return hashes;
}

txs.contributeRound0 = await contributeRound(0);

// Force the failure: organizer (round-0 recipient) returns their remaining
// 20 ARISAN to the issuer and removes the trustline, so the pot transfer
// has nowhere to land.
txs.organizerReturnsBalance = await submitClassic(
  organizer,
  Operation.payment({ destination: issuer.publicKey(), asset, amount: "20" }),
  "organizer returns 20 ARISAN to issuer");
txs.organizerRemovesTrustline = await submitClassic(
  organizer,
  Operation.changeTrust({ asset, limit: "0" }),
  "organizer removes ARISAN trustline");

// payout_round must succeed anyway: round advances, pot becomes pending.
// Wait for the RPC node to observe the trustline removal first: if
// simulation still sees the trustline, it builds a footprint for the
// success branch and the on-chain failure branch can miss entries.
// A failed attempt changes no state, so one retry is safe.
await new Promise((r) => setTimeout(r, 10_000));
let payout0;
try {
  payout0 = await invoke(member2, contractId, "payout_round", [u64(circleId)], "payout_round 0 (recipient has no trustline)");
} catch (e) {
  const failedHash = /tx failed: ([0-9a-f]{64})/.exec(e.message)?.[1];
  if (!failedHash) throw e;
  txs.payoutRound0FailedAttempt = failedHash;
  console.log(`payout_round attempt failed (${failedHash}); retrying after RPC catch-up`);
  await new Promise((r) => setTimeout(r, 10_000));
  payout0 = await invoke(member2, contractId, "payout_round", [u64(circleId)], "payout_round 0 retry (recipient has no trustline)");
}
txs.payoutRound0Deferred = payout0.hash;
const afterDeferred = plain(await view(organizer, contractId, "get_circle", [u64(circleId)]));
const pendingAfterDeferred = (await view(
  organizer, contractId, "get_pending_payout", [u64(circleId), addr(organizer.publicKey())])).toString();
console.log("state after deferred payout:", JSON.stringify(afterDeferred));
console.log(`pending payout for organizer: ${pendingAfterDeferred}`);
if (afterDeferred.current_round !== 1 || pendingAfterDeferred !== "300000000"
    || afterDeferred.total_paid_out !== "0" || afterDeferred.total_pending_payouts !== "300000000") {
  throw new Error("deferred payout state is not what v3 promises");
}

// Claiming while the trustline is still missing must fail cleanly.
const claimWhileBlockedError = await expectSimFailure(
  organizer, contractId, "claim_payout",
  [u64(circleId), addr(organizer.publicKey())],
  "claim_payout without trustline (simulation)");

// Restore the trustline; the claim now pays exactly the pending pot, and
// the issuer returns the 20 ARISAN so later rounds are funded as planned.
txs.organizerRestoresTrustline = await submitClassic(
  organizer, Operation.changeTrust({ asset }), "organizer restores ARISAN trustline");
const claim = await invoke(
  organizer, contractId, "claim_payout", [u64(circleId), addr(organizer.publicKey())],
  "claim_payout after trustline restored");
txs.claimPayout = claim.hash;
console.log(`claimed amount: ${claim.value}`);
if (claim.value.toString() !== "300000000") throw new Error("claim amount mismatch");
txs.issuerRefundsOrganizer = await submitClassic(
  issuer,
  Operation.payment({ destination: organizer.publicKey(), asset, amount: "20" }),
  "issuer returns 20 ARISAN to organizer");

// Rounds 1-2 run normally to completion.
txs.contributeRound1 = await contributeRound(1);
txs.payoutRound1 = (await invoke(organizer, contractId, "payout_round", [u64(circleId)], "payout_round 1")).hash;
txs.contributeRound2 = await contributeRound(2);
txs.payoutRound2 = (await invoke(organizer, contractId, "payout_round", [u64(circleId)], "payout_round 2")).hash;

const finalCircle = plain(await view(organizer, contractId, "get_circle", [u64(circleId)]));
finalCircle.status = STATUS[Number(finalCircle.status)];
const pendingFinal = (await view(
  organizer, contractId, "get_pending_payout", [u64(circleId), addr(organizer.publicKey())])).toString();
console.log("final state:", JSON.stringify(finalCircle), "pending:", pendingFinal);
if (finalCircle.status !== "Completed" || finalCircle.total_contributed !== "900000000"
    || finalCircle.total_paid_out !== "900000000" || finalCircle.total_pending_payouts !== "0"
    || pendingFinal !== "0") {
  throw new Error("final state mismatch");
}

const proof = {
  network: "testnet",
  rpc: RPC_URL,
  contractId,
  circleId: circleId.toString(),
  wasmHash,
  asset: { code: "ARISAN", issuer: issuer.publicKey(), sac: sacId },
  accounts: {
    issuer: issuer.publicKey(),
    organizer: organizer.publicKey(),
    member2: member2.publicKey(),
    member3: member3.publicKey(),
  },
  contributionSmallestUnits: CONTRIBUTION.toString(),
  scenario:
    "Round-0 recipient removed their ARISAN trustline before payout; " +
    "payout_round succeeded with the pot recorded as a pending payout, " +
    "claim_payout failed in simulation while the trustline was missing, " +
    "then paid exactly the pot after the trustline was restored. " +
    "Rounds 1-2 completed normally.",
  stateAfterDeferredPayout: { ...afterDeferred, status: STATUS[Number(afterDeferred.status)], pendingForOrganizer: pendingAfterDeferred },
  claimWhileBlockedSimulationError: claimWhileBlockedError,
  claimedAmount: claim.value.toString(),
  txs,
  finalState: finalCircle,
  explorer: `https://stellar.expert/explorer/testnet/contract/${contractId}`,
  ranAt: new Date().toISOString(),
};
writeFileSync(proofPath, JSON.stringify(proof, null, 2) + "\n");
console.log("proof written to testnet-proof-v3.json");
console.log(JSON.stringify(proof, null, 2));
