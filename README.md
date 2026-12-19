# OrbitArisan

**Rotating savings circles (arisan) escrowed by a Soroban smart contract on Stellar.**

Built for Stellar Hacks: Full Orbit (DoraHacks), December 2026. Testnet demo — no real funds.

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

- An organizer creates a circle: contribution amount, member cap, round interval.
- Members join while the circle is open. **Join order is the payout rotation.**
- Once started, membership is frozen and every member contributes the fixed
  amount each round **into the contract**, never to the organizer.
- Each round, anyone can trigger `payout_round`; the pot can only go to the
  next member in rotation. There is no function that lets anyone — organizer
  included — withdraw escrowed funds to an arbitrary address.
- A round pays out when everyone has contributed, **or** when the round
  deadline passes. Non-payers cannot lock the circle: the recipient receives
  what was collected and every miss is recorded on-chain.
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

Contract functions (`contracts/orbit-arisan/src/lib.rs`):

| Function | Who | What |
|---|---|---|
| `create_circle(organizer, token, contribution, max_members, round_interval_secs)` | organizer | Create a circle; organizer becomes first member/recipient |
| `join(circle_id, member)` | member | Join an open circle; join order = payout order |
| `start_circle(circle_id, organizer)` | organizer | Freeze membership, start round 0 |
| `cancel_circle(circle_id, organizer)` | organizer | Cancel before start only — active circles cannot be cancelled |
| `contribute(circle_id, member)` | member | Pay this round's fixed amount into escrow; late flag recorded |
| `payout_round(circle_id)` | anyone | Release the pot to the next member in rotation |
| `get_circle`, `has_paid`, `get_contribution`, `get_member_stats`, `next_recipient`, `circle_count` | anyone | Read state |

Safety properties:

- Escrowed funds can only leave through `payout_round`, to the predetermined
  recipient, for exactly the amount collected that round.
- Double payment in a round, non-member payment, joining a full/started
  circle, and organizer-only actions by others are all rejected with typed
  errors.
- Contributions use the asset's Stellar Asset Contract `transfer`, so member
  authorization is enforced by the token contract as well.

## Repository layout

```
contracts/orbit-arisan/   Soroban contract (Rust, soroban-sdk 30) + unit tests
frontend/index.html       Static testnet demo UI (Freighter or demo keypair)
docs/screenshot.png       Demo UI showing the completed testnet circle
scripts/demo-testnet.sh   End-to-end testnet demo via Stellar CLI
scripts/demo-testnet.mjs  Same demo via the JS SDK (writes testnet-proof.json)
scripts/complete-circle.mjs  Finishes remaining rounds of the demo circle
```

## Run it

Prerequisites: Rust (stable) with the `wasm32v1-none` target, and the
[Stellar CLI](https://developers.stellar.org/docs/tools/cli) 30.x.

```bash
rustup target add wasm32v1-none

# Unit tests (full rotation, deadline payout + miss recording, late payment,
# double-pay/non-member rejection, membership rules, parameter validation)
cargo test

# Build the contract Wasm
stellar contract build

# Full testnet demo: creates + funds three testnet identities with Friendbot,
# deploys, runs create/join/start/contribute/payout, prints contract ID
./scripts/demo-testnet.sh   # Stellar CLI path
# or, if the CLI cannot reach the RPC from your network:
cd scripts && npm install && node demo-testnet.mjs   # JS SDK path, same flow
```

Frontend: serve the folder statically and open it in a browser, e.g.
`python3 -m http.server -d frontend 8000`. The UI defaults to the deployed
testnet contract below and immediately renders circle 0 with its on-chain
member reputation table — no account needed to look. To play, either connect
Freighter (set to Testnet) or generate a throwaway demo keypair in the browser
and fund it with Friendbot. **Testnet only.**

![OrbitArisan demo UI showing the completed testnet circle and member reputation table](docs/screenshot.png)

## Testnet proof

Deployed and exercised on Stellar testnet on 19 Dec 2026
(full machine-readable proof in [`testnet-proof.json`](testnet-proof.json)):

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

## Roadmap

- Hosted demo for real community pilots (Freighter connection is in the UI;
  it still needs testing against a real Freighter install).
- Circles denominated in an IDR stablecoin so contributions match how arisan
  groups already think about money.
- Randomized or auction-based payout order (some arisan groups bid for early
  turns); optional late fee that compensates the round's recipient.
- Member reputation export (paid/late/missed history, already shown in the
  UI) usable across circles.
- Notifications before round deadlines; SEP-41 token support beyond SAC assets.
- Security review and mainnet deployment with small-value community circles.
