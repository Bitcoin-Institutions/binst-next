# Example Institution: dry-run plan (M4)

Drafts for the sample institution in STEPS-CATALOG.md §6, built from the decisions in §8. **Testnet only.
Nothing here has been signed, broadcast or published.** Diego signs every transaction and approves every
publication, one phase at a time.

| File | What it is |
|---|---|
| `example.json` | Source of truth: institution, roles, the six processes, their steps and params |
| `institution.json` | The institution inscription body, exact bytes apart from placeholders |
| `templates/NN-*.json` | The six v1 process-template inscription bodies, exact bytes apart from placeholders |
| `citrea-calls.json` | 29 Citrea calls in order: 7 `createInstance`, 20 `executeStep`, 2 on the rejected instance |
| `nostr-events.json` | 24 unsigned Nostr events: 11 setup events, 13 step events |

`src/example.rs` checks every step against the catalog, builds the bodies with the same code as the define
form, loads each template back, and fails if these files drift from `example.json`. After editing it, run
`BLESS=1 cargo test --lib example`.

`{{name}}` marks a value that exists only once an earlier step has run: a key, a hash, an inscription ID or an
instance address. They are listed under each phase.

## Phase A: keys and rails (no broadcast)
1. Holder wallet on testnet4 (UniSat) with about 20k sats. Its x-only key → `{{admin_xonly_pubkey}}`; the app
   derives `{{admin_vault_address}}` from it.
2. Board keys for the 2-of-3: UniSat, Sparrow, hardware signer. Their keys build `{{board_descriptor}}`
   (`tr(<NUMS>,multi_a(2,K1,K2,K3))`).
3. One Nostr key per role holder: treasurer, three board members, one member. The institution's issuer key is
   bound by the holder in phase C.
4. Mutinynet Lightning: one node with hold-invoice support, plus an LNURL-pay server with a `nostrPubkey`
   (`{{lnurl_address}}`, `{{lnurl_nostr_pubkey}}`).
5. Cashu: testnut.cashu.space (fake ecash). The treasurer's P2PK key → `{{treasurer_p2pk_pubkey}}`.
6. Grant hash: for this test run the preimage was generated on Diego's laptop by `tools/phase_a_keys.py` and
   sits in the git-ignored `.secrets/phase-a.json`; only `{{grant_hash}}` = sha256(preimage) is public. The
   releasing board member publishes it at the release step. Trust: whoever holds that file can release the grant
   early. In a real institution the releasing board member generates the preimage on their own device.
7. Keys that appear only with their wallets: the treasurer's Lightning node id (`{{treasurer_node_id}}`, which
   pins the hold invoice's payee), the member's LNURL-auth linking key for the app's domain
   (`{{member_linking_key}}`), and the grantee's Cashu P2PK key (`{{grantee_p2pk_pubkey}}`, which locks the
   grant's ecash HTLC so the public preimage alone cannot redeem it).

## Phase B: testnet4 inscriptions (Diego signs, about 14 tx)
| # | What | Signs | Tx |
|---|---|---|---|
| B1 | `institution.json` through the Create page | holder | commit + reveal |
| B2–B7 | each `templates/*.json` through Define a process, with `{{institution_id}}` = B1's ID. **Blocked until S2 lands** the v1 schema `$defs` in binst-protocol: the published schema only accepts `v: 0`, and an inscription cannot be changed afterwards | holder | 2 each |

Fill-ins before B4–B6: `{{grant_hash}}`, `{{grant_locktime}}`, `{{treasurer_refund_pubkey}}`, `{{treasurer_node_id}}`,
`{{grantee_p2pk_pubkey}}`, `{{member_linking_key}}`,
`{{reserve_height}}`, `{{reserve_script_pubkey}}`, `{{board_descriptor}}`. These are inscribed for good, so they
must be final. Fee rate 1–2 sat/vB: a few thousand sats in total.

## Phase C: Nostr setup (Diego approves publishing, 11 events)
Binding announcement (the holder signs the BIP-322 binding in the Members page), 3 role definitions, 5 role
awards, the treasurer's NIP-61 info (kind 10019), and an empty revocation list. All go through the Members page
except kind 10019, which a Cashu wallet publishes.

## Phase D: Citrea instances (Diego signs, 7 tx)
One `createInstance` per template, plus a second `example-board-approval` instance. The receipts give the
`{{instance:…}}` addresses. Factory: the open pilot factory in `storage.rs`; R8 waits for the R7 review (Q3).

## Phase E: steps (Diego signs, 22 Citrea tx, 13 Nostr events, 4 testnet4 tx)
Each step's off-chain action runs first, then `executeStep` records its evidence. The app checks the evidence in
the browser before sending it.
- **Dues (Lightning):** member zaps through the LNURL server → treasurer labels `dues-paid` → badge award.
- **Dues (ecash):** nutzap 21 sat → treasurer redeems (`cashu.receive`) → label.
- **Board approval:** chair's proposal note → two board approvals (kind 7) → chair's BIP-322 sign-off → fund the
  2-of-3 output and spend it with `binst_ref` in `OP_RETURN` (2 testnet4 tx).
- **Onboarding:** LNURL-auth on the step's `k1` → NIP-05 check → BIP-322 address proof → member badge.
- **Grant escrow:** hold invoice (final CLTV 2,000 blocks, about 17 hours on Mutinynet, so it outlasts the
  escrow) and Cashu HTLC under H, locked to the grantee's key → deliverable note → two board approvals → reveal the
  preimage, which settles both locks.
- **Treasury:** fund the CLTV reserve and spend it after `{{reserve_height}}` (2 testnet4 tx, the spend waits
  for the height).
- **Rejected instance:** proposal recorded, then `executeStep(2, …)` on the vote. The app only sends status 1,
  so this call goes out by hand.

## Phase F: snapshot (S4)
Generate `assets/example.json` from the live data, add the featured entry, and check every Evidence panel
in the browser.

## Totals
| Medium | Count |
|---|---|
| testnet4 | 14 inscription tx + 2 board + 2 reserve = **18** |
| Citrea testnet | 7 + 20 + 2 = **29** |
| Nostr | 11 setup + 13 step = **24** |
| Off-chain rails | Mutinynet: about 3 Lightning payments; testnut: about 4 mint/swap operations |

## Open points
1. **Rejection:** the app has no way to reject a step. Send `executeStep(2, …)` by hand, or add a Reject button
   first.
2. **Q8 slug:** the app's announcement uses `d = binst:<inscription id>`, so `example-institution` appears in
   the role, process and step names, not in that `d` tag.
3. **Roles aren't resolved yet:** the Evidence panel checks signatures, but not that a signer holds the step's
   role, so every role-bound step (labels, badges, votes, BIP-322 sign-offs) shows *Unchecked*, not ✓.
4. **`btc.pay` and `btc.timelock` evidence:** the browser doesn't fetch testnet4 block headers yet, so these
   steps show *Unchecked*. A root given in the evidence is not trusted.
5. **Approvals are kind 7 reactions** with an `e` tag on the step the template names as `proposal_step`; the
   template pins both.
6. **Ecash evidence:** the drafts publish each proof's `Y` and DLEQ, never its secret next to `C` (that would be
   spendable). The HTLC's secret is recorded only after the grantee redeems it. The mint keyset comes with the
   evidence and isn't fetched from testnut yet, so Cashu steps show *Unchecked*.
