# OrbitArisan

**Rotating savings circles (arisan) escrowed by a Soroban smart contract on Stellar.**

Built for Stellar Hacks: Full Orbit (DoraHacks), December 2026. Testnet demo — no real funds.

**Live demo:** https://punkrock77-eth.github.io/orbit-arisan/ (defaults to the v4 testnet contract, circle 0 — a completed default-enforcement demo where member 3 never paid)
**Demo video (84s):** [docs/demo.mp4](docs/demo.mp4)
**Judges:** [JUDGING.md](JUDGING.md) — two-minute evaluation path, test matrix, and the claim stated exactly as strong as the evidence.
**License:** MIT (see [LICENSE](LICENSE))

Note on the name: another testnet project also calls itself OrbitArisan (claimable balances + keeper agent). This submission is independent and different in mechanism: funds are escrowed by a Soroban contract (current v4 deployment `CD6MKPGS…IYA6RM`; v1–v3 deployments and proofs are kept below as history), payout is permissionless (`payout_round` by anyone, pot only to the next member in rotation), and there is no keeper holding or releasing funds. Same arisan idea, different trust model.

## The problem

*Arisan* is one of the most popular savings mechanisms in Indonesia: a group of
friends, coworkers, or neighbors each contributes a fixed amount every round,
and each round one member takes the whole pot, rotating until everyone has had
a turn. Millions of people save this way because it turns saving into a social
commitment.

The weak point is trust. Traditionally the organizer collects and holds all the
money. If the organizer disappears, spends the pot, or simply keeps sloppy
records, members lose money and friendships. There is also no reliable record
of who paid late or skipped a round.

## The solution

OrbitArisan moves the money and the record-keeping into a Soroban contract:

- An organizer creates a circle: contribution amount, refundable security
  deposit, member cap, round interval.
- Members join while the circle is open. **Join order is the payout rotation.**
- Once started, membership is frozen and every member contributes the fixed
  amount each round **into the contract**, never to the organizer.
- Each round, anyone can trigger `payout_round`; the pot can only go to the
  next member in rotation. There is no function that lets anyone — organizer
  included — withdraw escrowed funds to an arbitrary address.
- A round pays out when everyone has contributed, **or** when the round
  deadline passes. Non-payers cannot lock the circle. Since v4, a
  non-payer also cannot profit **when the deposit is at least
  `(members − 1) × contribution`**: every member escrows a **deposit** at create/join,
  missed contributions are drawn from the defaulter's deposit so pots stay
  whole, any shortfall a defaulter caused earlier recipients is withheld
  from their own pot and split among the paid-up members who bore it, and
  remaining deposit is refundable after completion. A deposit of
  `(members − 1) × contribution` fully covers a first recipient who then
  defaults. A smaller deposit does **not** support a cannot-profit claim:
  it leaves residual exposure of up to
  `(members − 1) × contribution − deposit` per early defaulter, which the
  withhold rule can only compensate from that defaulter's later pot.
- Late payments, missed rounds, totals, and pot receipt are tracked per member
  on-chain, giving the group a transparent reputation record.

Stellar fits arisan well: contributions are small, frequent payments that need
to be cheap and settle in seconds, and the Stellar Asset Contract lets circles
run in native XLM today and in a local-currency stablecoin later with no code
change (the asset is a parameter of each circle).

## How it works

```
create_circle ──► join (x N) ──► start_circle ──► ┌─ contribute (each member) ─┐
                                                   │                            ▼
                                                   └──── payout_round ──► next member
                                                              │  (repeat per member)
                                                              ▼
                                                          Completed
```

Architecture — who holds what, and what you have to trust:

```mermaid
flowchart LR
  subgraph Browser["Member browser (phone or desktop)"]
    UI["Static demo page<br/>GitHub Pages, no backend"]
    W["Freighter wallet<br/>or throwaway demo keypair<br/>(local storage, testnet only)"]
    UI --> W
  end
  RPC["Soroban testnet RPC<br/>soroban-testnet.stellar.org"]
  subgraph Chain["Stellar testnet"]
    C["OrbitArisan contract (v4)<br/>escrow, rotation, deposits,<br/>pending payouts, reputation"]
    T["Asset SAC (native XLM<br/>or custom asset)<br/>transfer + member auth"]
    C --> T
  end
  P["Proof scripts (scripts/demo-v*.mjs)<br/>throwaway keys"]
  J["testnet-proof-v4.json<br/>recorded tx hashes"]
  E["stellar.expert explorer<br/>independent check"]
  UI -->|"read state (simulate, no wallet)"| RPC
  W -->|"sign create/join/contribute/claim"| RPC
  RPC --> C
  P --> RPC
  P --> J
  J -.->|"verify hashes"| E
  C -.-> E
```

