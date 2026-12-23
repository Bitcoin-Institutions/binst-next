# BINST step catalog, version 1

**Status, 23 December 2026.** The catalog (`assets/steps-catalog.v1.json`, 36 types), version 1 of the process definition in the schema, and the checks in the browser are implemented and on `main`. The contract that would verify evidence (R8, §5) and the one that would authorise steps by the holder's key (R7) are not deployed. The sample institution (§6) has not been published.

This is a design record. It was written on 2026-11-16, its §8 questions were answered on 2026-11-18, and later decisions are marked with their dates. Where it speaks of a proposal, read it together with this status. A summary for readers is in the [book](https://bitcoin-institutions.github.io/binst-pilot-docs/protocol/step-catalog.html).

The catalog defines a standard set of process step types built on payments, signatures and Nostr actions. It also plans one sample institution, `example-institution`, that uses them. Testnet only, never mainnet. Nothing here is broadcast or published.

Sources were checked on 2026-11-16. Each claim cites its URL, and "not verified" means the source could not be confirmed.

---

## 1. How steps are modelled today

| Layer | Where | What a step is |
|---|---|---|
| L1 inscription | `binst-protocol/schema/binst-metaprotocol.json`, `crates/binst-inscription/src/types.rs` | `StepDef { name, action_type? }`. The JSON schema limits `action_type` to `approval \| signature \| verification \| payment \| upload`, sets `v` to the constant 0, and uses `additionalProperties: false`. The serde type is lenient: unknown fields are ignored and `v` is not checked. |
| Citrea, open | `contracts/process/BINSTProcess.sol` | `steps[i] = {name, actionType}` takes free strings copied from L1 by `BINSTProcessFactory.createInstance`. `executeStep(status, string data)` can be called by anyone, and `data` is free evidence text. `executeStepWithPayment` takes cBTC. |
| Citrea, R7 (uncommitted, not deployed) | `BINSTProcessR7.sol` | `executeStepAuthorized(status, data, deadline, btcSig)`. It checks a BIP-322 P2TR signature from the holder key over `BINST step v1 …` and `sha256(data)` through the Schnorr precompile at `0x…0200`. `stepsHash = sha256(abi.encode(names, actionTypes))` commits to the step list. |
| binst-next | `src/model.rs` `Step { name, action }`, `src/load.rs` | `action` falls back to `"approval"`. The define form offers four actions (`render/detail.rs`). Execution sends `executeStep(1, "")`, with empty evidence. |
| binst-next Nostr (P4a) | `src/nostr.rs`, `src/members.rs` | The holder binds an issuer key with BIP-322. NIP-58 roles (30009/8) and a BINST revocation list (30078) are built on that. Roles are displayed only, not enforced on L2. |

Three facts make a catalog cheap to add:
- The L2 `actionType` is a free string, so a catalog ID fits as is, and R7's `stepsHash` commits to it.
- Existing readers ignore extra L1 step fields.
- Citrea can already check the main primitives:
  - SHA-256 (precompile 0x02);
  - BIP-340 Schnorr (0x200, 4,600 gas);
  - secp256k1 ECDSA recovery (`ecrecover`);
  - inclusion of a testnet4 transaction (light client at `0x3100…0001`).

Sources: https://docs.citrea.xyz/developer-documentation/schnorr-secp256r1 and https://docs.citrea.xyz/developer-documentation/system-contracts/bitcoin-light-client. Citrea testnet follows testnet4: https://www.blog.citrea.xyz/citrea-testnet-live-on-bitcoin-testnet4

## 2. Conventions

### 2.1 Type ID and version
`<family>.<name>@<major>`, for example `ln.bolt11-pay@1`, in lowercase ASCII with at most 32 characters, so it stays cheap as an L2 string. A breaking change to the params or evidence bumps the major version. Additive optional fields do not. Families are `ln`, `cashu`, `fedimint`, `btc` and `nostr`.

### 2.2 Verification levels
| Level | Meaning | Contract needed |
|---|---|---|
| **C (contract)** | Citrea checks the evidence itself, and the step cannot advance without valid evidence. | A new **R8** verifier contract (§5). It is not in R7. |
| **A (attested)** | A named role key (the holder through R7, or a Nostr role key) signs that it checked the evidence. The contract checks only that signature. | R7 today for the holder. R8 for other roles. |
| **X (client)** | Only a client can check, because the check needs a third party: a mint, a federation, a relay, DNS/HTTPS or a Lightning node. The evidence is stored, and anyone can re-run the check later if the third party still answers. | None. It works today with `executeStep(…, data)`. |

The open `executeStep` accepts anything. With it, every level is in practice X plus a check in the explorer. The levels show what each step type *can* reach.

### 2.3 Binding a payment to a step
A preimage or a txid proves that something was paid, not who paid it or what for. Every Lightning hop learns the preimage on settlement. Each payment step therefore commits to the step. The commitment is
`binst_ref = sha256("BINST pay v1\nchain:5115\ninstance:<addr>\nstep:<i>\npayer:<pubkey or ->")`
and it travels in whatever field the rail offers:

| Rail | Field that carries `binst_ref` |
|---|---|
| BOLT11 | `h` (description hash) |
| LNURL-pay | **none.** A LUD-12 comment reaches the server, but LUD-06/12 do not commit it into the invoice (the description hash covers the metadata only), so it proves nothing. |
| Zap | a tag in the zap request |
| Cashu payment request | `id` (NUT-18) |
| On-chain | an `OP_RETURN` output |

The verifier checks the commitment as well as the payment. A rail with no commitment field (LNURL-pay, the Cashu mint and melt quotes, Fedimint's LN gateway) proves only that *an* invoice was paid; the browser shows those steps as **"payment proven, link to step not proven"**, never ✓.

### 2.5 What ✓ means in the browser (review fix, 2026-12-01)
The browser shows ✓ (`Verified`) only when the evidence is bound to **this step** and to the counterparty the step's params pin, and every part of that binding is checked here. Everything else is `Unchecked` with the reason: a role that is not resolved yet (any key would pass), a block root not fetched from testnet4, a mint keyset not fetched from the mint, or a third party. As of this pass, ✓ is reachable for `ln.bolt11-pay`, `nostr.nwc-pay`, `ln.preimage-reveal`, `ln.lnurl-auth` with a `linking_key`, and `nostr.zap`. `ln.preimage-reveal` is weaker than the rule above: the preimage is checked against the hash in the definition only, so it is not bound to one instance. A **C** level in §3 says what the R8 contract *can* check, not what the browser checks today.

### 2.4 Signers are not step types
NIP-07, a NIP-46 bunker, UniSat or Xverse, a PSBT signer (Sparrow or a hardware device, see `WALLETS.md`) and NWC (NIP-47) are ways to *produce* evidence. A template names the step type and a role. The member picks the signer.

---

## 3. The catalog

Columns: **Requires** (params fixed in the template, or filled in per instance), **Evidence** (what goes into `data`), **Verify** (level and how), **Trust**, **Networks**.

### 3.1 Lightning
Spec: BOLT11 https://github.com/lightning/bolts/blob/master/11-payment-encoding.md · BOLT12 (merged 2024-09-24, PR #798) https://github.com/lightning/bolts/pull/798 · LUDs https://github.com/lnurl/luds

| ID | Requires | Evidence | Verify | Trust | Networks |
|---|---|---|---|---|---|
| `ln.bolt11-pay@1` | `amount_msat`, `payee_node_id`, `binst_ref` in `h` | the `bolt11` string and the `preimage` | **C**: `sha256(preimage) == p`. Recover the signer of `sha256(hrp‖data)` (64-byte sig plus recovery id) with `ecrecover`, and compare it with `payee_node_id`. Check `h == binst_ref` and the amount. | The payer's wallet: self-custody node or custodial. The payee is bound by node id. | Mutinynet, signet, regtest. Testnet4 Lightning not verified. |
| `ln.bolt12-pay@1` | `offer` (`lno…`), `amount_msat`, `payer_note = binst_ref` | the invoice and `preimage`, or a **payer proof** (`lnp…`) | **A** now. **C** is possible later: the signature is BIP-340 over a TLV Merkle root (tag `lightninginvoicesignature`), which is heavy in Solidity. The payer proof (BOLTs PR #1346, merged 2026-07-27) also proves *who* paid. | Same as BOLT11, plus the payer's key in the proof. | Implementations are CLN (`createproof`, experimental since v26.06), LDK and Eclair. LND support is in progress. https://github.com/lightning/bolts/pull/1346 · https://bitcoinops.org/en/topics/offers |
| `ln.keysend@1` | `payee_node_id`, `amount_msat` | the payment hash and the payee's receipt | **A only**. The payer chooses the preimage (TLV 5482373484), so the preimage proves nothing. The payee role must sign a receipt. https://github.com/lightning/blips/blob/master/blip-0003.md | The payee's word. | Same as BOLT11. Use it for tips, never for dues. |
| `ln.lnurl-pay@1` | `lnurl` or `lightning_address` (LUD-16), `amount_msat` | the callback's `bolt11` and `preimage`, plus the optional LUD-21 `verify` response | **C** for the invoice, as in BOLT11. **X** for resolving the address (HTTPS/DNS) and for LUD-21 (`settled`, `preimage`). https://github.com/lnurl/luds/blob/luds/21.md | The LNURL server and its domain. | Wherever the server runs. |
| `ln.lnurl-withdraw@1` | `max_msat`, recipient role | the recipient's `bolt11` and the institution's payment record | **A** (treasurer). The recipient wrote the invoice and already knows the preimage, so only the payer side can say it paid. LUD-03. | The institution's wallet. | As above. |
| `ln.hold-invoice@1` | `payee_node_id` (required: the browser refuses an invoice from any other node, and mainnet invoices), `amount_msat`, `payment_hash = H` from the **releaser**, `cltv_expiry` (the invoice's final CLTV; it must outlast the whole escrow, e.g. about 2,000 blocks on Mutinynet's 30-second blocks) | the `bolt11` with hash H, and the payee's "accepted" attestation | **A** (payee) that the HTLC is held. The bolt11 itself is **C**. The release is a later `ln.preimage-reveal@1`. LND: `AddHoldInvoice` / `SettleInvoice`, https://api.lightning.community/api/lnd/invoices/add-hold-invoice/index.html. CLN: the daywalker90/holdinvoice plugin. | The payee cannot settle without the preimage. The payer is refunded on cancel or timeout. The hold is bounded by the final CLTV delta, so hours up to about a day. That bound is an inference, not documented. The hold also locks channel liquidity. | LND or CLN on Mutinynet or regtest. |
| `ln.preimage-reveal@1` | `payment_hash = H` from an earlier step | `preimage` | **C**: `sha256(preimage) == H`. This one primitive releases a hold invoice and a Cashu HTLC at the same time. | None beyond SHA-256. | Any. |
| `ln.lnurl-auth@1` | `k1 = binst_ref`, `linking_key` registered for the role (without it any key passes, so the browser shows Unchecked) | `k1`, `key` (33-byte compressed), `sig` (DER) | **C**: DER to (r, s), then `ecrecover` with v = 27 or 28 compared against the decompressed `key` (modexp 0x05, already used in R7). LUD-04/05: the key is derived per domain (m/138'/…), so it must be registered once per domain. https://github.com/lnurl/luds/blob/luds/04.md | Self-custody key. | No network needed: it is a pure signature. |

### 3.2 Cashu ecash
Spec: https://github.com/cashubtc/nuts. Tokens are V4 `cashuB` (CBOR). V3 `cashuA` is deprecated (NUT-00). BOLT11 specifics are now in NUT-23 and BOLT12 in NUT-25. On-chain minting is NUT-30.
**Trust: custodial mint.** It is a single operator, and blind signatures (BDHKE) hide who holds which token. The mint can refuse or rug. This is not self-custody of BTC.

| ID | Requires | Evidence | Verify | Trust | Networks |
|---|---|---|---|---|---|
| `cashu.mint@1` | `mint_url`, `unit`, `amount` | the quote's `bolt11` and `preimage` | **C** for the Lightning leg (as BOLT11). **X** for the quote state (NUT-04, NUT-23, NUT-20 signed quotes). | Mint. | testnut |
| `cashu.melt@1` | `mint_url`, the `bolt11` to pay | the melt response's `payment_preimage` and the `bolt11` | **C**, as BOLT11 (NUT-05). | Mint pays out. | testnut |
| `cashu.send@1` | `mint_url`, `amount`, payee role | proofs `{amount, Y = hash_to_curve(secret), C, dleq: {e, s, r}}` and the mint `keyset` (amount → key). Publish only Y values, never live secrets: the browser refuses evidence that carries an unlocked proof's secret next to `C`, because together they are spendable ecash. The keyset comes from the evidence and is **not yet fetched from `mint_url`**, so every Cashu step shows Unchecked. | **X**. DLEQ (NUT-12) proves the mint signed with `A`, offline. NUT-07 state check shows the proofs are SPENT once the payee swaps them. DLEQ needs arbitrary-base EC multiplication, which is not practical on Citrea. https://github.com/cashubtc/nuts/blob/main/12.md | Mint. DLEQ does **not** prove unspent. | testnut |
| `cashu.receive@1` | links to a `cashu.send` or nutzap step | NUT-07 states = SPENT, plus the receiver's attestation | **A** (receiver or treasurer) and **X** (NUT-07). NUT-03 swap. | Mint. | testnut |
| `cashu.p2pk-lock@1` | `pubkeys[]`, `n_sigs` (multisig), optional `locktime`, `refund[]`, `n_sigs_refund`, `sigflag` | proofs `{amount, Y, C, dleq}` and the mint `keyset` (amount → key); the NUT-10 secrets are added only after redemption, and the browser then matches each against the step's lock; then the spending witness signatures | **C** for the witnesses: each one is BIP-340, so the contract checks that the required keys signed. **X** that the mint accepted the spend. NUT-10/11. If the locktime passes with no refund tag, anyone can spend. https://github.com/cashubtc/nuts/blob/main/11.md | Mint, and the keys for the spend condition. | testnut lists NUT-10/11/12/14 in `/v1/info`. |
| `cashu.htlc-lock@1` | `hashlock = H`, **`pubkeys[]` (required: the grantee lock)**, optional `locktime`, `refund[]` | proofs `{amount, Y, C, dleq}` and the `keyset`; the secret (kind HTLC, `data = H`, `pubkeys` tag) only after redemption. Without a `pubkeys` lock, anyone who sees H's preimage could redeem first, so the browser refuses such a secret | **X** for the lock. The release is `ln.preimage-reveal@1` (**C**). NUT-14. Unlike a hold invoice, it can run for any length of time. https://github.com/cashubtc/nuts/blob/main/14.md | Mint. | testnut |

Test mints: https://testnut.cashu.space and https://nofees.testnut.cashu.space, both "unbacked fake ecash" (https://docs.cashu.space/faq). `/v1/info` reports cdk-mintd 0.18.1. Whether quotes are paid automatically is not verified. No Mutinynet mint was verified. Implementations: Nutshell 0.22.1, CDK 0.18.3, cashu-ts 4.13.1 (release pages). Wallets listed by the NUTs README: Cashu.me, Minibits, Macadamia, Sovran. eNuts is no longer listed, and its maintenance status is not verified.

### 3.3 Fedimint ecash
Spec and docs: https://github.com/fedimint/fedimint · https://docs.fedimint.org.
**Trust: federation.** Guardians hold the funds in a t-of-n setup with AlephBFT consensus, where t = n − f (https://docs.fedimint.org/crypto/dkg.html). Ecash is threshold blind BLS over BLS12-381 (https://docs.fedimint.org/crypto/tbs.html). This is not self-custody of BTC.

| ID | Requires | Evidence | Verify | Trust | Networks |
|---|---|---|---|---|---|
| `fedimint.join@1` | `federation_id`, the 48-byte id inside the `fed1…` invite code (https://docs.rs/fedimint-core/0.9.1/src/fedimint_core/invite_code.rs.html) | the member's attestation that the client config's federation id matches | **A/X**. This is setup, not proof. | Federation. | Mutinynet or regtest |
| `fedimint.ecash-pay@1` | `federation_id`, `amount`, payee role | the payee's reissue result and attestation | **A** (payee) and **X**. Notes can be checked offline with a pairing check, but that does not show they are unspent. No BLS precompile was found on Citrea (EIP-2537 not documented). | Federation. | as above |
| `fedimint.ln-pay@1` | `bolt11` | `preimage` | **C**, as BOLT11. The gateway "cannot steal" but can fail. LNv2 sends from WASM panic in v0.13.0, with a fix planned for 0.13.1 (https://github.com/fedimint/fedimint/releases). | Federation plus gateway. | as above |
| `fedimint.peg-in@1` / `fedimint.peg-out@1` | `amount`, peg-in address | the on-chain `txid:vout` | **X**. Test federations run on Mutinynet or regtest, which Citrea does not follow. On testnet4 it would be **C** through the light client. The confirmation count and fees were not verified. | Federation multisig. | Mutinynet or regtest |
| `fedimint.guardian-threshold@1` | — | — | **Not offered.** The federation exposes no general-purpose threshold signature a client could check (not verified). Guardian approval is modelled as `nostr.threshold-sign@1` or `btc.psbt-cosign@1` over the guardians' own keys. | — | — |

Test federations: the Fedi Alpha Mutinynet federation (https://github.com/fedibtc/fedi-alpha) is not verified as live, and its invite code was not found. Running our own on regtest or Mutinynet with devimint is more dependable. The browser SDK is unclear: the fedimint-web-sdk README says it is unpublished, but the repo lists a 0.1.0 release on 2026-11-10. Check npm before depending on it.

### 3.4 On-chain BTC (testnet4)
Spec: BIP321 (Complete; replaces BIP21) https://github.com/bitcoin/bips/blob/master/bip-0321.mediawiki · BIP174/370 (Deployed) · BIP322 (Complete) https://github.com/bitcoin/bips/blob/master/bip-0322.mediawiki · BIP65/68/112 · BIP327 MuSig2 (Deployed) · BIP445 FROST (Draft, about 2026-01).
**Trust: self-custody.** It is final after confirmations. The Citrea testnet light client's finality depth is 100 blocks, per the docs linked in §1.

| ID | Requires | Evidence | Verify | Trust | Networks |
|---|---|---|---|---|---|
| `btc.pay@1` | `script_pubkey` (or a BIP321 URI), `amount_sat`, `binst_ref` | the raw tx, block height, header and Merkle proof. The browser refuses an empty branch and 64-byte transactions, and shows Unchecked until it fetches the block root from testnet4 itself (a root taken from the evidence proves nothing) | **C**: `verifyInclusionByTxId(height, txid, header, proof, index)` on the light client, then parse the outputs for the value, the scriptPubKey and an `OP_RETURN` equal to `binst_ref`. Store used outpoints so one payment cannot serve two steps. This proves inclusion, **not** that the output is unspent. | Self-custody. | **testnet4** for **C**. Signet or regtest give **X** only. |
| `btc.psbt-cosign@1` | `descriptor` (e.g. `tr(NUMS,multi_a(2,K1,K2,K3))` or `wsh(multi(2,…))`), `m`, `n` | the final tx's inclusion, plus the funding tx that shows the spent prevout's script | **C**: inclusion as in `btc.pay`, and the prevout script equals the descriptor's script. The PSBT exchange itself (BIP174 v0 or BIP370 v2) is **X**. | Self-custody. m of n keys must sign. | testnet4 |
| `btc.bip322-sign@1` | `signer_role`, `message` template | the `tb1p…` `address` and the base64 witness, over `BINST sign v1\nchain:5115\ninstance:<addr>\nstep:<i>\nmessage:<message>`, so a signature made for anything else fails. Unchecked until the address is resolved to the role | **C** for P2TR. R7's `BIP322P2TR` library already does this. P2WPKH is possible with `ecrecover` plus a hash160 check (R8). Support: UniSat documents simple BIP-322; Xverse, Leather, Sparrow and Core are not verified. | Self-custody key. | No network needed. |
| `btc.timelock@1` | `kind` (`cltv` or `csv`), `value`, `script_pubkey` | the funding tx, then the spending tx's inclusion with its nLockTime or nSequence | **C**: two inclusion proofs, plus a check that the spend's nLockTime is at least `value` (CLTV) or the input's relative lock holds (CSV). BIP65/112/68. | Self-custody. | testnet4 |
| `btc.height-reached@1` | `height` | none | **C**: `getBlockHash(height) != 0` on the light client. This gives a waiting period with no transaction. | Citrea's view of Bitcoin. | testnet4 |
| `btc.vault-spend@1` *(context, later)* | the institution's miniscript `vault` (vault.rs), or a CTV template | inclusion of the spend | **C** for inclusion. A spend that moves the inscription sat is a holder change, which R7 rule 3 must read. CTV runs on the Inquisition signet only (see TECH-EVAL). | Self-custody or covenant. | testnet4 or signet |

### 3.5 Nostr actions
Spec: https://github.com/nostr-protocol/nips. An event's id is `sha256([0,pubkey,created_at,kind,tags,content])` with no whitespace, and `sig` is BIP-340 over the id (NIP-01). A Nostr key is therefore a BIP-340 key, the same kind Citrea's precompile checks.
**Trust:** the signature is self-custody. *Availability* depends on relays, which can withhold events. Every evidence blob therefore carries the full signed event, not just its id.

| ID | Requires | Evidence | Verify | Trust | Networks |
|---|---|---|---|---|---|
| `nostr.event-sign@1` | signer role (pubkey or badge), `kind`, required tags (`["binst", instance, step]`), optional content template | the full signed event | **C**: the contract rebuilds the serialized array from the fields, hashes it with `sha256` and checks the Schnorr signature with `0x200`. It also checks the required tags. Content is limited to characters that need no escaping, or else the contract escapes `\n \" \\ \r \t \b \f` as NIP-01 does. | Self-custody key. Relays only affect availability. | Public relays (damus, nos.lol, primal). Throwaway relays for tests. |
| `nostr.label@1` | as above, with `kind = 1985`, `L = binst`, `l = <label>` (e.g. `dues-paid`), and a target `a`/`e`/`p` | the signed event | **C**, as `event-sign`. NIP-32: https://github.com/nostr-protocol/nips/blob/master/32.md | as above | as above |
| `nostr.threshold-sign@1` | `k`, `signer_role`, `kind` (default 7), `proposal_step` | the `proposal` event and k signed votes, each of the pinned kind with an `e` tag on the proposal. Unchecked until the board role is resolved: until then any k keys pass | **C**: k distinct signers, each checked as `event-sign`. That costs about k × (4,600 gas plus hashing). | k self-custody keys. | as above |
| `nostr.poll@1` / `nostr.poll-tally@1` | poll: `options`, `endsAt`, `polltype`. Tally: eligible voters, quorum, winning option | the poll event (kind 1068) and the response events (kind 1018) | **C** for the signatures and the eligibility list. The tally counts the latest response per pubkey before `endsAt`. NIP-88 is in the index but marked **draft**. https://github.com/nostr-protocol/nips/blob/master/88.md | Voters' keys. The voter list comes from the badges. | as above |
| `nostr.zap@1` | recipient `lud16`, its `nostrPubkey` (`zapper_pubkey`), `recipient_pubkey`, `amount_msat`, `binst_ref` tag in the request. The invoice must pay at least `amount_msat`, request and receipt must name the recipient in `p`, and the embedded request is re-verified | zap request 9734 (signed by the payer), zap receipt 9735 (signed by the LNURL server), `bolt11` and `preimage` (optional in the spec, **required here**) | **C**: both signatures, `sha256(preimage) == p`, and the bolt11 signature. NIP-57 itself says a receipt "is not a proof of payment". The preimage and the invoice signature are what make it one. https://github.com/nostr-protocol/nips/blob/master/57.md | The LNURL server (zapper) issues the receipt. | Mutinynet or regtest Lightning plus public relays. |
| `nostr.nwc-pay@1` | an NWC connection, which the member supplies and is never stored | the `pay_invoice` result's `preimage` and the bolt11 | **C**, as `ln.bolt11-pay`. NIP-47 messages are encrypted with NIP-44 v2 or NIP-04. Kinds 13194/23194/23195. https://github.com/nostr-protocol/nips/blob/master/47.md | The wallet service, custodial or the member's own node. | as above |
| `nostr.nip05@1` | `name@domain` | the pubkey, the fetched `nostr.json`'s sha256 and the fetch time | **X**: HTTPS and DNS, and the answer can change at any time. NIP-05 identifies a key; it does not verify a person. https://github.com/nostr-protocol/nips/blob/master/05.md | Domain owner. | None. |
| `nostr.badge-award@1` | badge definition `30009:<issuer>:binst:<id>:role:<slug>` (binst-next P4a) | the kind 8 award | **C** for the issuer's signature. **X** for the issuer binding: BIP-322 from the holder, already in `src/nostr.rs`. Awards cannot be revoked by protocol, so BINST uses its own revocation list (30078). Profile badges are kind 10008. https://github.com/nostr-protocol/nips/blob/master/58.md | Issuer key. | as above |
| `nostr.member-list@1` | a NIP-51 follow set (30000) signed by the issuer, or a NIP-29 group | the list event | **C** for a NIP-51 list (issuer signature). NIP-29 member lists (39002) are signed by the **relay's** key, so the relay is the trust anchor (**A** by the relay). https://github.com/nostr-protocol/nips/blob/master/51.md · https://github.com/nostr-protocol/nips/blob/master/29.md | Issuer, or the relay for NIP-29. | NIP-29 relays exist (relay29), but none was verified as live. |
| `nostr.nutzap@1` | the recipient's kind 10019 (mint, relays, lock pubkey, which must not be the main key), `amount` | kind 9321 naming the step, with `proof` tags (P2PK-locked to the 10019 key, **DLEQ required**), `u` (mint) and `p`; the evidence adds the mint `keyset`. The proofs are read from the event's own tags | **C** for the event signature. **X** for the DLEQ and for redemption (NUT-07). NIP-61 (and NIP-60, a draft). https://github.com/nostr-protocol/nips/blob/master/61.md | Mint plus relays. | testnut plus relays. |

NIP-46 (bunker, kind 24133) and NIP-07 are **signers** (§2.4), not step types. NIP-03 OpenTimestamps is left out: the README marks it "unrecommended: vulnerable to one specific attack".

### 3.6 What Citrea can verify itself
| Primitive | Citrea mechanism | Step types |
|---|---|---|
| SHA-256 preimage | precompile 0x02 | `ln.preimage-reveal`, every Lightning payment, Cashu HTLC release |
| BIP-340 Schnorr | 0x200 (Tangerine upgrade) | every Nostr event, `btc.bip322-sign` (P2TR), Cashu P2PK witnesses, zap request and receipt |
| secp256k1 ECDSA | `ecrecover`, modexp 0x05 to decompress keys | BOLT11 payee signature, LNURL-auth, BIP-322 P2WPKH |
| Bitcoin inclusion | light client `0x3100…0001` | `btc.pay`, `btc.psbt-cosign`, `btc.timelock`, `btc.height-reached` |
| **Not on Citrea** | — | Cashu DLEQ (EC multiplication on an arbitrary base point); Fedimint BLS (no EIP-2537 found); anything that needs a mint, a federation, a relay, DNS or proof that an output is unspent. These are **A** or **X**. |

---

## 4. How a ProcessTemplate references a step type

**Proposal: template schema v1, a versioned extension that v0 readers can still read.**

```json
{
  "v": 1, "type": "process_template", "name": "example-membership-dues",
  "institution_id": "<id>i0",
  "catalog": { "id": "binst-steps@1", "sha256": "<sha256 of assets/steps-catalog.v1.json>" },
  "steps": [
    { "name": "example-dues-zap", "action_type": "payment",
      "step": "nostr.zap@1", "role": "example-member",
      "params": { "lud16": "treasurer@…", "amount_msat": 21000 },
      "verify": "C" }
  ]
}
```

- `step` holds the catalog ID. `action_type` stays and comes from a fixed mapping: payments → `payment`, signatures and Nostr → `signature`, threshold and poll → `approval`, NIP-05 and receive → `verification`. The old webapp and current readers then still show something sensible.
- `params` is validated against the per-type param list in the catalog file. Each param has a `kind` (`msat`, `hex32`, `pubkey`, `slug`, `url`, `enum:a|b`, and so on) that `steps.rs` checks; this is simpler than full JSON Schema. Large params, such as a descriptor, can go in as `params_hash` plus a URL.
- In the JSON schema, `v: 1` gets its own `$defs/process_template_v1`. v0 stays exactly as it is. **This must land (S2) before any v1 template is inscribed (M4 phase B2–B7)**: the published schema has `v: const 0` and `additionalProperties: false`, so a schema validator rejects v1 inscriptions, which cannot be changed afterwards. S2 should also decide whether a template cites the catalog by hash (`catalog_sha256` of the JSON file) until the catalog is inscribed (S5), because `binst-steps@1` names a file that can still change. **Decided in S2 (2026-12-04):** `catalog` is `{id, sha256}`, the SHA-256 (lowercase hex) of the exact catalog file bytes, and every catalog step needs a `role`; `catalog.inscription_id` is reserved for S5. binst-next writes this form (`steps::catalog_ref`) and still reads templates that carry the bare string.
- In `binst-inscription`, `StepDef` gains optional fields `step`, `role`, `params` (`serde_json::Value`) and `verify`. Existing v0 tests are unchanged. That is a change in `binst-protocol` and needs Diego's OK. Until then, binst-next reads these fields from the raw JSON itself.
- **On L2**, `createInstance(templateId, names, actionTypes)` passes the **catalog ID** as `actionTypes[i]`, for example `"nostr.zap@1"`. R7's `stepsHash` then commits to the step types with no contract change. R8 also commits `sha256(params)` per step.
- The **catalog** ships as `assets/steps-catalog.v1.json` in binst-next: IDs, param and evidence schemas, verify level, trust and networks, generated from this document. An inscription of the catalog that templates could cite by ID is an open question (§8).

## 5. Contract path (R8, proposed, not built)
`BINSTProcessR8` extends R7:
- `executeStepWithEvidence(status, bytes evidence, deadline, sig)` dispatches on `keccak256(actionType)` to a verifier library, one per **C** type. Every library is fail-closed, the same rule R7 follows.
- An `A` step requires a valid signature from the step's role key: BIP-340 for Nostr roles, BIP-322 for Bitcoin roles.
- An `X` step behaves like the open `executeStep` and is labelled as such in the UI.
- Replay guards cover outpoints, preimages and event ids already used.
- The verifiers are built in this order: preimage, Nostr event (one signature and threshold), BOLT11, BIP-322 P2WPKH, and Bitcoin inclusion (`btc.pay`, timelock, height).
- Before any deploy, the `bitcoin-kit:bitcoin-protocol-reviewer` agent reviews it and Hardhat tests use real vectors. Diego deploys it, as M3 is for R7.

---

## 6. Sample institution: `example-institution`

- **Name:** "Example Institution", with the slug `example-institution` in the Nostr `d` tag (Q8). **Description:** "Sample institution exercising the BINST step catalog. Testnet only."
- Inscription IDs are txids and cannot start with "example". The names, slugs, roles, step names and Nostr `d` tags all do.
- **Roles** (NIP-58, binst-next P4a): `example-treasurer`, `example-board-member` ×3 and `example-member`.
- **Keys** are all test keys:
  - the holder's Taproot key on testnet4 (Diego's wallet);
  - three board keys for the 2-of-3: UniSat, Sparrow and a hardware signer (Q4);
  - one Nostr key per role;
  - one Lightning node on Mutinynet (Q5).

### 6.1 Processes (each one is a testnet4 child inscription, template v1)
| Process | Steps (name → type) | Families exercised |
|---|---|---|
| `example-membership-dues` | `example-dues-zap` → `nostr.zap@1` · `example-dues-receipt` → `nostr.label@1` (treasurer, `dues-paid`) · `example-member-badge` → `nostr.badge-award@1` | Lightning (LNURL-pay, BOLT11 under the zap), Nostr |
| `example-membership-dues-ecash` | `example-dues-nutzap` → `nostr.nutzap@1` · `example-dues-redeemed` → `cashu.receive@1` · `example-dues-ecash-receipt` → `nostr.label@1` | Cashu (P2PK, DLEQ, swap), Nostr |
| `example-board-approval` | `example-board-proposal` → `nostr.event-sign@1` (chair posts the proposal) · `example-board-vote` → `nostr.threshold-sign@1` (2 of 3 board keys sign the proposal id; NIP-88 polls left out while draft, Q7) · `example-board-chair-signoff` → `btc.bip322-sign@1` · `example-board-cosign` → `btc.psbt-cosign@1` (2-of-3 `multi_a`, pays out with `binst_ref` in `OP_RETURN`) | Nostr, on-chain (PSBT, BIP-322, inclusion) |
| `example-member-onboarding` | `example-onboarding-login` → `ln.lnurl-auth@1` · `example-onboarding-nip05` → `nostr.nip05@1` · `example-onboarding-address` → `btc.bip322-sign@1` · `example-onboarding-badge` → `nostr.badge-award@1` | Lightning (auth), Nostr, on-chain signature |
| `example-grant-escrow` | `example-grant-lock-ln` → `ln.hold-invoice@1` (hash H, pinned to the treasurer's node, final CLTV 2,000 blocks) · `example-grant-lock-ecash` → `cashu.htlc-lock@1` (same H, locked to the grantee's key, refund to the funder after the locktime) · `example-grant-deliverable` → `nostr.event-sign@1` (grantee) · `example-grant-review` → `nostr.threshold-sign@1` (2 of 3 board) · `example-grant-release` → `ln.preimage-reveal@1`, which releases both locks at once | Lightning (hold invoice, preimage), Cashu (HTLC), Nostr |
| `example-treasury` | `example-treasury-reserve` → `btc.timelock@1` (CLTV reserve on testnet4). The Fedimint steps (`fedimint.join`, `peg-in`, `ln-pay`) return once the browser SDK's LNv2 WASM panic is fixed (Q6) | on-chain timelock |

Every family except Fedimint appears at least twice, and every process but `example-treasury` mixes at least two families. The `fedimint.*` types stay in the catalog. A second `example-board-approval` instance ends in **Rejected**, to show that path.

### 6.2 Where each part lives
| Part | Medium |
|---|---|
| The institution and the six templates | **testnet4 inscriptions** (children by spending the parent sat) |
| The 2-of-3 treasury output and its spend; the CLTV reserve and its spend | **testnet4 transactions** |
| One instance per template, plus the rejected one; every step execution with its evidence in `data` | **Citrea testnet** (R7 today; R8 once deployed) |
| Issuer binding, roles, awards, receipts, board proposal and signatures, deliverable, approvals, nutzap, 10019, revocation list | **Nostr events** |
| Lightning payments (zap, hold invoice) | **Mutinynet** (not public chain state; a Lightning payment is never public, which is why the preimage and the signatures are the evidence) |
| Ecash | **testnut.cashu.space** (fake ecash) |

### 6.3 Transaction estimate
| Medium | Count |
|---|---|
| testnet4 | institution 2 (commit + reveal) + 6 templates × 2 = 14 inscription txs (fewer if the stack planner batches children), plus treasury fund and spend (2) and reserve fund and spend (2) = **about 18**. Fees are a few thousand sats at 1–2 sat/vB. |
| Citrea testnet | 7 `createInstance` + 20 step executions + 2 on the rejected instance (its proposal, then the rejected vote) = **29 txs** (about 190k gas each with R7). Exact list: `examples/example-institution/citrea-calls.json`. |
| Nostr | setup 11 (binding, 3 role definitions, 5 role awards, the treasurer's kind 10019, the revocation list) + step events 13 (zap request and receipt, 2 labels, badge award ×2, nutzap, proposal, deliverable, 2 × 2 approvals) = **24 events**. Drafts: `examples/example-institution/nostr-events.json`. |
| Off-chain test rails | Lightning on Mutinynet about 3 payments, Cashu about 4 mint/swap operations |

### 6.4 Explorable without a wallet
- binst-next gets a second featured ID, `EXAMPLE_ID`, and a bundled `assets/example.json` snapshot (the same mechanism as `featured.rs`). The home page and `#/institutions` list it next to the current featured institution.
- Each executed step shows an **Evidence** panel. The browser re-runs the check with no wallet:
  - SHA-256 preimages;
  - BOLT11 signature recovery;
  - Nostr ids and signatures;
  - BIP-322 (the existing `bip322.rs`);
  - DLEQ;
  - Merkle inclusion through mempool.space testnet4.
- The panel shows a badge for the level (**C**, **A** or **X**) and for the trust model, such as "custodial mint" or "relay-dependent".
- `#/lab/steps` renders the catalog itself.

## 7. Build plan (after approval)
| Phase | Content | Where |
|---|---|---|
| S0 ✅ 2026-11-16 | `assets/steps-catalog.v1.json` (36 types) and `src/steps.rs` (catalog, ID format, params check, v1 step reader, `binst_ref`). `src/evidence.rs`: preimage, BOLT11 decode and payee recovery, Nostr event, k-of-n and zap checks, Cashu `hash_to_curve` and DLEQ, Merkle inclusion, `btc.pay` output check. 21 new tests, using the BOLT11 and NUT-00/12 vectors. Not wired into the UI yet. | binst-next worktree |
| S1 ✅ 2026-11-16 | Define form: the step-type picker lists the four plain actions and the catalog by family, with a role and typed params under a catalog step; params are checked before inscribing. A template with any catalog step is inscribed as `v: 1` with `catalog`, `step`, `role` and `params`; the loader reads them back. `createInstance` gets the catalog ID as the step's action type. Execute: a catalog step asks for evidence JSON, runs the browser's checks, and sends `{"t": type, "e": evidence}` as `data` (plain steps still send `""`). The instance panel reads `getStepState` per step and shows each record's verdict. `#/lab/steps` lists the catalog. | binst-next |
| S2 | Upstream `StepDef` v1 and the schema `$defs`, plus the catalog-hash decision. **Blocks M4's template inscriptions (B2–B7).** | binst-protocol (needs Diego's OK) |
| S3 | R8 verifier contract and Hardhat tests, then the protocol review. **Waits until R7 is reviewed and deployed** (Q3); until then **C** means "checked by the browser and explorer" | binst-pilot (new files only) |
| **M4** | **Diego creates `example-institution` and its templates** (about 14 signatures), runs the instances, and approves publishing the Nostr events | Diego |
| S5 | Inscribe the catalog on testnet4 once it stops changing, and let v1 templates cite its inscription ID (Q2) | binst-next, testnet4 (Diego's OK) |
| S4 | Generate the `example.json` snapshot, add the featured entry, and update the book's catalog page | binst-next, book |

## 8. Design decisions (Diego, 2026-11-18)
1. **Template schema:** `v: 1` bump. v0 readers keep `action_type`; S2 adds v1 to binst-protocol.
2. **Catalog:** JSON file in binst-next for now; inscribe it on testnet4 once stable (S5).
3. **R8:** after R7 is reviewed and deployed. Until then **C** is verified by the browser and explorer only.
4. **Board keys:** UniSat, Sparrow and a hardware signer for the 2-of-3.
5. **Lightning network:** Mutinynet. Zaps need an LNURL server with a `nostrPubkey`.
6. **Fedimint:** `example-treasury` is `btc.timelock` alone until the browser SDK settles; the `fedimint.*` types stay in the catalog.
7. **NIP-88:** board votes use `nostr.threshold-sign@1`; `nostr.poll@1` stays in the catalog, marked draft, out of the example.
8. **Display name:** "Example Institution", slug `example-institution` in the `d` tag.

## 9. Notes from S0
- BOLT11: with no `n` field, a high-S signature is accepted and recovers what libsecp256k1 recovers for (r, s, recid) as given. The spec's high-S vector recovers `02d0139c…7803d`, not the low-S vector's node, so the test checks that key. With an `n` field, a high-S signature fails, as BOLT11 requires.
- BOLT11 invoices longer than 1,023 characters are rejected, because that is the bech32 crate's code-length limit. Invoices with long route hints could hit it.
- The `btc.pay` check needs an `OP_RETURN` of exactly `6a 20 <binst_ref>`.
- Mainnet invoices are refused in `check_bolt11_payment`; only the decoder accepts them, for the spec vectors.

## 10. Notes from S1
- Roles are not resolved when checking evidence. A signed event is checked for its signature, kind and `binst` tag, not for whether its author holds the step's role. Resolving roles through the Nostr membership (binst-next P4a) comes next.
- `btc.pay` checked the Merkle branch against a block root given in the evidence. Superseded by §11: that root is no longer trusted.
- The open pilot contract accepts any `data`, so the browser checks before sending, and the instance panel re-checks every record. A record with bad evidence shows as ✗.
- The release wasm grew from 1.68 to 1.82 MB gzip, from the catalog and the verifiers.

## 11. Review fix pass (2026-12-01)
Fixes for the protocol review of 2026-12-01 (findings 1–11):
- `btc.pay`: the root in the evidence is no longer trusted; empty branches and 64-byte transactions are refused; the verdict is Unchecked until the browser fetches the block header (not built yet).
- `btc.bip322-sign`: the message is built from the step (§3.4); the address must be testnet Taproot; Unchecked until roles resolve.
- `nostr.threshold-sign`: the vote kind is pinned (default 7), the `proposal` is required and every vote must point at it with `e`; Unchecked until roles resolve.
- Cashu: evidence carries `Y`, not secrets; the DLEQ is checked against the evidence's keyset key for each proof's amount; NUT-10 secrets are parsed and matched to the lock; HTLC locks need `pubkeys`; nutzap proofs come from the event. The keyset is not yet fetched from the mint, so Cashu stays Unchecked.
- Zaps: amount ≥ `amount_msat`, `p` = `recipient_pubkey` on request and receipt, and the embedded request is re-verified.
- Unbound payments (`ln.lnurl-pay`, `cashu.mint`, `cashu.melt`, `fedimint.ln-pay`): "payment proven, link to step not proven".
- `ln.lnurl-auth` without `linking_key`, every role-bound Nostr type and `ln.hold-invoice` (payee pinned, mainnet refused) are Unchecked; **C** types without a browser check say so.
- Still open: resolving roles (Nostr membership), fetching testnet4 block headers, fetching mint keysets, and S2 (binst-protocol, needs Diego's OK).
