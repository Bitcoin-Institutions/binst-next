# BINST Next

The web application of [BINST](https://github.com/Bitcoin-Institutions/BINST) (Bitcoin Institutions), written in Rust and compiled to WebAssembly. It supersedes the first pilot application.

An institution is an Ordinals inscription on Bitcoin. Its process definitions are child inscriptions. Instances of a process run on an L2 (Citrea). This app shows each institution as a tree of those three levels and lets you act on the tree. The protocol, its assumptions and its limitations are described in the [book](https://bitcoin-institutions.github.io/binst-pilot-docs/).

**Pilot on Bitcoin testnet4 and Citrea testnet. Unaudited. Use test coins only.**

## What works

| Area | State |
|---|---|
| Institution trees from live data (UniSat indexer + Citrea RPC), with a featured institution that needs no wallet | Working |
| Shareable URLs for every screen, including one instance | Working |
| Create an institution, define a process, start an instance, execute a step | Built; not yet exercised with each browser wallet |
| Sign elsewhere: a watch-only Taproot account whose PSBTs are signed by Sparrow, Bitcoin Core, Electrum or a hardware signer (file, copy/paste, animated BBQr/UR QR, camera scan back) | Institution and definition exercised on regtest and on testnet4 (reveals in blocks 164,634 and 164,679) with Bitcoin Core as the offline signer. The other signers and the file and QR transfers have not been exercised end to end |
| Your own servers: ord (`--index-addresses`), esplora/mempool and Citrea RPC, set under Settings | ord and esplora exercised on regtest |
| Home page with a three.js view of the featured tree (static tree under reduced motion) | Working |
| Members and roles on Nostr (NIP-58 badges issued by a key the holder vouches for with a BIP-322 signature) | Reading and verification working; binding and issuing not yet exercised with a wallet |
| Transferable membership: one control token and one token per role on Arkade signet (Ark Labs, beta); award by sending 1 unit, pass it on, check any address or token's issuer | Built; spike passed with three browser profiles on the default signet. Not yet exercised through the app's own page with a wallet |
| Step catalog (`binst-steps@1`, 36 types), version 1 definitions, payment presets | Built. Five types can be shown as verified; see [STEPS-CATALOG.md](STEPS-CATALOG.md) §2.5. No contract checks evidence |
| Bitcoin key authorising L2 steps, Ark treasury, covenant vault | Not built (see the Lab page) |

## What enforces what

| Claim | Enforced by |
|---|---|
| The institution exists | Bitcoin |
| Who controls it | Bitcoin, for who can spend the output. That the output carries the institution is an Ordinals indexing rule |
| The key named in the institution's `admin` field | Nobody: since the one-time reveal key it is a declaration, not proved by a signature |
| A process definition belongs to an institution | The indexer's rule that the child's reveal spent the parent's sat. Not a consensus rule. |
| Finding institutions and definitions | The UniSat indexer API, a trusted third party, or your own ord server (Settings) |
| Instance state and step order | The Citrea contract |
| That an instance has the steps of the definition it cites | Nobody: the contract accepts any steps, and the app does not compare them yet |
| Who may execute a step | Nobody yet: the pilot factory is open to anyone |
| Members and roles | Signatures only: shown in the app, not enforced on L2 |
| Who holds a membership token | The Arkade operator (a single operator, beta) and Bitcoin signet behind it. A holder is whoever the operator's indexer lists; who issued a token is read from the issuing transaction, since an asset's control asset is only a label |

## Run it

Requirements: Rust with the `wasm32-unknown-unknown` target, [Trunk](https://trunkrs.dev), Node 22. On macOS the C parts of `secp256k1` need Homebrew LLVM (`.cargo/config.toml` points to it).

The protocol crates are taken from a local checkout: `Cargo.toml` patches the `BINST-protocol` git dependency to `../../binst-protocol`. Clone [BINST-protocol](https://github.com/Bitcoin-Institutions/BINST-protocol) there. Building against the published repository, without the `[patch]` block, has not been confirmed since version 1 definitions were added to it on 4 December 2026.

```bash
cargo test --lib                 # unit tests, run natively
node scripts/dev-proxy.mjs       # indexer proxy on :8787
trunk serve --port 8090          # the app on http://localhost:8090
```

`scripts/dev-proxy.mjs` runs `api/indexer.js` (the same function Vercel serves) when `UNISAT_API_KEY` is set. Without a key, set `INDEXER_UPSTREAM` to the origin of a deployed copy of this app and it forwards there.

## Known limitations

- The body of an institution created here contains a field `vault`, which the published schema does not define. Such a body fails validation against the schema.
- The declared vault address does not hold the inscription. The inscription stays in an ordinary output of the wallet.
- No snapshot of the featured institution is bundled (`assets/featured.json` is `null`), so the featured tree requires the indexer.
- Children are looked for at the addresses where they are likely to be. A verified child held elsewhere is not listed.

## Layout

- `src/state.rs`, `src/store.rs`, `src/router.rs`: typed state with a pure update function, the one store, hash routes
- `src/load.rs`, `src/actions.rs`, `src/connect.rs`: network reads, signing and broadcasting, wallet sessions
- `src/render/`: HTML-string views and one delegated event listener
- `src/nostr.rs`, `src/bip322.rs`, `src/relay.rs`, `src/members.rs`: members and roles on Nostr
- `src/txbuilder.rs`, `src/inscribe.rs`, `src/citrea.rs`, `src/wallet.rs` and others: logic carried over from the earlier pilot web app
- `assets/js/hero.js`: the home page scene; `assets/vendor/three/`: three.js 0.186.1, unmodified
- `src/arkade.rs`, `assets/js/arkade.js`: Arkade membership tokens. The bridge holds the keys and loads lazily; reads and the issuer check are plain HTTP. `assets/vendor/arkade/0.5.6/`: the SDK bundled into one file (hashes in `PROVENANCE.md`)

`PROVENANCE.md` lists every file that came from another repository and what changed.

## Licence

MIT. See `LICENSE`. three.js is MIT and keeps its own licence file.