Trust boundaries, plainly: the organizer never custodies funds — pots and
deposits sit in the contract, and `payout_round` can be called by anyone but
only pays the next member in rotation. The demo page is static files with no
backend and no analytics; its only network calls are the testnet RPC,
Horizon (balance), Friendbot (funding), and the two SDK scripts from CDN.
The generated demo keypair lives in browser local storage, which is why it is
testnet-only. If JavaScript or the RPC is unavailable, the page still shows a
static snapshot of the recorded v4 proof (labelled as a snapshot, with links
to the proof file and explorer) instead of a blank loading card.

Demo page budget, measured 26 Dec 2026: HTML 9.6 KB gzip; the two CDN
scripts (Stellar SDK + Freighter API) 185 KB gzip combined; initial transfer
about 195 KB gzip before the first RPC read. Tap targets are at least 48 px,
form inputs are 16 px (no browser auto-zoom), and the proof card needs zero
taps — it is on the first screen. Load time on a real phone was not measured;
at a throttled 1.6 Mbps profile the transfer alone is roughly one second,
plus RPC round-trips for live state.

Contract functions (`contracts/orbit-arisan/src/lib.rs`):

| Function | Who | What |
|---|---|---|
| `create_circle(organizer, token, contribution, deposit_amount, max_members, round_interval_secs)` | organizer | Create a circle and escrow the organizer deposit; organizer becomes first member/recipient (v4) |
| `join(circle_id, member)` | member | Join an open circle and escrow the deposit; join order = payout order |
| `start_circle(circle_id, organizer)` | organizer | Freeze membership, start round 0 |
| `cancel_circle(circle_id, organizer)` | organizer | Cancel before start only — active circles cannot be cancelled |
| `contribute(circle_id, member)` | member | Pay this round's fixed amount into escrow; late flag recorded |
| `payout_round(circle_id)` | anyone | Release the pot to the next member in rotation; if the transfer fails, the round still advances and the pot becomes a pending payout (v3) |
| `claim_payout(circle_id, recipient)` | recipient | Claim a pending payout whose `payout_round` transfer failed; funds can only go to the recipient (v3) |
| `claim_deposit(circle_id, member)` | member | Refund remaining deposit after completion/cancellation (v4) |
| `get_circle`, `has_paid`, `get_contribution`, `get_member_stats`, `next_recipient`, `circle_count`, `get_pending_payout`, `get_deposit` | anyone | Read state |

Safety properties:

- Pots can only leave through `payout_round` (or, in v3+, a recipient's
  `claim_payout` of a pot whose payout transfer failed), to the
  predetermined recipient. Deposits leave only as draws covering that
  member's missed contributions or as that member's own `claim_deposit`
  refund after completion/cancellation. There is no arbitrary-withdrawal
  path.
  `claim_payout` has no destination parameter: a pending pot can only ever
  be paid to the member it is owed to.
- Double payment in a round, non-member payment, joining a full/started
  circle, and organizer-only actions by others are all rejected with typed
  errors.
- Contributions use the asset's Stellar Asset Contract `transfer`, so member
  authorization is enforced by the token contract as well.

## Repository layout

```
contracts/orbit-arisan/   Soroban contract (Rust, soroban-sdk 30) + unit tests
frontend/index.html       Static testnet demo UI (Freighter or demo keypair)
docs/index.html           Identical copy of frontend/index.html, served by
                          GitHub Pages as the live demo (keep both in sync)
docs/demo.mp4             84-second demo video of the v2 testnet run
docs/og-v2.png            Share image (og:image): v2 proof card, circle 0
                          completed 90/90 test XLM, honest limits on the card
docs/screenshot.png       Demo UI showing the completed v1 testnet circle
                          (kept as v1 evidence; no longer the share image)
scripts/demo-testnet.sh   Testnet demo via Stellar CLI (deploy + round 0)
scripts/demo-testnet.mjs  Same via the JS SDK (writes testnet-proof.json)
scripts/complete-circle.mjs  Finishes the remaining rounds of a demo circle
scripts/demo-v3-testnet.mjs  v3 payout-failure proof: custom-asset SAC,
                          recipient trustline removed before payout,
                          pending pot claimed after restore (throwaway
                          in-memory keys, writes testnet-proof-v3.json)
scripts/wallet-e2e.mjs    Wallet-interface e2e run against the live v2
                          contract (throwaway in-memory signer, see below)
scripts/demo-v4-testnet.mjs  v4 default-enforcement proof: member 3 never
                          pays at a full (members−1)×contribution deposit;
                          deposit draws keep honest members whole in that run
                          (throwaway keys, writes testnet-proof-v4.json)
testnet-proof-v4.json     Machine-readable proof of the v4 run (completed)
testnet-proof.json        Machine-readable proof of the v2 run (completed)
testnet-proof-v1.json     Machine-readable proof of the v1 run (completed)
wallet-e2e-proof.json     Machine-readable proof of the 25 Dec wallet run
extension-e2e-proof.json  Real extension popup run, localhost origin (25 Dec)
hosted-proof.json         Real extension popup run on the hosted origin:
                          full 2-member circle 3 completed (25 Dec)
docs/hosted-*.png         Connect/confirm popup + completed circle 3 shots
docs/hosted-extension-demo.mp4  57s screencast (4x) of the hosted run
testnet-proof-v3.json     Machine-readable proof of the v3 run (below)
LICENSE                   MIT
```

