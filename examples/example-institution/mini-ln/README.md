# Mutinynet Lightning stack on the Mini (draft)

For Example Institution's Lightning steps (zap, LNURL-auth, hold invoice, preimage reveal). **Not deployed.
Every `docker compose up` needs Diego's OK.** Test coins only.

Mutinynet facts, from MutinyWallet/mutiny-net and blog.mutinywallet.com/mutinynet:
- It's a custom signet with 30-second blocks. That needs benthecarman's Core fork (`signetblocktime`; upstream
  bitcoin/bitcoin#27446 isn't merged), which the mutiny-net Dockerfile downloads.
- `signetchallenge=512102f7561d208dd9ae99bf497273e16f389bdbd6c4742ddb8e6b216e64fa2928ad8f51ae`,
  `addnode=45.79.52.207:38333`, `dnsseed=0`. P2P 38333, RPC 38332.
- Faucet https://faucet.mutinynet.com, explorer https://mutinynet.com, esplora https://mutinynet.com/api.
- The upstream Dockerfile defaults to RPC on 0.0.0.0, `rpcallowip=0.0.0.0/0` and `bitcoin`/`bitcoin`. The
  compose file overrides all three.

## Runbook (on the Mini, after the tunnel is up and Docker is healthy)
1. `cp .env.example .env` and fill it in:
   - a reviewed mutiny-net commit;
   - `rpcauth` from Core's `rpcauth.py`;
   - pinned LND and LNbits tags;
   - `DATA_DIR` on the external disk.
2. **Check before starting:** whether the mutiny-net image's entrypoint honours `command:` or writes its own
   `bitcoin.conf` from environment variables. If it writes its own, set `SIGNETCHALLENGE`, `ADDNODE` and
   `RPCAUTH` through the environment instead.
3. `docker compose up -d bitcoind`, then wait for `getblockchaininfo` to show `signet` at the tip on
   mutinynet.com.
4. `docker compose up -d lnd`, then `lncli --network=signet create` (keep the seed offline) and fund it from
   the faucet.
   - Open one channel to the faucet's node, `02465ed5be53d04fde66c9418ff14a5f2267723810176c9212b722e542dc1afb1b`,
     at `45.79.52.207:9735` (the address is inferred from its `--externalip`; confirm on mutinynet.com first).
5. `docker compose up -d lnbits`. In the admin UI create wallets for the treasurer and the member, enable
   LNURLp, and turn on zaps with the treasurer's Nostr key.
6. Expose LNbits over HTTPS with **Tailscale Funnel** (Diego, 2026-11-29). Funnel publishes to the internet,
   so mount only the two paths a zap needs: the Lightning-address lookup and the LNURL-pay callback. Never the
   LNbits UI, its API root, or `/lnurlp/api/v1` (that also serves the LNURLp management API, guarded only by an
   API key):
   ```bash
   tailscale funnel --bg --set-path /.well-known/lnurlp http://127.0.0.1:5000/.well-known/lnurlp
   tailscale funnel --bg --set-path /lnurlp/api/v1/lnurl/cb http://127.0.0.1:5000/lnurlp/api/v1/lnurl/cb
   tailscale funnel status
   ```
   - Funnel needs HTTPS certificates on in the tailnet, and the `funnel` node attribute for the Mini in the
     tailnet policy. Both are Diego's settings.
   - The address becomes `treasurer@<mini>.<tailnet>.ts.net`, which is `{{lnurl_address}}`. The LNURLp
     link's `nostrPubkey` becomes `{{lnurl_nostr_pubkey}}`.
   - Check the callback path against the pinned LNbits version before turning Funnel on, then check that the
     callback LNbits hands out is the public one: `curl https://<host>/.well-known/lnurlp/treasurer` must
     return a `callback` starting with `https://<mini>.<tailnet>.ts.net/lnurlp/api/v1/lnurl/cb/`. If it shows
     `http://` or `127.0.0.1`, LNbits isn't trusting Funnel's forwarded headers (set `FORWARDED_ALLOW_IPS`).
     `tailscale funnel reset` takes it all down.

## Checks
- `lncli --network=signet addholdinvoice <hash> 1000`, then `lookupinvoice`, then `cancelinvoice` (hold
  invoices work).
- `curl https://<host>/.well-known/lnurlp/treasurer` returns `allowsNostr: true` and `nostrPubkey`.
