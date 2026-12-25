#!/usr/bin/env bash
# OrbitArisan end-to-end testnet demo.
# Creates three funded testnet identities, deploys the contract, and runs
# round 0 of a 3-member circle (create -> join x2 -> start -> contribute x3
# -> payout). The circle stays Active afterwards; scripts/complete-circle.mjs
# finishes the remaining rounds. Prints the contract ID as on-chain proof.
# Testnet only. Secrets stay in the local Stellar CLI config / ~/.stellar-orbit.
set -euo pipefail

export PATH="$HOME/workspace/tools/bin:$HOME/workspace/tools/cargo/bin:$PATH"
# Use the user-local Rust toolchain if present (no system install assumed).
[ -d "$HOME/workspace/tools/rustup" ] && export RUSTUP_HOME="$HOME/workspace/tools/rustup"
[ -d "$HOME/workspace/tools/cargo" ] && export CARGO_HOME="$HOME/workspace/tools/cargo"
cd "$(dirname "$0")/.."

NETWORK=testnet
CONTRIBUTION_STROOPS=100000000   # 10 XLM
INTERVAL_SECS=604800             # 7 days

mkdir -p "$HOME/.stellar-orbit"
chmod 700 "$HOME/.stellar-orbit"

for name in orbit-organizer orbit-member2 orbit-member3; do
  if ! stellar keys address "$name" >/dev/null 2>&1; then
    stellar keys generate "$name" --network "$NETWORK" >/dev/null
    echo "generated $name"
  fi
  # Fund via Friendbot if the account does not exist on testnet yet.
  addr=$(stellar keys address "$name")
  if ! curl -sf "https://horizon-testnet.stellar.org/accounts/$addr" >/dev/null; then
    curl -sf "https://friendbot.stellar.org?addr=$addr" >/dev/null
    echo "funded $name via Friendbot"
  fi
  # Keep a mode-600 copy of each secret outside the repo. Never printed.
  ( umask 077; stellar keys secret "$name" > "$HOME/.stellar-orbit/$name.secret" )
  echo "$name = $(stellar keys address "$name")"
done

ORGANIZER=$(stellar keys address orbit-organizer)
MEMBER2=$(stellar keys address orbit-member2)
MEMBER3=$(stellar keys address orbit-member3)
TOKEN=$(stellar contract id asset --asset native --network "$NETWORK")
echo "native XLM SAC = $TOKEN"

echo "== building contract =="
stellar contract build
WASM=target/wasm32v1-none/release/orbit_arisan.wasm
ls -l "$WASM"

echo "== deploying =="
CONTRACT_ID=$(stellar contract deploy --wasm "$WASM" --source orbit-organizer --network "$NETWORK")
echo "CONTRACT_ID=$CONTRACT_ID"

invoke() { # source function args...
  local source=$1; shift
  stellar contract invoke --id "$CONTRACT_ID" --source "$source" --network "$NETWORK" -- "$@"
}

echo "== create circle =="
CIRCLE_ID=$(invoke orbit-organizer create_circle \
  --organizer "$ORGANIZER" --token "$TOKEN" \
  --contribution "$CONTRIBUTION_STROOPS" --max_members 3 \
  --round_interval_secs "$INTERVAL_SECS")
echo "CIRCLE_ID=$CIRCLE_ID"

echo "== join =="
invoke orbit-member2 join --circle_id "$CIRCLE_ID" --member "$MEMBER2"
invoke orbit-member3 join --circle_id "$CIRCLE_ID" --member "$MEMBER3"

echo "== start =="
invoke orbit-organizer start_circle --circle_id "$CIRCLE_ID" --organizer "$ORGANIZER"

echo "== contribute (3 members x 10 XLM) =="
invoke orbit-organizer contribute --circle_id "$CIRCLE_ID" --member "$ORGANIZER"
invoke orbit-member2  contribute --circle_id "$CIRCLE_ID" --member "$MEMBER2"
invoke orbit-member3  contribute --circle_id "$CIRCLE_ID" --member "$MEMBER3"

echo "== state before payout =="
invoke orbit-organizer get_circle --circle_id "$CIRCLE_ID"

echo "== payout round 0 (pot goes to the organizer, first in rotation) =="
invoke orbit-organizer payout_round --circle_id "$CIRCLE_ID"

echo "== state after payout =="
invoke orbit-organizer get_circle --circle_id "$CIRCLE_ID"

echo
echo "DONE. Contract: $CONTRACT_ID  Circle: $CIRCLE_ID"
echo "Explorer: https://stellar.expert/explorer/testnet/contract/$CONTRACT_ID"
