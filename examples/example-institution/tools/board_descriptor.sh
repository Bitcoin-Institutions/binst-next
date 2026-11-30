#!/bin/sh
# Build the Example Institution board descriptor and its testnet4 address, offline.
#   board_descriptor.sh <K1> <K2> <K3>
# Each K is an x-only key (64 hex) or a key expression such as [fp/86h/1h/0h]tpub…/0/*.
# Uses a throwaway testnet4 bitcoind with no peers; nothing touches the network.
set -eu
[ $# -eq 3 ] || { echo "usage: $0 K1 K2 K3" >&2; exit 2; }
# BIP341's provably unspendable internal key: no key-path spend, script path only.
NUMS=50929b74c1a04954b78b4b6035e97a5e078a5a0f28ec96d547bfee9ace803ac0
dir=$(mktemp -d)
port=$((49000 + $$ % 900))
trap 'bitcoin-cli -datadir="$dir" -testnet4 -rpcport=$port stop >/dev/null 2>&1 || true; sleep 1; rm -rf "$dir"' EXIT
bitcoind -datadir="$dir" -testnet4 -daemon -connect=0 -listen=0 -dnsseed=0 -rpcport=$port -rpcbind=127.0.0.1 -server >/dev/null
cli() { bitcoin-cli -datadir="$dir" -testnet4 -rpcport=$port -rpcwait "$@"; }
desc="tr($NUMS,multi_a(2,$1,$2,$3))"
info=$(cli getdescriptorinfo "$desc")
full=$(printf '%s' "$info" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["descriptor"])')
if printf '%s' "$desc" | grep -q '\*'; then addr=$(cli deriveaddresses "$full" "[0,0]"); else addr=$(cli deriveaddresses "$full"); fi
printf '{"descriptor": "%s", "address": %s}\n' "$full" "$(printf '%s' "$addr" | python3 -I -c 'import json,sys; print(json.dumps(json.load(sys.stdin)[0]))')"
