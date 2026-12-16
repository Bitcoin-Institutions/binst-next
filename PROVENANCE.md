# Provenance

Files copied from `binst-pilot-webapp` at commit `dda2d1a` on 2026-11-16. The source repo was not modified.

| Source path | Changes |
|---|---|
| `src/txbuilder.rs` | none (verbatim); 2026-11-17: one-time reveal key as leaf and internal key instead of the admin key over NUMS; the parent tag encodes the index |
| `src/stack.rs` | none (verbatim) |
| `src/stack_plan.rs` | none (verbatim) |
| `src/auth.rs` | none (verbatim) |
| `src/fetch.rs` | none (verbatim) |
| `src/storage.rs` | none (verbatim) |
| `src/inscribe.rs` | wallet address read from the session store instead of hidden inputs; indexer module renamed; 2026-11-17: one-time reveal key signed in the page, wallet signs key-path inputs only (extension or PSBT hand-off), chain API from settings |
| `src/citrea.rs` | L2 address read from the session store instead of a hidden input; 2026-11-17: reads use the Citrea RPC from settings |
| `src/wallet.rs` | wallet-bar UI and DOM hidden-input state removed; session state lives in session.rs |
| `src/search.rs` | indexer half only (configuration, UniSat parsing, fetches) plus its tests; the search view is not carried over; 2026-11-17: the user's own ord server as a backend |
| `api/indexer.js` | none (verbatim) |
| `vercel.json` | none (verbatim; JSON cannot carry a header) |
| `.cargo/config.toml` | none (verbatim) |
| `scripts/inject-env.sh` | none (verbatim) |
| `LICENSE` | none (verbatim) |
| `src/wallet_picker.rs` | icon helpers only → `src/render/icons.rs`; `evm_connect_and_switch` rewritten in `src/connect.rs` to return the session |

## From other repos

| Source | Destination | Changes |
|---|---|---|
| `diegobianqui-site@28cf1ae:src/lab/constellation/viewer.js` | `assets/js/hero.js` | Kept the renderer guard, pixel-ratio cap, texture and sprite helpers and the comet idea; dropped the agent-session model, panels, controls and post-processing; nodes laid out as a three-level tree |
| `orchos-site@6d2f0a2:src/motion/motion.js` | `assets/js/motion.js` | The `fx` / `jsfx` gate only; the binding engine replaced by an IntersectionObserver for `.reveal` blocks |
| `three@0.186.1` (MIT), copied from `diegobianqui-site@28cf1ae:node_modules/three/build/` | `assets/vendor/three/` | None (see `assets/vendor/three/PROVENANCE`) |

## Approaches followed (no code copied)

| Source | Where | What |
|---|---|---|
| `ord` 0.27 `src/wallet/batch/plan.rs` (CC0) | `src/txbuilder.rs`, `src/reveal.rs` | The reveal key is a fresh key used as both the leaf key and the internal key, signed by the inscriber, with a `rawtr(<WIF>)` recovery descriptor |

## Arkade SDK bundle (F5, 2026-11-18)

`assets/vendor/arkade/0.5.6/arkade-sdk.js` is `@arkade-os/sdk@0.5.6` (MIT, npm tarball integrity `sha512-UMZ46a52Ny2NW0VnRqL52iXR8wIJekPLkxdogsS+RUjiJdxTJKKyOXFMWP/vJQzWjQdpSDDUPuEGHIL3Ko+smg==`) bundled with `esbuild@0.28.1` (published 2026-06-11) into one ESM file. Built outside the repo, with Diego's OK for the npm download, from a pinned lockfile: `npm install --ignore-scripts --legacy-peer-deps` from a `package.json` that names only those two versions, then `esbuild entry.js --bundle --format=esm --platform=browser --target=es2022 --minify --legal-comments=none`. The entry re-exports `Wallet`, `MnemonicIdentity`, `ArkAddress`, `RestOperatorProvider`, `ESPLORA_URL`, the two IndexedDB repositories, and `generateMnemonic`, `validateMnemonic` and the English `wordlist` from `@scure/bip39`. The build was run twice and gave the same bytes.

| File | sha256 |
|---|---|
| `assets/vendor/arkade/0.5.6/arkade-sdk.js` (916 KB, minified) | `f49e0eb44a88148de60e4ffc18ce6b0bed331f7a0affa4d041b79f56069eef46` |
| `package-lock.json` (48 packages, lockfileVersion from npm 10.9.3) | `350a8c4d8c57c0c3cd2036eadd808c95aa6c4aa404e111487714a68be293fc5c` |
| `package.json` | `31700ceb133bd3031a3eb485003661124e55f5cee4e3c0f83e2136b2a36940c6` |
| `entry.js` | `841811db3088269c24a15460afb24761816eb18b2e6583b57c6451e3c2f8758c` |
| `build.sh` | `771ff508747ba3c3cbdcbaa15e54a4e57c80ea4f229dc09ac4f8f55ab1ecc86a` |

Runtime dependencies in the lockfile: `@noble/curves@2.4.0`, `@noble/hashes@2.4.0`, `@noble/secp256k1@3.0.0`, `@scure/base@2.4.0`, `@scure/bip32@2.4.0`, `@scure/bip39@2.4.0`, `@scure/btc-signer@2.4.1`, `@bitcoinerlab/descriptors-scure@3.1.7` (+ `-core`, `miniscript@2.0.1`), `@marcbachmann/cel-js@8.0.0`, `bip68@1.0.4`, `micro-packed@0.11.1`, `ws-electrumx-client@1.0.5` (+ `isomorphic-ws`, `ws@8.23.0`), `lodash.memoize`, `uint8array-tools`, `varuint-bitcoin`. The lockfile, entry and build script are not vendored; a copy sits with this session's notes (`arkade-bundle-recipe/`).