## Run it

Prerequisites: Rust (stable) with the `wasm32v1-none` target, and the
[Stellar CLI](https://developers.stellar.org/docs/tools/cli) 30.x.

```bash
rustup target add wasm32v1-none

# Unit tests (17: full rotation, deadline payout + miss recording, late
# payment, double-pay/non-member rejection, membership rules, parameter
# validation, failing payout -> pending pot -> claim, claim after
# completion, claim auth)
cargo test

# Build the contract Wasm
stellar contract build

# Testnet demo: creates + funds three testnet identities with Friendbot,
# deploys a fresh contract, and runs create/join/start/contribute/payout
# for round 0 only (the circle stays Active afterwards)
./scripts/demo-testnet.sh   # Stellar CLI path
# or, if the CLI cannot reach the RPC from your network:
cd scripts && npm install && node demo-testnet.mjs   # JS SDK path, same flow
# To finish the remaining rounds until the circle is Completed, run
# (JS SDK path; needs the same ~/.stellar-orbit/*.secret files):
node complete-circle.mjs
```

Note: `demo-testnet.mjs` writes its result to `testnet-proof.json`, which
currently holds the completed v2 proof. The script refuses to overwrite a
completed proof unless `ORBIT_FORCE_PROOF_OVERWRITE=1` is set, so re-running
the demo cannot silently destroy the v2 evidence.

Frontend: serve the folder statically and open it in a browser, e.g.
`python3 -m http.server -d frontend 8000`. The UI defaults to the deployed
testnet contract below and immediately renders circle 0 with its on-chain
member reputation table — no account needed to look. To play, either connect
Freighter (set to Testnet) or generate a throwaway demo keypair in the browser
and fund it with Friendbot. **Testnet only.**

![OrbitArisan demo UI showing the completed v1 testnet circle and member reputation table](docs/screenshot.png)

*Screenshot: the completed v1 circle (19 Dec 2026, contract `CCYKS7P5…ERCXG6`
visible in the Contract ID field). The live demo now defaults to the
v4 contract; the screenshot itself is v1 evidence, not the current UI.*

## Testnet proof (v1, 19 Dec 2026)

Deployed and exercised on Stellar testnet on 19 Dec 2026
(full machine-readable proof in [`testnet-proof-v1.json`](testnet-proof-v1.json)):

- Contract ID: `CCYKS7P5VYHXXIXXS7NGK642F3N6GK6D6MVSRMM4FLUQUSNAPRERCXG6`
- Explorer: https://stellar.expert/explorer/testnet/contract/CCYKS7P5VYHXXIXXS7NGK642F3N6GK6D6MVSRMM4FLUQUSNAPRERCXG6
- Demo circle ID: `0` — 3 members, 10 XLM contribution, 7-day rounds
- Wasm hash: `67647628d482a3618bb89b42644b473c2696e738a41338005c50da347612e4a1`

| Step | Transaction |
|---|---|
| Upload Wasm | `0da553b1eda9d58ca6c7c778feb4defedef40c099e73aeb5f52e9b9c1323d77f` |
| Create contract | `59d2d1437c0e654491f6d558e168384114e16f1b00ee94921c3615989babc5bc` |
| Create circle | `bac114c3fb01692d033148c4a1bc60b95bf7796421bae5b16e43299d535aeace` |
| Join (member 2 / member 3) | `b1d83f46ea516da5442052e784063e48a90473ccc0ed5fb791b94dca7e2b5b86` / `e7d49bba4e180a870c5fea2d8865a9e2e9aa79bdbcfa1e17eeef144a9cdab378` |
| Start circle | `1872f7e61e3384d0cff52464416394992c924004d81da741fed1995611e8def8` |
| Contribute (organizer / member 2 / member 3) | `6570e0a8c0f0aab2871477b1a45f73427564954a3d9233495d5cbb36ae0dbd55` / `ea73ea42eb17524995cb8e09a3f6e66727add69acad3035c717f35c1b13e768c` / `9f560455448d5e752a382af6189b640d0a67a75bd3d4b3bedbee8e8e59394b2e` |
| Payout round 0 (30 XLM pot to organizer) | `3a46236fe714a0799466ed44756860ade507cb325dac8f55a6b37ea5dee12941` |
| Contribute round 1 (organizer / member 2 / member 3) | `17b67ac97bf88d935942aaa724cf669301867898f77afc98f082e3c4fe305584` / `cf18d5c2f4d49e03ccb2861f0f1c1d0f0173f831c2588928cc1b0c7f9ab33fe5` / `4642b161ab63becd750d2e47ec2659c76c9f87224085a86e4bcd2abcaea9ecaa` |
| Payout round 1 (30 XLM pot to member 2) | `9260e7ee1c204f2f254f9f62ba6e6db0858ab78932bc4233b937af7b4507a60f` |
| Contribute round 2 (organizer / member 2 / member 3) | `d582ed26d7e22fcc22943eeed1baa445e598a4fc68e7ed3d5d0e6aaa7094c8e1` / `3d7739adad5a3fad400fa5f441e189b1f5905356880c7c1a92548b4bea94bc1a` / `0648b3d49a104b8ddf7cae9f7963b2f13537a56dd0c8a7b657d9d6832dce7c09` |
| Payout round 2 (30 XLM pot to member 3) | `91a62bb896c9608c66a41f5a17f8317a21f935360781eb7d102a10c47dc202be` |

The circle ran to completion on-chain: final state `status: Completed`,
`current_round: 3`, `total_contributed: 900000000` stroops (90 XLM) and
`total_paid_out: 900000000` stroops (90 XLM). Every member contributed
30 XLM across the three rounds, received one 30 XLM pot in rotation, and
finished with `rounds_paid: 3`, `rounds_late: 0`, `rounds_missed: 0` and
`received_pot: true` in `get_member_stats`. All 18 transactions above were
verified successful on Horizon testnet (ledgers 6324888–6324912).

## Hardening pass (v2, 21 Dec 2026) — what changed and why

After a self-audit during the hackathon window we fixed five issues and
redeployed. The v1 contract and its 18-transaction proof above are kept
unchanged; v2 is a separate deployment so both can be verified honestly.

- **Storage TTL extension on persistent writes (see Known limits)** (`save_circle`, `save_stats`,
  contribution records; instance TTL is extended in `create_circle` only). Arisan circles run for months; without
  `extend_ttl`, persistent entries can be archived mid-circle and escrow
  state becomes unreachable until restored. Each write now extends entry
  lifetime to ~90 days.
- **Overflow bounds**: `round_interval_secs` is capped at 366 days and
  `contribution` at 10^18 smallest units, deadline math uses
  `saturating_add`, and accounting uses `checked_add`. Previously a huge
  interval could overflow `round_started_at + interval` and panic every
  later contribute/payout, locking funds.
- **Checks-effects-interactions**: `contribute` and `payout_round` now
  persist all accounting before the external token transfer, so state can
  never claim a payment that did not arrive (a failed transfer rolls the
  whole invocation back).
- **Honest `received_pot`**: an empty deadline payout (nobody contributed)
  no longer marks the recipient as having received a pot, because that flag
  is part of the on-chain reputation record.
- **LICENSE (MIT) added**, plus a hosted live demo and demo video so judges
  can confirm the working product without building anything.

Unit tests grew from 6 to 8 (new regression tests:
`oversized_parameters_rejected`, `empty_pot_does_not_mark_received_pot`);
`cargo test` passes 8/8.

### v2 testnet proof

- Contract ID: `CDBAFI6DDAFRDW4AFARDCUAG3K4WSJVS7ODP45CFBKLL4AIOHQYRBKTO`
- Explorer: https://stellar.expert/explorer/testnet/contract/CDBAFI6DDAFRDW4AFARDCUAG3K4WSJVS7ODP45CFBKLL4AIOHQYRBKTO
- Wasm hash: `fdad052798b4b4dbd6b3746388e2d7e8795ba219cc6a9c73e444e1eb89d5c192`
- Demo circle 0 completed again end-to-end: 90 XLM contributed, 90 XLM paid
  out, every member `rounds_paid: 3, rounds_late: 0, rounds_missed: 0,
  received_pot: true` (machine-readable proof in
  [`testnet-proof.json`](testnet-proof.json); v1 proof preserved in
  [`testnet-proof-v1.json`](testnet-proof-v1.json)).

| Step | Transaction |
|---|---|
| Upload Wasm | `4a8c19d14fb13953cd62d19f96ca5ad94b7ba627ba4873c6664147ca13615130` |
| Create contract | `e8b89245d1723023ac38ac0d55b6cc771272fbdd25d9dd931248b698225272e1` |
| Create circle | `f1ad8833a101b655aa129d1bb358a7ab14763f4a0d54a90f8209d62e05954b9c` |
| Join (member 2 / member 3) | `853179c87753254f7e381b050f89888cb77b1ed6461d9e7a66f4f543035ac82b` / `6f893d1aa3834bd021052b6f265e95875f0479556d82c5814a61ded6fedefd25` |
| Start circle | `ce48d49f6b614437e8af1f7d61f2c638235b1fe0c9fd4908f41c38639293152f` |
| Contribute round 0 (organizer / member 2 / member 3) | `8a2be297f9e0d4dabb973d667030ac8d806b843859c365f18f71ca8b411b125a` / `f579fd21d21316246ad8d426aed94ec9d552dae2945a8f19552ec7dce6a137f2` / `4fe88ec0619caafab7865372ef6c2a54964a8c50a1f535d393e5ad357feaaf73` |
| Payout round 0 | `868ce856f800110428c144d0a07690ab91ec45aaf7c4e88a628f91664ad09835` |
| Contribute round 1 (organizer / member 2 / member 3) | `758328dda37e5198f8453eb69c0290bf487cc44529493400675e30491802f47b` / `7040a49322782559e0c16c9f7a68bb2d6979455d2e9646b27a68bb46e9f1ecf1` / `36afbf9951ce7878dca7f0e8704a512c715f35d4e52910988ecbe7ad00e95898` |
| Payout round 1 | `cdb946c5b7dd43a7d3cd3aef34f230b52d9742ed0bf37de6e526518d4bf7dfdc` |
| Contribute round 2 (organizer / member 2 / member 3) | `e591b605d960b8f1183186abc5a8ac3d64d9b5b534595503d4d961cde81db817` / `06fd443f04af1dd31786af33341775d26615f50fec5291584e83024264d5525c` / `be872a923ecc9fd48c96fdf323ae79588f8eece2de93b3665330c532723347c1` |
| Payout round 2 | `61ffc5ff08bc68dfd9556ce190f2ca0ec599105601ba5591fab345c584826d3a` |


## Payout-failure fallback (v3, 25 Dec 2026) — pending pot + claim

v1/v2 had one lock left: if the token transfer in `payout_round` failed
(the realistic case is a stablecoin recipient without a trustline, or a
frozen account), the invocation reverted and the round could not advance
until the recipient could receive. v3 closes that without opening a
withdrawal path:

- `payout_round` first credits the pot to the recipient as a **pending
  payout** and advances the round (checks-effects-interactions), then
  attempts the transfer with `try_transfer`. On success the pending credit
  is settled in the same call — the happy path is unchanged. On failure
  the round has still advanced, a `PayoutPending` event is emitted, and
  the pot stays escrowed, owed to exactly that recipient.
- `claim_payout(circle_id, recipient)` lets the recipient pull the pending
  pot later (recipient auth required, no destination parameter, works
  after the circle completes). If the transfer still fails it returns the
  typed error `PayoutTransferFailed` and the pending amount remains
  claimable; claiming with nothing pending returns `NoPendingPayout`.
- Accounting stays exact and auditable: `total_paid_out` counts only pots
  that actually arrived, `total_pending_payouts` counts pots owed, and
  `total_contributed == total_paid_out + total_pending_payouts +
  round_collected` holds at all times. `received_pot` is set only when
  funds actually arrive, directly or via claim.
- There is deliberately **no expiry, refund, or redirect**: if a recipient
  never becomes able to receive, their pot stays escrowed for them. That
  is the price of having no arbitrary-withdrawal function.

Unit tests grew from 8 to 12, including a mock token whose transfers to a
blocked recipient fail: pending credit + round advance, blocked claim
leaving the pot intact, later rounds proceeding, claim after completion,
double-claim rejection, and claim auth. `cargo test` passes 12/12 at v3 (17/17 at v4).

### v3 testnet proof

Exercised on Stellar testnet on 25 Dec 2026 with a custom asset (ARISAN,
throwaway issuer) so the failure is real, not simulated: the round-0
recipient removed their ARISAN trustline before payout. `payout_round`
succeeded with the 30 ARISAN pot recorded as pending
(`current_round: 1`, `total_paid_out: 0`, `total_pending_payouts:
300000000`, `get_pending_payout(organizer): 300000000`); `claim_payout`
while the trustline was missing failed in simulation with contract error
#15 (`PayoutTransferFailed`); after restoring the trustline the claim paid
exactly `300000000`. Rounds 1–2 then completed normally: final state
`Completed`, 90 ARISAN contributed / 90 paid out / 0 pending. All 30
transactions below were verified successful on Horizon testnet
(machine-readable proof in [`testnet-proof-v3.json`](testnet-proof-v3.json),
rerun: `scripts/demo-v3-testnet.mjs`, throwaway in-memory keys). At the time of the v3 run the live
demo frontend still defaulted to the v2 contract without a claim button;
that was superseded by v4 (below), which defaults to the v4 contract and
surfaces pending payouts, claim and deposit-refund buttons. The v1/v2
contracts and proofs above are unchanged.

- Contract ID: `CDPCXWAZFYU25BXC247DXDVOLQ5TGKLPNUZB4ANRA2P45X7RHMMUYOTE`
- Explorer: https://stellar.expert/explorer/testnet/contract/CDPCXWAZFYU25BXC247DXDVOLQ5TGKLPNUZB4ANRA2P45X7RHMMUYOTE
- Wasm hash: `ad06e9e108e0d19d84e30b2ce491be37bda396f699b689c20c831d5359a37202`
- ARISAN SAC: `CCR5GTSLLTSZBHD24MPFKZR6BU5WPBV7YHMYDINXLJ4R66X3XYA5WONQ` (issuer `GD26OKNRPLZOJ3HXUQ2GM6DLMYWXB5BOVFE4UA3TU4YXQ4XN7G4N2EWK`)
- Demo circle ID: `0` — 3 members, 10 ARISAN contribution, 7-day rounds

| Step | Transaction |
|---|---|
| Trustlines + issuer funding (organizer / member 2 / member 3) | `20125af76ecca0e02ae88877f2be2f9044efb6d0ad096541e64d528b78f0fdf0` / `2228cc703852a360eddf20b09a4846830d19383e9ddf37d2a81debc0ab87f566` / `915f0d4c54d6d421340f9edbde7e52a05e3f2b43085c6f1e960ae21e57218de7` / `3a1be4b62dbd090c7806a0df8315217d51c601002afd04b4ba42ccbc58194658` / `66692debb981da196e2e29270b88896189d64cd5118957f3e4b9da7edab6abca` / `47d4c8bb1275d8163416dd96975d5a2c42eb3717e4794d232c360579fe08a1e2` |
| Deploy ARISAN SAC | `9ce8601b0b5d75e6efcc33793561358834fb2b3e7cb48745e5ebfe0f11b3ea79` |
| Upload Wasm | `4d7c4618cb5dcb6191a460d2cf51d596b41c553a0a037ea5ed1329c651e030fd` |
| Create contract | `058dbf15ead44b40295bad83d4319fef3be9c868215ebbe8c256e9a7391094be` |
| Create circle | `c90ad03a0b9d67944366bcc65fa08d4c6a08888d81968d64a15977ea1fbcc7c9` |
| Join (member 2 / member 3) | `91e624e00d5a5d414d918d3cbbc74b79ce58718b4b08ea02cd6be7f058f145f2` / `66e2daa1b4329f788db0ac3d235caa1195ca0095f635aae13c3587d4ff93fd6e` |
| Start circle | `f06771d57f25c22594e5fcaa9f2f6cd079b6a7f88f84116c06d20fa3d80cc382` |
| Contribute round 0 (organizer / member 2 / member 3) | `e0d318f326276cdb49331e90b04aaa8d1ba525c079d49f3278adefe22e5d1a5a` / `71cfd376ab72f5b1b6e6f83254b89c61ded99b57ab72fc8300e19046ac56a24e` / `c87975e58eabe5aed8ac28ed424d1984f9a793f900a6505ff7e27a8b0a18f1a6` |
| Organizer returns 20 ARISAN + removes trustline | `17ac751dbfe16ddc1221b4b41563e37165d752c7a7d257432b6fc7b17eeefb42` / `847bcc74147e08fb1d44a040b09ba133ca44a1f219af184bde7b2e2de1b0cd68` |
| Payout round 0 — transfer fails, pot pending, round advances | `ad0f93e36edf1cde7ed98b9c8e857cbe6ce555f1d51bf82af140b20053f8d83a` |
| Organizer restores trustline | `8c9392b6dddb409d7e6b33bac7e3f227f3577a28ea598402f97bce5d215e8a39` |
| Claim pending pot (30 ARISAN) | `c50c2ffc3a04b9f22123397455b31c33eed873926cac38230a02414bb183c52f` |
| Issuer returns 20 ARISAN to organizer | `9fb13a9e186c568bcac72def44899f2a38c2c9869d75ee2bb7b8a36f4f1a36cb` |
| Contribute round 1 | `ca604b9822a250ba65646fe5458223d405e2d3418782f6b26dea8bf01907ecb5` / `6a8981df8b83736b3a40053af29c3b2dc21f7cda171b82f53572a880734e2c20` / `36a7a413bcb179ce30006f8c56a8d68231a063aaaa9700ac34306f452e0081c3` |
| Payout round 1 | `e1b6a53f5fb299e898d961faabeccec81f2d66d73c8df6a65b07aa51c637da87` |
| Contribute round 2 | `dd0ff38336d1fd6e84873b06d8c2d3b5c87e9c859084efba504acb88ebae9345` / `41c22b46afe7f788174b4b6ec784be0e2ee2342e7cccae1a3cec34fe67c14fc9` / `366c1810ae52f90a767263e830d2701d4b10b89d16150d4984f92dde9eb1203b` |
| Payout round 2 | `029692e6b49658e572bbdb5dc90f541b080b5a2d8afc5c839a893d983c38f478` |

One operational finding from this run, worth knowing before building a
client on v3: simulation under-counted write bytes for `payout_round`'s
transfer-failure branch (1000 specified vs 1224 actually written), so an
unpadded transaction failed its byte-write budget even though the
contract itself returned successfully and emitted `PayoutPending`.
`scripts/demo-v3-testnet.mjs` pads simulated resources; other clients
calling `payout_round`/`claim_payout` should do the same.

## Default enforcement (v4, 25 Dec 2026) — deposit, draw, withhold, refund

An external review scored the v3 submission 6/10 with one decisive
finding: a member who never contributed still collected a full pot, and
the organizer-first rotation was the best seat to cheat from. v4 answers
that in the contract, not in prose:

- `create_circle` takes `deposit_amount` (capped at
  `(max_members − 1) × contribution`); organizer and every joiner escrow
  it before membership counts.
- On a deadline payout, each missed contribution is drawn from the
  defaulter's deposit, so the recipient's pot stays whole.
- If a recipient's deposit ran out in earlier rounds and earlier pots
  came up short, that shortfall is withheld from their pot and split
  among the paid-up members who bore it; the remainder is theirs. The
  current round's own miss is not withheld twice — it already shrank
  the pot.
- `claim_deposit` refunds the remainder after completion or
  cancellation, to the member only.
- The frontend now defaults to the v4 contract, exposes claim-payout
  and claim-deposit buttons, deposit/pending columns, a dynamic proof
  card (no stale circle-0/90-XLM text when loading another circle),
  asset-aware amount labels, and padded transaction resources.
- Frontend follow-up (25 Dec 2026, no contract change): an asset selector
  at circle creation (native XLM or a custom SAC contract ID — the
  contract already took the token as a parameter), a round-deadline and
  payout-readiness display in the live state card, and invite links
  (`?contract=…&circle=…`) with an explicit open-membership warning:
  anyone who knows the circle ID can join while a circle is open, so the
  organizer checks the member list before starting and cancels (deposits
  refundable) if a stranger takes a slot.

Unit tests: 17/17, including the review's exact scenarios — never-payer
last member and organizer-defaults-after-first-pot both end with every
balance restored at a full `(members − 1) × contribution` deposit; the
too-small-deposit test ends with the pot withheld and honest members
whole in that specific scenario — it is not a general cannot-profit
guarantee for under-collateralized circles.

### v4 testnet proof

`scripts/demo-v4-testnet.mjs` (throwaway keys): 3 members, 10 XLM
contribution, 20 XLM deposit, 45-second rounds, member 3 never
contributes. Deposit fills round 0–1 pots to the full 30 XLM; round 2
pays the 20 XLM collected; honest members reclaim deposits and end
whole (deployment/tx fees aside); in this full-deposit run
(20 XLM = `(3 − 1) × 10 XLM`) the defaulter gains nothing.
Machine-readable proof: [`testnet-proof-v4.json`](testnet-proof-v4.json).
Contract ID: `CD6MKPGSATGTMUJP5C3URKON6NZLO4FBILXXCNTTXLYSINGMXRIYA6RM` — explorer: https://stellar.expert/explorer/testnet/contract/CD6MKPGSATGTMUJP5C3URKON6NZLO4FBILXXCNTTXLYSINGMXRIYA6RM · Wasm hash: `6cee92401dedea5cb7e4247577d9a2df66921570424dfb63bbc89407681eb391`. All tx hashes are in the proof file.

## Roadmap

Done since the first submission, so it is not listed as future work below:
the hosted live demo, the v2 hardening redeploy, the wallet-interface
e2e run (25 Dec 2026, circle 1 — see Known limits for exactly what that
does and does not prove), and the v3 payout-failure fallback
(pending pot + `claim_payout`, proven on testnet with a removed
trustline; frontend claim UI shipped with v4).

- Small community pilot on top of the hosted testnet demo. (The real
  Varial/Freighter extension popup — connect approval, signing prompt,
  network switch — was exercised on 25 Dec 2026; see Known limits.)
- Extend storage TTL on every entry point, including the contract
  instance and code entries, so a circle left untouched for >~90 days
  does not need a restore before it can proceed (see Known limits).
- Circles denominated in an IDR stablecoin so contributions match how arisan
  groups already think about money. The contract takes the token as a
  per-circle parameter; native XLM (v1/v2) and a custom-asset SAC (v3
  ARISAN test asset) have been exercised on testnet, but no real
  stablecoin has.
- Organizer approval / invite-only join (and member removal before start)
  in the contract, replacing today's open join + frontend warning +
  cancel-before-start mitigation and closing the Sybil seat-stacking gap
  below. Needs a new deployment and testnet proof; not rushed into the
  current judging window.
- Randomized or auction-based payout order (some arisan groups bid for early
  turns); optional late fee that compensates the round's recipient.
- Member reputation export usable across circles. Per-circle
  paid/late/missed stats are already on-chain and shown in the UI;
  cross-circle identity and export are not built.
- Notifications before round deadlines.
- Security review and mainnet deployment with small-value community circles.
  The current contract is testnet-only and unaudited; no mainnet date is
  promised.

## Known limits, honestly

- **TTL is extended, not solved forever.** Writes extend persistent entries to ~90 days, but the contract instance TTL is only extended in `create_circle`, the code entry TTL is not extended anywhere, and the maximum round interval is 366 days — longer than one extension. A circle left untouched for >~90 days can still have entries archived and needs a restore (or a touch transaction) before it can proceed. v2 does not yet extend TTL on every entry point.
- **A failing payout transfer locks the round in v1/v2; v3 defers it.**
  In v1/v2, if the token transfer to the recipient fails (e.g. a
  stablecoin recipient without a trustline, or a frozen account), the
  invocation reverts and the pot stays escrowed until the recipient can
  receive. v3 instead records the pot as a pending payout and advances
  the round; the recipient claims later with `claim_payout`. Remaining
  v3 limits: a pending pot has no expiry or refund — if the recipient
  never can receive, it stays escrowed for them indefinitely; claiming
  needs the recipient's own signed transaction; the demo frontend surfaces pending payouts, claim and deposit-refund buttons and defaults to the v4 contract (v3 claim UI shipped with v4); and clients should pad simulated transaction
  resources, because simulation under-counted write bytes on the
  transfer-failure branch in our testnet run (see v3 proof). A failing
  *contribution* transfer still reverts that contribution — no funds are
  taken, the member can retry, and the deadline payout path is unaffected.
- **Default enforcement is deposit-bounded (v4).** In v1–v3 a member who
  never paid still collected a full pot (quantified by an external review
  25 Dec 2026: never-payer +200, honest members −100 each in a 3×100
  circle). v4 escrows a deposit per member, draws missed contributions
  from it, withholds earlier shortfalls from a defaulter's pot for the
  paid-up members who bore them, and refunds the remainder. Remaining
  exposure is explicit: if the organizer sets a deposit below
  `(members − 1) × contribution`, a first recipient who defaults is only
  covered up to the deposit; the withhold rule compensates later pots but
  cannot create money the deposit did not cover. So the honest claim is
  conditional: cannot-profit / honest-made-whole holds at a deposit of at
  least `(members − 1) × contribution`; below that, a defaulter can still
  come out ahead by up to the uncovered residual. The demo UI rescales
  its default deposit to full cover when contribution/member count
  changes and warns when a manually entered deposit is
  under-collateralized.
- **Open membership and Sybil seat-stacking are not solved in v4.**
  Anyone who knows the circle ID can join while a circle is open; there
  is no organizer approval or member removal in the contract. One person
  can also control several addresses and take several seats — including
  early payout seats — because identity is not verified and reputation is
  per address, not per person. Each seat must escrow its own deposit, so
  seat-stacking is bonded seat by seat, but at an under-collateralized
  deposit stacked early seats multiply the residual exposure above. The
  frontend mitigates only with invite links, an open-membership/Sybil
  warning, and cancel-before-start with deposit refund. Organizer
  approval / invite-only join is on the roadmap — it needs a new
  deployment and proof run, deliberately not rushed into the judging
  window. The organizer is still first in rotation (deposit-covered only
  to the extent above), and there is still no real-user pilot — all runs
  are self-operated testnet demos.
- Testnet demo, unaudited, no real funds.
- **Wallet flow tested at the API-interface level and in the real extension.**
  On 25 Dec 2026 the frontend's Freighter code path (`isConnected` →
  `requestAccess` → `signTransaction` with the testnet passphrase) was driven
  end-to-end against the live v2 contract by an in-memory throwaway-keypair
  signer implementing that exact interface: a fresh 2-member circle (id 1,
  1 XLM/round) ran create → join → start → contribute ×2 → payout ×2 to
  `Completed`, 4 XLM in / 4 XLM out, 9 successful transactions, wrong-network
  signing rejected (proof: `wallet-e2e-proof.json`, rerun:
  `scripts/wallet-e2e.mjs`). Later the same day the real Varial (formerly
  Freighter) extension v5.54.0 — official `stellar/freighter` release build,
  digest-verified — was loaded into Chromium: throwaway wallet created in
  the popup (recovery phrase never displayed), network switched to Test
  Net in settings, demo connect approved in the real Connection Request
  popup, Friendbot funding, and `create_circle` approved in the real
  Confirm Transaction popup, confirmed on testnet as circle id 2, tx
  `6da5cf76c810507f5cc23fd33b35c0e77fe5a3bb22ca67f07e4591c1010a0e66`
  (proof: `extension-e2e-proof.json`). That run was on a localhost origin
  (the test VM proxy blocks credentialed-proxy Chromium from the hosted
  origin) with one popup-signed transaction. Later on 25 Dec 2026 the
  hosted origin itself was exercised end-to-end with the same real
  extension: <https://punkrock77-eth.github.io/orbit-arisan/> loaded live
  (CDN libraries, RPC, Horizon, Friendbot all fetched, nothing vendored
  or mocked; a local CONNECT forwarder supplied the VM proxy credentials
  Chromium cannot use itself, TLS to github.io stayed end-to-end), the
  Connection Request popup showed origin `punkrock77-eth.github.io` on
  Test Net, and a full 2-member circle (id 3, 1 XLM/round) ran create →
  join → start → contribute ×2 → payout ×2 to `Completed`, 4 XLM in /
  4 XLM out, all 11 transactions successful on Horizon (ledgers
  6431122–6431164). Every organizer transaction — create, start, both
  contributions, both payouts — was approved in the real Confirm
  Transaction popup; member 2 signed with the demo's in-page throwaway
  keypair, so second-extension-account switching is still untested
  (proof: `hosted-proof.json`, screencast:
  `docs/hosted-extension-demo.mp4`, screenshots:
  `docs/hosted-connect-popup.png`, `docs/hosted-confirm-popup.png`,
  `docs/hosted-circle3-completed.png`). One UX warning from an aborted
  attempt the same day: connecting while the extension is still set to
  Main Net shows "This site was flagged as malicious" with a "Connect
  anyway" option; switching the extension to Test Net first gives the
  normal Connect prompt.
