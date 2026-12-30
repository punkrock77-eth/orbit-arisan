# Evaluating OrbitArisan in about two minutes

For Stellar Hacks: Full Orbit judges. Everything below is testnet-only,
self-operated, and unaudited — no real funds, no real-user pilot claimed.

## 1. See the finished default-enforcement run (no wallet, no install)

Open the live demo: <https://punkrock77-eth.github.io/orbit-arisan/>

It defaults to the v4 contract
`CD6MKPGSATGTMUJP5C3URKON6NZLO4FBILXXCNTTXLYSINGMXRIYA6RM`, circle 0:
3 members, 10 XLM per round, 20 XLM deposit each, member 3 never paid.
Pots paid 30 / 30 / 20 XLM, 80 XLM in and 80 XLM out, honest members
whole except network fees. If JavaScript or the RPC is unavailable, the
page shows a labelled static snapshot of the same recorded proof instead
of a blank card.

Machine-readable evidence: [testnet-proof-v4.json](testnet-proof-v4.json)
(17 transactions, independently checkable on stellar.expert).

## 2. Run the contract tests (one command)

```bash
cargo test
```

Expected: **17 passed, 0 failed.** Re-run and verified 30 Dec 2026 on
commit `7872517` (the same code the v4 proof was recorded against):
17/17 in 1.75s. CI runs the same command plus the demo-sync check on
every push (`.github/workflows/ci.yml`).

What the 17 tests cover, by property:

| Property | Tests |
|---|---|
| Rotation pays every member exactly once | `full_rotation_pays_every_member_once` |
| Deadline payout, late/missed recording | `payout_blocked_until_everyone_pays_or_deadline_passes`, `late_payment_is_recorded`, `empty_pot_does_not_mark_received_pot` |
| Membership and parameter validation | `membership_rules_enforced`, `double_payment_and_non_member_rejected`, `invalid_circle_parameters_rejected`, `oversized_parameters_rejected`, `invalid_deposit_rejected` |
| Payout-failure fallback (v3) | `failing_payout_becomes_pending_round_advances_then_claims`, `pending_payout_claimable_after_circle_completed`, `claim_without_pending_or_circle_rejected`, `claim_requires_recipient_auth` |
| Default enforcement (v4) | `never_payer_last_member_deposit_makes_everyone_whole`, `organizer_defaults_after_first_pot_deposit_covers`, `small_deposit_exhausted_pot_withheld_split_paid_up`, `deposit_refund_rules_and_cancel` |

Not covered by unit tests, stated plainly: storage-TTL archival over
~90 days, real-phone load time, and second-extension-account switching
in the wallet flow. See "Known limits, honestly" in the README.

## 3. The claim, exactly as strong as the evidence

- The organizer never custodies funds. Pots and deposits sit in the
  contract; `payout_round` is permissionless but can only pay the next
  member in rotation. There is no arbitrary-withdrawal function.
- A non-payer cannot profit **when the deposit is at least
  `(members − 1) × contribution`**. Below that, residual exposure of up
  to `(members − 1) × contribution − deposit` per early defaulter
  remains, and the README and demo say so. The demo UI defaults the
  deposit to full cover and warns when it is under-collateralized.
- Open membership and Sybil seat-stacking are **not** solved in v4:
  identity is unverified, reputation is per address, and each stacked
  seat must escrow its own deposit. Organizer approval / invite-only
  join is roadmap, deliberately not rushed into the judging window.

## 4. Where the rest of the evidence lives

- Demo video (84s, v2 run): [docs/demo.mp4](docs/demo.mp4)
- Hosted-origin wallet run (real extension popups, circle 3 completed):
  [hosted-proof.json](hosted-proof.json),
  [docs/hosted-extension-demo.mp4](docs/hosted-extension-demo.mp4)
- Version history with proofs v1–v4: README sections "Testnet proof",
  "Hardening pass (v2)", "Payout-failure fallback (v3)",
  "Default enforcement (v4)".
- Contract source: `contracts/orbit-arisan/src/lib.rs`; tests:
  `contracts/orbit-arisan/src/test.rs`.
