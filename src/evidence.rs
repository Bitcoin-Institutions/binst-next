//! Client-side checks of step evidence (STEPS-CATALOG §3). Every check here
//! runs in the browser with no wallet, so a visitor can re-verify an executed
//! step. The contract-side (R8) versions follow the same rules.
//!
//! What each check proves, and what it does not, is stated on the function.

use crate::nostr::Event;
use bitcoin::bech32::{primitives::decode::CheckedHrpstring, Bech32, Fe32};
use k256::ecdsa::{RecoveryId, Signature, VerifyingKey};
use k256::elliptic_curve::sec1::ToEncodedPoint;
use k256::elliptic_curve::PrimeField;
use k256::{ProjectivePoint, PublicKey, Scalar};
use sha2::{Digest, Sha256};

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(s: &str) -> Result<Vec<u8>, String> {
    if s.len() % 2 != 0 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("not hex".to_string());
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|e| e.to_string())).collect()
}

fn unhex32(s: &str) -> Result<[u8; 32], String> {
    unhex(s)?.try_into().map_err(|_| "expected 32 bytes".to_string())
}

fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

// ── Preimage ─────────────────────────────────────────────────────

/// `sha256(preimage) == hash`. Proves someone knows the preimage; for a
/// Lightning payment every hop learns it on settlement, so on its own it does
/// not say who paid.
pub fn check_preimage(preimage_hex: &str, hash_hex: &str) -> Result<(), String> {
    let preimage = unhex(preimage_hex)?;
    if preimage.len() != 32 {
        return Err("a preimage is 32 bytes".to_string());
    }
    if hex(&sha256(&preimage)) != hash_hex.to_ascii_lowercase() {
        return Err("the preimage does not hash to the payment hash".to_string());
    }
    Ok(())
}

// ── BOLT11 ───────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LnNetwork {
    Mainnet,
    Testnet,
    Signet,
    Regtest,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bolt11 {
    pub network: LnNetwork,
    pub amount_msat: Option<u64>,
    pub timestamp: u64,
    pub payment_hash: [u8; 32],
    pub payment_secret: Option<[u8; 32]>,
    pub description: Option<String>,
    pub description_hash: Option<[u8; 32]>,
    pub expiry: u64,
    /// The node that signed the invoice, recovered from the signature (and
    /// equal to the `n` field when there is one).
    pub payee: [u8; 33],
}

fn fe_to_bytes(fes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(fes.len() * 5 / 8 + 1);
    let (mut acc, mut bits) = (0u32, 0u32);
    for &fe in fes {
        acc = (acc << 5) | fe as u32;
        bits += 5;
        while bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    if bits > 0 {
        out.push((acc << (8 - bits)) as u8); // zero padding, as BOLT11 signs it
    }
    out
}

fn fe_to_u64(fes: &[u8]) -> u64 {
    fes.iter().fold(0u64, |acc, &fe| (acc << 5) | fe as u64)
}

fn parse_amount(s: &str) -> Result<Option<u64>, String> {
    if s.is_empty() {
        return Ok(None);
    }
    let (digits, mult) = match s.as_bytes()[s.len() - 1] {
        b'm' | b'u' | b'n' | b'p' => (&s[..s.len() - 1], Some(s.as_bytes()[s.len() - 1])),
        _ => (s, None),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) || digits.starts_with('0') {
        return Err("bad amount".to_string());
    }
    let n: u64 = digits.parse().map_err(|_| "bad amount")?;
    let msat = match mult {
        None => n.checked_mul(100_000_000_000),
        Some(b'm') => n.checked_mul(100_000_000),
        Some(b'u') => n.checked_mul(100_000),
        Some(b'n') => n.checked_mul(100),
        _ => {
            if n % 10 != 0 {
                return Err("pico amount must be a whole millisatoshi".to_string());
            }
            Some(n / 10)
        }
    };
    msat.map(Some).ok_or_else(|| "amount overflows".to_string())
}

/// Decode a BOLT11 invoice and recover the payee from its signature.
pub fn decode_bolt11(invoice: &str) -> Result<Bolt11, String> {
    let lower = invoice.trim().to_ascii_lowercase();
    let checked = CheckedHrpstring::new::<Bech32>(&lower).map_err(|e| format!("not a bech32 invoice: {e}"))?;
    let hrp = checked.hrp().to_lowercase();
    let rest = hrp.strip_prefix("ln").ok_or("not a Lightning invoice")?;
    let (network, amount) = [("bcrt", LnNetwork::Regtest), ("tbs", LnNetwork::Signet), ("tb", LnNetwork::Testnet), ("bc", LnNetwork::Mainnet)]
        .into_iter()
        .find_map(|(p, n)| rest.strip_prefix(p).map(|a| (n, a)))
        .ok_or("unknown invoice network")?;
    let amount_msat = parse_amount(amount)?;

    let data: Vec<u8> = checked
        .data_part_ascii_no_checksum()
        .iter()
        .map(|&c| Fe32::from_char(c as char).map(|f| f.to_u8()).map_err(|_| "bad character".to_string()))
        .collect::<Result<_, _>>()?;
    if data.len() < 7 + 104 {
        return Err("invoice too short".to_string());
    }
    let (body, sig_fes) = data.split_at(data.len() - 104);

    // Signed message: hrp bytes ‖ data part (before the signature) as bytes.
    let mut signed = hrp.as_bytes().to_vec();
    signed.extend(fe_to_bytes(body));
    let digest = sha256(&signed);
    let sig_bytes = fe_to_bytes(sig_fes);
    let (rs, recid) = (&sig_bytes[..64], sig_bytes[64]);
    let mut sig = Signature::from_slice(rs).map_err(|_| "bad signature")?;
    let mut recid = RecoveryId::from_byte(recid).ok_or("bad recovery id")?;
    // Without an `n` field, BOLT11 readers must accept high-S signatures.
    // (r, n−s) with the flipped parity recovers what libsecp256k1 recovers
    // from (r, s) as given.
    let high_s = match sig.normalize_s() {
        Some(low) => {
            sig = low;
            recid = RecoveryId::new(!recid.is_y_odd(), recid.is_x_reduced());
            true
        }
        None => false,
    };
    let key = VerifyingKey::recover_from_prehash(&digest, &sig, recid).map_err(|_| "the signature recovers no key")?;
    let payee: [u8; 33] = key.to_encoded_point(true).as_bytes().try_into().map_err(|_| "bad key")?;

    let mut out = Bolt11 {
        network,
        amount_msat,
        timestamp: fe_to_u64(&body[..7]),
        payment_hash: [0; 32],
        payment_secret: None,
        description: None,
        description_hash: None,
        expiry: 3600,
        payee,
    };
    let mut have_hash = false;
    let mut i = 7;
    while i + 3 <= body.len() {
        let (tag, len) = (body[i], (body[i + 1] as usize) * 32 + body[i + 2] as usize);
        let field = body.get(i + 3..i + 3 + len).ok_or("field runs past the end")?;
        i += 3 + len;
        match tag {
            1 if len == 52 && !have_hash => {
                out.payment_hash.copy_from_slice(&fe_to_bytes(field)[..32]);
                have_hash = true;
            }
            16 if len == 52 => out.payment_secret = Some(fe_to_bytes(field)[..32].try_into().unwrap()),
            13 => {
                let mut bytes = fe_to_bytes(field);
                bytes.truncate(len * 5 / 8);
                out.description = Some(String::from_utf8(bytes).map_err(|_| "description is not UTF-8")?);
            }
            23 if len == 52 => out.description_hash = Some(fe_to_bytes(field)[..32].try_into().unwrap()),
            6 => out.expiry = fe_to_u64(field),
            19 if len == 53 => {
                // With `n`, a high-S signature must fail (BOLT11 reader rules).
                if high_s {
                    return Err("high-S signature with an n field".to_string());
                }
                if fe_to_bytes(field)[..33] != out.payee {
                    return Err("the signature is not from the node named in the invoice".to_string());
                }
            }
            _ => {} // unknown or malformed fields are skipped, as BOLT11 says
        }
    }
    if !have_hash {
        return Err("no payment hash".to_string());
    }
    Ok(out)
}

/// What a payment step expects of its invoice.
#[derive(Clone, Debug, Default)]
pub struct InvoiceExpect {
    pub payee: Option<[u8; 33]>,
    pub min_amount_msat: Option<u64>,
    pub description_hash: Option<[u8; 32]>,
}

/// A paid BOLT11 invoice: the payee signed it, it commits to this step, and
/// the preimage matches. Proves the invoice was paid; who paid comes from the
/// commitment in `h`, which the payee issued for this payer and step.
pub fn check_bolt11_payment(invoice: &str, preimage_hex: &str, expect: &InvoiceExpect) -> Result<Bolt11, String> {
    let inv = decode_bolt11(invoice)?;
    if inv.network == LnNetwork::Mainnet {
        return Err("mainnet invoices are not accepted: BINST runs on test networks".to_string());
    }
    if let Some(payee) = expect.payee {
        if inv.payee != payee {
            return Err("the invoice is not from the expected payee".to_string());
        }
    }
    if let Some(min) = expect.min_amount_msat {
        if inv.amount_msat.is_none_or(|a| a < min) {
            return Err("the invoice amount is below what the step requires".to_string());
        }
    }
    if let Some(h) = expect.description_hash {
        if inv.description_hash != Some(h) {
            return Err("the invoice does not commit to this step".to_string());
        }
    }
    check_preimage(preimage_hex, &hex(&inv.payment_hash))?;
    Ok(inv)
}

// ── Nostr ────────────────────────────────────────────────────────

/// A signed event that satisfies a step: valid id and signature, the right
/// kind, an allowed signer and the `binst` tag naming this instance and step.
/// Relays only matter for finding the event, not for this check.
pub fn check_event_step(event: &Event, kind: u32, signers: &[String], instance: &str, step: u32) -> Result<(), String> {
    event.verify()?;
    if event.kind != kind {
        return Err(format!("expected kind {kind}, got {}", event.kind));
    }
    if !signers.iter().any(|s| s == &event.pubkey) {
        return Err("the event is not signed by an allowed key".to_string());
    }
    let wanted = ["binst".to_string(), instance.to_ascii_lowercase(), step.to_string()];
    if !event.tags.iter().any(|t| t.len() >= 3 && t[..3] == wanted) {
        return Err("the event does not name this instance and step".to_string());
    }
    Ok(())
}

/// k of n: at least `k` distinct allowed signers each published a valid event
/// for this step. Returns the signers that counted.
pub fn check_threshold(events: &[Event], k: usize, kind: u32, signers: &[String], instance: &str, step: u32) -> Result<Vec<String>, String> {
    let mut counted: Vec<String> = Vec::new();
    for e in events {
        if check_event_step(e, kind, signers, instance, step).is_ok() && !counted.contains(&e.pubkey) {
            counted.push(e.pubkey.clone());
        }
    }
    if counted.len() < k {
        return Err(format!("{} of {k} required signatures", counted.len()));
    }
    Ok(counted)
}

/// What a zap step expects: the recipient's zapper, the recipient, the least
/// amount and this step's `binst_ref`.
pub struct ZapExpect<'a> {
    pub zapper: &'a str,
    pub recipient: &'a str,
    pub min_amount_msat: Option<u64>,
    pub binst_ref: &'a [u8; 32],
}

fn has_tag(event: &Event, name: &str, value: &str) -> bool {
    event.tags.iter().any(|t| t.len() >= 2 && t[0] == name && t[1] == value)
}

/// A NIP-57 zap that is also a proof of payment: the payer's request (9734)
/// and the zapper's receipt (9735) are both valid, the receipt embeds that
/// request (re-verified, not matched by id alone), both name the recipient in
/// `p`, the invoice commits to the request and pays at least the step's
/// amount, the request carries this step's `binst_ref`, and the preimage
/// matches. NIP-57 alone is not a proof of payment; the preimage is what makes
/// it one.
pub fn check_zap(request: &Event, receipt: &Event, expect: &ZapExpect, preimage_hex: &str) -> Result<Bolt11, String> {
    request.verify()?;
    receipt.verify()?;
    if request.kind != 9734 || receipt.kind != 9735 {
        return Err("not a zap request and receipt".to_string());
    }
    if receipt.pubkey != expect.zapper {
        return Err("the receipt is not from the recipient's zapper".to_string());
    }
    let description = receipt.tag("description").ok_or("the receipt has no description")?;
    let embedded: Event = serde_json::from_str(description).map_err(|_| "the receipt's description is not an event")?;
    embedded.verify().map_err(|e| format!("the receipt's embedded request: {e}"))?;
    if embedded.id != request.id {
        return Err("the receipt is for another zap request".to_string());
    }
    if !has_tag(request, "p", expect.recipient) || !has_tag(receipt, "p", expect.recipient) {
        return Err("the zap is not to the step's recipient".to_string());
    }
    if request.tag("binst-ref") != Some(hex(expect.binst_ref).as_str()) {
        return Err("the zap request does not commit to this step".to_string());
    }
    let bolt11 = receipt.tag("bolt11").ok_or("the receipt has no invoice")?;
    let invoice_expect = InvoiceExpect {
        description_hash: Some(sha256(description.as_bytes())),
        min_amount_msat: expect.min_amount_msat,
        ..Default::default()
    };
    let inv = check_bolt11_payment(bolt11, preimage_hex, &invoice_expect)?;
    if let Some(amount) = request.tag("amount") {
        if amount.parse::<u64>().ok() != inv.amount_msat {
            return Err("the invoice amount differs from the zap request".to_string());
        }
    }
    Ok(inv)
}

// ── Cashu DLEQ (NUT-12) ──────────────────────────────────────────

const CASHU_DOMAIN: &[u8] = b"Secp256k1_HashToCurve_Cashu_";

fn point(hex_str: &str) -> Result<ProjectivePoint, String> {
    PublicKey::from_sec1_bytes(&unhex(hex_str)?).map(|p| p.to_projective()).map_err(|_| "not a curve point".to_string())
}

fn scalar(hex_str: &str) -> Result<Scalar, String> {
    let bytes = unhex32(hex_str)?;
    Option::from(Scalar::from_repr(bytes.into())).ok_or_else(|| "scalar out of range".to_string())
}

fn uncompressed_hex(p: &ProjectivePoint) -> String {
    hex(p.to_affine().to_encoded_point(false).as_bytes())
}

/// NUT-00 `hash_to_curve`.
pub fn hash_to_curve(message: &[u8]) -> Result<ProjectivePoint, String> {
    let msg_hash = sha256(&[CASHU_DOMAIN, message].concat());
    for counter in 0u32..65_536 {
        let h = sha256(&[&msg_hash[..], &counter.to_le_bytes()].concat());
        if let Ok(p) = PublicKey::from_sec1_bytes(&[&[0x02][..], &h].concat()) {
            return Ok(p.to_projective());
        }
    }
    Err("no curve point found".to_string())
}

/// NUT-12 `hash_e`: SHA-256 of the concatenated uncompressed hex encodings.
pub fn hash_e(points: &[ProjectivePoint]) -> [u8; 32] {
    let joined: String = points.iter().map(uncompressed_hex).collect();
    sha256(joined.as_bytes())
}

fn dleq_holds(a: &ProjectivePoint, b_: &ProjectivePoint, c_: &ProjectivePoint, e: &Scalar, s: &Scalar) -> bool {
    let r1 = ProjectivePoint::GENERATOR * s - *a * e;
    let r2 = *b_ * s - *c_ * e;
    Option::<Scalar>::from(Scalar::from_repr(hash_e(&[r1, r2, *a, *c_]).into())) == Some(*e)
}

/// DLEQ on a mint's blind signature (`B_`, `C_`).
#[cfg_attr(not(test), allow(dead_code))]
pub fn check_dleq_blind(mint_key: &str, b_: &str, c_: &str, e: &str, s: &str) -> Result<(), String> {
    if dleq_holds(&point(mint_key)?, &point(b_)?, &point(c_)?, &scalar(e)?, &scalar(s)?) {
        Ok(())
    } else {
        Err("the DLEQ proof does not hold".to_string())
    }
}

/// DLEQ on a token proof passed between users (secret `x`, signature `C`,
/// blinding factor `r`). Proves the mint signed this proof with key `A`;
/// it does **not** prove the proof is unspent (that needs the mint, NUT-07).
#[cfg_attr(not(test), allow(dead_code))]
pub fn check_dleq_proof(mint_key: &str, secret: &str, c: &str, e: &str, s: &str, r: &str) -> Result<(), String> {
    check_dleq_y(mint_key, &hash_to_curve(secret.as_bytes())?, c, e, s, r)
}

/// The same check from `Y = hash_to_curve(secret)` instead of the secret, so
/// evidence can show a proof without making it spendable: spending needs the
/// secret, which `Y` does not reveal.
pub fn check_dleq_y(mint_key: &str, y: &ProjectivePoint, c: &str, e: &str, s: &str, r: &str) -> Result<(), String> {
    let a = point(mint_key)?;
    let r = scalar(r)?;
    let c_ = point(c)? + a * r;
    let b_ = *y + ProjectivePoint::GENERATOR * r;
    if dleq_holds(&a, &b_, &c_, &scalar(e)?, &scalar(s)?) {
        Ok(())
    } else {
        Err("the DLEQ proof does not hold".to_string())
    }
}

/// A NUT-10 well-known secret: `[kind, {nonce, data, tags}]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Nut10 {
    pub kind: String,
    pub data: String,
    pub tags: Vec<Vec<String>>,
}

impl Nut10 {
    /// The values of the first tag called `name`.
    pub fn tag(&self, name: &str) -> Option<&[String]> {
        self.tags.iter().find(|t| t.first().map(String::as_str) == Some(name)).map(|t| &t[1..])
    }
}

pub fn parse_nut10(secret: &str) -> Result<Nut10, String> {
    let bad = || "not a NUT-10 secret".to_string();
    let v: serde_json::Value = serde_json::from_str(secret).map_err(|_| bad())?;
    let [kind, body] = v.as_array().map(Vec::as_slice).ok_or_else(bad)? else { return Err(bad()) };
    let tags = match body.get("tags") {
        None => Vec::new(),
        Some(t) => serde_json::from_value(t.clone()).map_err(|_| "NUT-10 tags must be lists of strings".to_string())?,
    };
    Ok(Nut10 {
        kind: kind.as_str().ok_or_else(bad)?.to_string(),
        data: body.get("data").and_then(|d| d.as_str()).ok_or_else(bad)?.to_string(),
        tags,
    })
}

// ── On-chain inclusion ───────────────────────────────────────────

fn sha256d(data: &[u8]) -> [u8; 32] {
    sha256(&sha256(data))
}

fn reversed(mut b: [u8; 32]) -> [u8; 32] {
    b.reverse();
    b
}

/// Fold a Merkle branch (as mempool.space's `/tx/:txid/merkle-proof` gives
/// it: display-order hex, position of the tx in the block) into a root, in
/// display order. Compare it with the block header's `merkle_root`.
pub fn merkle_root_from_branch(txid: &str, branch: &[String], pos: u64) -> Result<String, String> {
    let mut cur = reversed(unhex32(txid)?);
    let mut pos = pos;
    for sibling in branch {
        let sib = reversed(unhex32(sibling)?);
        cur = if pos & 1 == 1 { sha256d(&[sib, cur].concat()) } else { sha256d(&[cur, sib].concat()) };
        pos >>= 1;
    }
    if pos != 0 {
        return Err("position is past the end of the branch".to_string());
    }
    Ok(hex(&reversed(cur)))
}

/// Inclusion of `txid` in a block whose header has `merkle_root`. Proves the
/// transaction confirmed, not that its outputs are unspent. Used once the
/// browser fetches the root from a testnet4 header itself.
#[cfg_attr(not(test), allow(dead_code))]
pub fn check_inclusion(txid: &str, branch: &[String], pos: u64, merkle_root: &str) -> Result<(), String> {
    if merkle_root_from_branch(txid, branch, pos)? != merkle_root.to_ascii_lowercase() {
        return Err("the transaction is not in that block".to_string());
    }
    Ok(())
}

/// A `btc.pay@1` transaction: one output pays at least `amount_sat` to
/// `script_pubkey`, and an `OP_RETURN` output carries this step's `binst_ref`.
/// Returns the txid and the paying output's index.
pub fn check_payment_tx(raw_tx: &str, script_pubkey: &str, amount_sat: u64, binst_ref: &[u8; 32]) -> Result<(String, u32), String> {
    use bitcoin::consensus::deserialize;
    let tx: bitcoin::Transaction = deserialize(&unhex(raw_tx)?).map_err(|e| format!("not a transaction: {e}"))?;
    // A 64-byte transaction (without witness) can pass as an inner Merkle
    // node (CVE-2017-12842), so a branch could "prove" one that never existed.
    if tx.base_size() == 64 {
        return Err("64-byte transactions are refused".to_string());
    }
    let want = unhex(script_pubkey)?;
    let vout = tx
        .output
        .iter()
        .position(|o| o.script_pubkey.as_bytes() == want.as_slice() && o.value.to_sat() >= amount_sat)
        .ok_or("no output pays the step's script and amount")?;
    let commitment = [&[0x6a, 0x20][..], binst_ref].concat();
    if !tx.output.iter().any(|o| o.script_pubkey.as_bytes() == commitment.as_slice()) {
        return Err("no OP_RETURN commits to this step".to_string());
    }
    Ok((tx.compute_txid().to_string(), vout as u32))
}


// ── One step's evidence ──────────────────────────────────────────

/// The outcome of checking a step's evidence in the browser.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// The checks this browser can run passed, and they bind the evidence to
    /// this step and its counterparty; the text says what they prove.
    Verified(String),
    /// The evidence is well formed and what can be checked passed, but
    /// something the step depends on is not checked here (a role, a block
    /// root, a mint keyset, a third party). The text says what is missing.
    /// Never shown as ✓.
    Unchecked(String),
}

/// The `data` string a catalog step sends to Citrea: `{"t": type, "e": evidence}`.
pub fn step_data(kind: &str, evidence: &serde_json::Value) -> String {
    serde_json::json!({ "t": kind, "e": evidence }).to_string()
}

/// Split a recorded `data` string back into `(type, evidence)`.
pub fn parse_step_data(data: &str) -> Option<(String, serde_json::Value)> {
    let v: serde_json::Value = serde_json::from_str(data).ok()?;
    Some((v.get("t")?.as_str()?.to_string(), v.get("e")?.clone()))
}

fn field<'a>(e: &'a serde_json::Value, name: &str) -> Result<&'a str, String> {
    e.get(name).and_then(|v| v.as_str()).ok_or_else(|| format!("evidence needs \"{name}\""))
}

fn param_str<'a>(step: &'a crate::model::Step, name: &str) -> Option<&'a str> {
    step.params.get(name).and_then(|v| v.as_str())
}

fn param_u64(step: &crate::model::Step, name: &str) -> Option<u64> {
    step.params.get(name).and_then(|v| v.as_u64())
}

fn param_list<'a>(step: &'a crate::model::Step, name: &str) -> Vec<&'a str> {
    step.params.get(name).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|v| v.as_str()).collect()).unwrap_or_default()
}

fn event_of(v: &serde_json::Value) -> Result<Event, String> {
    serde_json::from_value(v.clone()).map_err(|_| "not a Nostr event".to_string())
}

fn names_step(event: &Event, instance: &str, step: u64) -> bool {
    let wanted = ["binst".to_string(), instance.to_ascii_lowercase(), step.to_string()];
    event.tags.iter().any(|t| t.len() >= 3 && t[..3] == wanted)
}

/// Why a role-bound check stops at Unchecked: roles are not resolved yet.
fn role_note(step: &crate::model::Step, who: &str) -> String {
    let role = ["signer_role", "voter_role", "recipient_role", "role"]
        .iter()
        .find_map(|r| param_str(step, r))
        .or((!step.role.is_empty()).then_some(step.role.as_str()));
    match role {
        Some(role) => format!("Whether {who} holds the role {role} is not checked here yet, so any key would pass."),
        None => format!("The step names no role, so {who} could be any key."),
    }
}

/// The NUT-10 secret of a locked proof matches the step's lock.
fn check_lock_secret(step: &crate::model::Step, secret: &str) -> Result<(), String> {
    let s = parse_nut10(secret)?;
    let contains_all = |tag: &str, want: &[&str], also: Option<&str>| {
        let have: Vec<&str> = s.tag(tag).unwrap_or_default().iter().map(String::as_str).chain(also).collect();
        want.iter().all(|w| have.contains(w))
    };
    match step.kind.as_str() {
        "cashu.p2pk-lock@1" => {
            if s.kind != "P2PK" {
                return Err("the proof is not P2PK-locked".to_string());
            }
            if !contains_all("pubkeys", &param_list(step, "pubkeys"), Some(&s.data)) {
                return Err("the proof is not locked to the step's pubkeys".to_string());
            }
            let n_sigs = s.tag("n_sigs").and_then(|v| v.first()).map_or(Ok(1), |n| n.parse::<u64>()).map_err(|_| "bad n_sigs")?;
            if n_sigs != param_u64(step, "n_sigs").unwrap_or(1) {
                return Err("the proof's n_sigs differs from the step".to_string());
            }
        }
        "cashu.htlc-lock@1" => {
            if s.kind != "HTLC" {
                return Err("the proof is not HTLC-locked".to_string());
            }
            if Some(s.data.as_str()) != param_str(step, "hashlock") {
                return Err("the proof is not locked to the step's hashlock".to_string());
            }
            // Without a pubkeys lock, anyone who sees the preimage can redeem.
            let want = param_list(step, "pubkeys");
            if want.is_empty() || !contains_all("pubkeys", &want, None) {
                return Err("the HTLC is not locked to the step's pubkeys, so the preimage alone would redeem it".to_string());
            }
        }
        _ => return Err("this step's proofs carry no lock".to_string()),
    }
    if let Some(lt) = param_u64(step, "locktime") {
        if s.tag("locktime").and_then(|v| v.first()) != Some(&lt.to_string()) {
            return Err("the proof's locktime differs from the step".to_string());
        }
    }
    if !contains_all("refund", &param_list(step, "refund"), None) {
        return Err("the proof's refund keys differ from the step".to_string());
    }
    Ok(())
}

/// Check Cashu proofs: each has a DLEQ against the key the evidence's keyset
/// gives for its amount. Proofs come as `{amount, Y, C, dleq: {e, s, r}}`, or
/// with `secret` instead of `Y` for locked proofs (whose secret is not
/// spendable alone). Returns the total amount and whether every lock was seen.
fn check_cashu_proofs(step: &crate::model::Step, proofs: &[serde_json::Value], keyset: &serde_json::Value, locked: bool) -> Result<(u64, bool), String> {
    if proofs.is_empty() {
        return Err("no proofs".to_string());
    }
    let (mut total, mut all_locks_seen) = (0u64, true);
    for p in proofs {
        let amount = p.get("amount").and_then(|v| v.as_u64()).ok_or("each proof needs \"amount\"")?;
        let key = keyset.get(amount.to_string()).and_then(|v| v.as_str()).ok_or_else(|| format!("the keyset has no key for amount {amount}"))?;
        let y = match p.get("secret").and_then(|v| v.as_str()) {
            Some(secret) if locked => {
                check_lock_secret(step, secret)?;
                hash_to_curve(secret.as_bytes())?
            }
            Some(_) => {
                return Err("evidence must not carry an unlocked proof's secret: with C it is spendable ecash. Publish Y = hash_to_curve(secret)".to_string())
            }
            None => {
                all_locks_seen = false;
                point(field(p, "Y")?)?
            }
        };
        let dleq = p.get("dleq").ok_or("each proof needs \"dleq\"")?;
        check_dleq_y(key, &y, field(p, "C")?, field(dleq, "e")?, field(dleq, "s")?, field(dleq, "r")?)?;
        total = total.checked_add(amount).ok_or("amounts overflow")?;
    }
    Ok((total, all_locks_seen))
}

/// Check the evidence of one catalog step for `instance` at `index`. An
/// `Err` means the evidence is wrong. `Verified` is returned only when the
/// evidence is bound to this step and to the counterparty the step pins;
/// anything that depends on a role, a block root, a mint keyset or a third
/// party comes back `Unchecked`, with what is missing.
pub fn verify_step(step: &crate::model::Step, e: &serde_json::Value, instance: &str, index: u32) -> Result<Verdict, String> {
    use crate::steps::{binst_ref, CITREA_TESTNET};
    let payer = e.get("payer").and_then(|v| v.as_str());
    let reference = binst_ref(CITREA_TESTNET, instance, index, payer);
    let payee = || -> Result<Option<[u8; 33]>, String> {
        match param_str(step, "payee_node_id") {
            Some(k) => Ok(Some(unhex(k)?.try_into().map_err(|_| "payee_node_id is not 33 bytes")?)),
            None => Ok(None),
        }
    };
    let payer_note = match payer {
        Some(p) => format!(" The payer named in the commitment ({p}) is the payee's word, not checked against a role."),
        None => String::new(),
    };
    let ok = |s: String| Ok(Verdict::Verified(s));
    let unchecked = |s: String| Ok(Verdict::Unchecked(s));
    match step.kind.as_str() {
        "ln.bolt11-pay@1" | "nostr.nwc-pay@1" => {
            let payee = payee()?.ok_or("the step has no payee_node_id")?;
            let expect = InvoiceExpect { payee: Some(payee), min_amount_msat: param_u64(step, "amount_msat"), description_hash: Some(reference) };
            check_bolt11_payment(field(e, "bolt11")?, field(e, "preimage")?, &expect)?;
            ok(format!("The step's payee signed an invoice that commits to this step, and the preimage proves it was paid.{payer_note}"))
        }
        "ln.lnurl-pay@1" | "cashu.melt@1" | "fedimint.ln-pay@1" | "cashu.mint@1" => {
            let expect = InvoiceExpect { min_amount_msat: param_u64(step, "amount_msat"), ..Default::default() };
            check_bolt11_payment(field(e, "bolt11")?, field(e, "preimage")?, &expect)?;
            unchecked("Payment proven, link to step not proven: an invoice was paid (payee signature and preimage), but nothing in it commits to this step or payee, so any paid invoice would pass.".to_string())
        }
        "ln.preimage-reveal@1" => {
            check_preimage(field(e, "preimage")?, param_str(step, "payment_hash").ok_or("the step has no payment_hash")?)?;
            ok("The preimage hashes to the step's payment hash.".to_string())
        }
        "ln.hold-invoice@1" => {
            let inv = decode_bolt11(field(e, "bolt11")?)?;
            if inv.network == LnNetwork::Mainnet {
                return Err("mainnet invoices are not accepted: BINST runs on test networks".to_string());
            }
            if Some(hex(&inv.payment_hash).as_str()) != param_str(step, "payment_hash") {
                return Err("the hold invoice is not for the step's payment hash".to_string());
            }
            if inv.payee != payee()?.ok_or("the step has no payee_node_id")? {
                return Err("the hold invoice is not from the step's payee".to_string());
            }
            if let Some(min) = param_u64(step, "amount_msat") {
                if inv.amount_msat.is_none_or(|a| a < min) {
                    return Err("the invoice amount is below what the step requires".to_string());
                }
            }
            unchecked("The step's payee issued an invoice locked to the step's hash. That the payment is held is the payee's attestation, not checked here.".to_string())
        }
        "ln.lnurl-auth@1" => {
            use k256::ecdsa::signature::hazmat::PrehashVerifier;
            let k1 = field(e, "k1")?;
            if k1 != hex(&reference) {
                return Err("k1 is not this step's challenge".to_string());
            }
            let key_hex = field(e, "key")?;
            let key = VerifyingKey::from_sec1_bytes(&unhex(key_hex)?).map_err(|_| "bad linking key")?;
            let sig = Signature::from_der(&unhex(field(e, "sig")?)?).map_err(|_| "bad DER signature")?;
            key.verify_prehash(&unhex32(k1)?, &sig).map_err(|_| "the signature does not verify")?;
            match param_str(step, "linking_key") {
                Some(want) if want == key_hex => ok("The step's linking key signed this step's challenge.".to_string()),
                Some(_) => Err("not the step's linking key".to_string()),
                None => unchecked("A key signed this step's challenge, but the step names no linking key, so any key would pass.".to_string()),
            }
        }
        "nostr.event-sign@1" | "nostr.label@1" | "nostr.badge-award@1" | "nostr.poll@1" | "nostr.member-list@1" => {
            let ev = event_of(e.get("event").ok_or("evidence needs \"event\"")?)?;
            let kind = match step.kind.as_str() {
                "nostr.label@1" => 1985,
                "nostr.badge-award@1" => 8,
                "nostr.poll@1" => 1068,
                "nostr.member-list@1" if param_str(step, "list") == Some("nip29") => 39002,
                "nostr.member-list@1" => 30000,
                _ => param_u64(step, "kind").ok_or("the step has no kind")? as u32,
            };
            check_event_step(&ev, kind, std::slice::from_ref(&ev.pubkey), instance, index)?;
            if step.kind == "nostr.label@1" {
                let label = param_str(step, "label").unwrap_or_default();
                if ev.tag("L") != Some("binst") || ev.tag("l") != Some(label) {
                    return Err(format!("the label is not binst/{label}"));
                }
            }
            unchecked(format!("The event is signed by {} and names this step. {}", short(&ev.pubkey), role_note(step, "its author")))
        }
        "nostr.threshold-sign@1" => {
            let k = param_u64(step, "k").ok_or("the step has no k")? as usize;
            let kind = param_u64(step, "kind").unwrap_or(7) as u32;
            let proposal = event_of(e.get("proposal").ok_or("evidence needs the \"proposal\" event")?)?;
            proposal.verify().map_err(|err| format!("the proposal: {err}"))?;
            if let Some(ps) = param_u64(step, "proposal_step") {
                if !names_step(&proposal, instance, ps) {
                    return Err(format!("the proposal does not name step {ps} of this instance"));
                }
            }
            let votes: Vec<Event> =
                e.get("events").and_then(|v| v.as_array()).ok_or("evidence needs \"events\"")?.iter().map(event_of).collect::<Result<_, _>>()?;
            if let Some(v) = votes.iter().find(|v| !has_tag(v, "e", &proposal.id)) {
                return Err(format!("vote {} is not on the proposal", short(&v.id)));
            }
            // Roles are not resolved, so the allowed signers are the voters
            // themselves: the count is of distinct keys, not of board members.
            let voters: Vec<String> = votes.iter().map(|v| v.pubkey.clone()).collect();
            let counted = check_threshold(&votes, k, kind, &voters, instance, index)?;
            unchecked(format!(
                "{} distinct keys signed kind-{kind} votes on proposal {} for this step. {}",
                counted.len(),
                short(&proposal.id),
                role_note(step, "they")
            ))
        }
        "nostr.zap@1" => {
            let expect = ZapExpect {
                zapper: param_str(step, "zapper_pubkey").ok_or("the step has no zapper_pubkey")?,
                recipient: param_str(step, "recipient_pubkey").ok_or("the step has no recipient_pubkey")?,
                min_amount_msat: Some(param_u64(step, "amount_msat").ok_or("the step has no amount_msat")?),
                binst_ref: &reference,
            };
            check_zap(
                &event_of(e.get("zap_request").ok_or("evidence needs \"zap_request\"")?)?,
                &event_of(e.get("zap_receipt").ok_or("evidence needs \"zap_receipt\"")?)?,
                &expect,
                field(e, "preimage")?,
            )?;
            ok(format!(
                "The recipient's zapper receipted a zap to the step's recipient for at least the step's amount; the request commits to this step and the preimage proves payment.{payer_note}"
            ))
        }
        "cashu.send@1" | "cashu.p2pk-lock@1" | "cashu.htlc-lock@1" => {
            let locked = step.kind != "cashu.send@1";
            let proofs = e.get("proofs").and_then(|v| v.as_array()).ok_or("evidence needs \"proofs\"")?;
            let keyset = e.get("keyset").ok_or("evidence needs the mint's \"keyset\" (amount → key)")?;
            let (total, locks_seen) = check_cashu_proofs(step, proofs, keyset, locked)?;
            if let Some(want) = param_u64(step, "amount") {
                if total < want {
                    return Err(format!("the proofs add up to {total}, less than the step's {want}"));
                }
            }
            let lock = match (locked, locks_seen) {
                (false, _) => "",
                (true, true) => " Each proof's NUT-10 secret matches the step's lock.",
                (true, false) => " The lock is not checked: the secrets are not disclosed yet (disclose them only after redemption).",
            };
            unchecked(format!(
                "{} proof(s) worth {total} carry a valid DLEQ against the keyset the evidence gives.{lock} That keyset is not yet checked against the mint at {}, and only the mint can say whether the proofs are spent.",
                proofs.len(),
                param_str(step, "mint_url").unwrap_or("the step's mint")
            ))
        }
        "nostr.nutzap@1" => {
            let ev = event_of(e.get("event").ok_or("evidence needs \"event\"")?)?;
            ev.verify()?;
            if ev.kind != 9321 {
                return Err("not a nutzap (kind 9321)".to_string());
            }
            if !names_step(&ev, instance, index as u64) {
                return Err("the nutzap does not name this instance and step".to_string());
            }
            // NIP-61: the proofs are the event's own `proof` tags, P2PK-locked
            // to the recipient, so publishing them is safe.
            let proofs: Vec<serde_json::Value> = ev
                .tags
                .iter()
                .filter(|t| t.first().map(String::as_str) == Some("proof"))
                .map(|t| t.get(1).and_then(|j| serde_json::from_str(j).ok()).ok_or("a proof tag is not JSON"))
                .collect::<Result<_, _>>()?;
            let keyset = e.get("keyset").ok_or("evidence needs the mint's \"keyset\" (amount → key)")?;
            let mut total = 0u64;
            for p in &proofs {
                let secret = field(p, "secret")?;
                if parse_nut10(secret)?.kind != "P2PK" {
                    return Err("a nutzap proof is not P2PK-locked".to_string());
                }
                let amount = p.get("amount").and_then(|v| v.as_u64()).ok_or("each proof needs \"amount\"")?;
                let key = keyset.get(amount.to_string()).and_then(|v| v.as_str()).ok_or_else(|| format!("the keyset has no key for amount {amount}"))?;
                let dleq = p.get("dleq").ok_or("NIP-61 requires a DLEQ on each proof")?;
                check_dleq_y(key, &hash_to_curve(secret.as_bytes())?, field(p, "C")?, field(dleq, "e")?, field(dleq, "s")?, field(dleq, "r")?)?;
                total = total.checked_add(amount).ok_or("amounts overflow")?;
            }
            if proofs.is_empty() {
                return Err("the nutzap carries no proofs".to_string());
            }
            if total < param_u64(step, "amount").unwrap_or(0) {
                return Err(format!("the nutzap is worth {total}, less than the step's amount"));
            }
            unchecked(format!(
                "A signed nutzap for this step carries {} P2PK-locked proof(s) worth {total} with valid DLEQs against the keyset the evidence gives. The keyset is not checked against the mint, the lock key is not checked against the recipient's kind 10019, and {}",
                proofs.len(),
                role_note(step, "the recipient").to_lowercase()
            ))
        }
        "btc.pay@1" => {
            let spk = param_str(step, "script_pubkey").ok_or("the step has no script_pubkey")?;
            let amount = param_u64(step, "amount_sat").ok_or("the step has no amount_sat")?;
            let (txid, _) = check_payment_tx(field(e, "raw_tx")?, spk, amount, &reference)?;
            let branch: Vec<String> = e
                .get("merkle")
                .and_then(|v| v.as_array())
                .ok_or("evidence needs \"merkle\"")?
                .iter()
                .map(|h| h.as_str().map(str::to_string).ok_or("Merkle hashes are hex strings"))
                .collect::<Result<_, _>>()?;
            // An empty branch makes the txid its own root: only a block with
            // the coinbase alone looks like that, and a payment is not a coinbase.
            if branch.is_empty() {
                return Err("an empty Merkle branch cannot prove a payment".to_string());
            }
            let pos = e.get("pos").and_then(|v| v.as_u64()).ok_or("evidence needs \"pos\"")?;
            let root = merkle_root_from_branch(&txid, &branch, pos)?;
            if let Some(given) = e.get("merkle_root").and_then(|v| v.as_str()) {
                if given.to_ascii_lowercase() != root {
                    return Err("the Merkle branch does not reach the given root".to_string());
                }
            }
            unchecked(format!(
                "The transaction pays the step and commits to it, and its Merkle branch folds to root {}. That root is not yet checked against a testnet4 block header, so inclusion is not proven.",
                short(&root)
            ))
        }
        "btc.bip322-sign@1" => {
            let message = crate::steps::bip322_step_message(CITREA_TESTNET, instance, index, param_str(step, "message"));
            if e.get("message").and_then(|v| v.as_str()).is_some_and(|m| m != message) {
                return Err("the signed message is not this step's message".to_string());
            }
            let address = field(e, "address")?;
            if !address.to_ascii_lowercase().starts_with("tb1p") {
                return Err("the address must be a testnet Taproot address (tb1p…)".to_string());
            }
            crate::bip322::verify(address, &message, field(e, "signature")?)?;
            unchecked(format!("{} signed this step's message (BIP-322). {}", short(address), role_note(step, "that address")))
        }
        kind => {
            let level = crate::steps::catalog().get(kind).map(|t| (t.verify, t.trust.clone()));
            Ok(Verdict::Unchecked(match level {
                Some((crate::steps::Verify::C, trust)) => {
                    format!("Contract-verifiable once the R8 verifier exists; this browser does not check it yet. It rests on: {trust}.")
                }
                Some((v, trust)) => format!("{}. It rests on: {trust}.", v.label()),
                None => "Not a catalog step type this app knows.".to_string(),
            }))
        }
    }
}

fn short(s: &str) -> String {
    if s.len() > 16 { format!("{}…{}", &s[..8], &s[s.len() - 6..]) } else { s.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    // BOLT11 test vectors: https://github.com/lightning/bolts/blob/master/11-payment-encoding.md
    const NODE: &str = "03e7156ae33b0a208d0744199163177e909e80176e55d97a2f221ede0f934dd9ad";
    const HASH: &str = "0001020304050607080900010203040506070809000102030405060708090102";
    const DONATION: &str = "lnbc1pvjluezsp5zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zygspp5qqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqypqdpl2pkx2ctnv5sxxmmwwd5kgetjypeh2ursdae8g6twvus8g6rfwvs8qun0dfjkxaq9qrsgq357wnc5r2ueh7ck6q93dj32dlqnls087fxdwk8qakdyafkq3yap9us6v52vjjsrvywa6rt52cm9r9zqt8r2t7mlcwspyetp5h2tztugp9lfyql";
    const DONATION_HIGH_S: &str = "lnbc1pvjluezsp5zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zygspp5qqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqypqdpl2pkx2ctnv5sxxmmwwd5kgetjypeh2ursdae8g6twvus8g6rfwvs8qun0dfjkxaq9qrsgq357wnc5r2ueh7ck6q93dj32dlqnls087fxdwk8qakdyafkq3yap2r09nt4ndd0unm3z9u5t48y6ucv4r5sg7lk98c77ctvjczkspk5qprc90gx";
    const TESTNET_HASHED: &str = "lntb20m1pvjluezsp5zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zygshp58yjmdan79s6qqdhdzgynm4zwqd5d7xmw5fk98klysy043l2ahrqspp5qqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqypqfpp3x9et2e20v6pu37c5d9vax37wxq72un989qrsgqdj545axuxtnfemtpwkc45hx9d2ft7x04mt8q7y6t0k2dge9e7h8kpy9p34ytyslj3yu569aalz2xdk8xkd7ltxqld94u8h2esmsmacgpghe9k8";
    const COFFEE: &str = "lnbc2500u1pvjluezsp5zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zygspp5qqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqypqdq5xysxxatsyp3k7enxv4jsxqzpu9qrsgquk0rl77nj30yxdy8j9vdx85fkpmdla2087ne0xh8nhedh8w27kyke0lp53ut353s06fv3qfegext0eh0ymjpf39tuven09sam30g4vgpfna3rh";

    #[test]
    fn bolt11_spec_vectors_decode_and_recover_the_payee() {
        let inv = decode_bolt11(DONATION).unwrap();
        assert_eq!(inv.network, LnNetwork::Mainnet);
        assert_eq!(hex(&inv.payee), NODE);
        assert_eq!(hex(&inv.payment_hash), HASH);
        assert_eq!(inv.timestamp, 1496314658);
        assert_eq!(inv.amount_msat, None);
        assert_eq!(inv.description.as_deref(), Some("Please consider supporting this project"));
        assert_eq!(inv.payment_secret, Some([0x11; 32]));

        let coffee = decode_bolt11(COFFEE).unwrap();
        assert_eq!(coffee.amount_msat, Some(250_000_000));
        assert_eq!(coffee.expiry, 60);
        assert_eq!(coffee.description.as_deref(), Some("1 cup coffee"));
        assert_eq!(hex(&coffee.payee), NODE);

        let t = decode_bolt11(TESTNET_HASHED).unwrap();
        assert_eq!(t.network, LnNetwork::Testnet);
        assert_eq!(t.amount_msat, Some(2_000_000_000));
        assert_eq!(hex(&t.payee), NODE);
        assert_eq!(
            hex(&t.description_hash.unwrap()),
            "3925b6f67e2c340036ed12093dd44e0368df1b6ea26c53dbe4811f58fd5db8c1"
        );
    }

    #[test]
    fn bolt11_high_s_is_accepted_without_n_and_refused_with_n() {
        // The spec only requires that recovery accepts high-S. The key that
        // comes back is libsecp256k1's answer for (r, s, recid) as given,
        // which is not the low-S vector's node (same r, negated s).
        let inv = decode_bolt11(DONATION_HIGH_S).unwrap();
        assert_eq!(hex(&inv.payee), "02d0139ce7427d6dfffd26a326c18be754ef1e64672b42694ba5b23ef6e6e7803d");
        assert_ne!(hex(&inv.payee), NODE);
        let with_n = "lnbc25m1p70xwfzpp5qqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqypqdpl2pkx2ctnv5sxxmmwwd5kgetjypeh2ursdae8g6twvus8g6rfwvs8qun0dfjkxaqnp4q0n326hr8v9zprg8gsvezcch06gfaqqhde2aj730yg0durunfhv66sp5zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zygs9qrsgqsp5zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zygsp5cfzp9ugllvk03rltd6hvndxj26ux6gcxc5azyxk060rj9tzghct5zvjlps76gx8wpq5yuu79688k8gnm2c0al6v608s96l0xzrrlqqwnzxmu";
        assert_eq!(decode_bolt11(with_n).unwrap_err(), "high-S signature with an n field");
    }

    #[test]
    fn bolt11_tampering_changes_the_payee() {
        // Swap one character of the description: the checksum fails.
        let tampered = DONATION.replacen("2pkx2", "2pkx3", 1);
        assert!(decode_bolt11(&tampered).is_err());
    }

    #[test]
    fn bolt11_payment_check() {
        let payee: [u8; 33] = unhex(NODE).unwrap().try_into().unwrap();
        let expect = InvoiceExpect { payee: Some(payee), min_amount_msat: Some(1_000), ..Default::default() };
        // The spec vectors use a made-up payment hash with no known preimage,
        // so the check stops at the preimage.
        let err = check_bolt11_payment(TESTNET_HASHED, &"00".repeat(32), &expect).unwrap_err();
        assert!(err.contains("preimage"), "{err}");
        // Mainnet is refused before anything else.
        assert!(check_bolt11_payment(COFFEE, &"00".repeat(32), &expect).unwrap_err().contains("mainnet"));
        // A different payee is refused.
        let other = InvoiceExpect { payee: Some([2; 33]), ..Default::default() };
        assert!(check_bolt11_payment(TESTNET_HASHED, &"00".repeat(32), &other).unwrap_err().contains("payee"));
        // A description hash for another step is refused.
        let step = InvoiceExpect { description_hash: Some([7; 32]), ..Default::default() };
        assert!(check_bolt11_payment(TESTNET_HASHED, &"00".repeat(32), &step).unwrap_err().contains("commit"));
    }

    #[test]
    fn amounts() {
        assert_eq!(parse_amount("").unwrap(), None);
        assert_eq!(parse_amount("1").unwrap(), Some(100_000_000_000));
        assert_eq!(parse_amount("2500u").unwrap(), Some(250_000_000));
        assert_eq!(parse_amount("9678785340p").unwrap(), Some(967_878_534));
        assert!(parse_amount("1p").is_err());
        assert!(parse_amount("01m").is_err());
    }

    #[test]
    fn preimage() {
        let pre = "00".repeat(32);
        let hash = "66687aadf862bd776c8fc18b8e9f8e20089714856ee233b3902a591d0d5f2925";
        assert_eq!(check_preimage(&pre, hash), Ok(()));
        assert!(check_preimage(&pre, &"00".repeat(32)).is_err());
        assert!(check_preimage("00", hash).is_err());
    }

    // NUT-00 / NUT-12 test vectors: https://github.com/cashubtc/nuts/tree/main/tests
    #[test]
    fn cashu_hash_to_curve_vectors() {
        let cases = [
            ("0000000000000000000000000000000000000000000000000000000000000000", "024cce997d3b518f739663b757deaec95bcd9473c30a14ac2fd04023a739d1a725"),
            ("0000000000000000000000000000000000000000000000000000000000000001", "022e7158e11c9506f1aa4248bf531298daa7febd6194f003edcd9b93ade6253acf"),
            ("0000000000000000000000000000000000000000000000000000000000000002", "026cdbe15362df59cd1dd3c9c11de8aedac2106eca69236ecd9fbe117af897be4f"),
        ];
        for (msg, want) in cases {
            let p = hash_to_curve(&unhex(msg).unwrap()).unwrap();
            assert_eq!(hex(p.to_affine().to_encoded_point(true).as_bytes()), want);
        }
    }

    #[test]
    fn cashu_hash_e_vector() {
        let one = "020000000000000000000000000000000000000000000000000000000000000001";
        let c_ = "02a9acc1e48c25eeeb9289b5031cc57da9fe72f3fe2861d264bdc074209b107ba2";
        let pts = [point(one).unwrap(), point(one).unwrap(), point(one).unwrap(), point(c_).unwrap()];
        assert_eq!(hex(&hash_e(&pts)), "a4dc034b74338c28c6bc3ea49731f2a24440fc7c4affc08b31a93fc9fbe6401e");
    }

    #[test]
    fn cashu_dleq_vectors() {
        let a = "0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";
        let b_ = "02a9acc1e48c25eeeb9289b5031cc57da9fe72f3fe2861d264bdc074209b107ba2";
        let e = "9818e061ee51d5c8edc3342369a554998ff7b4381c8652d724cdf46429be73d9";
        let s = "9818e061ee51d5c8edc3342369a554998ff7b4381c8652d724cdf46429be73da";
        assert_eq!(check_dleq_blind(a, b_, b_, e, s), Ok(()));
        assert!(check_dleq_blind(a, b_, b_, s, e).is_err());

        let secret = "daf4dd00a2b68a0858a80450f52c8a7d2ccf87d375e43e216e0c571f089f63e9"; // pragma: allowlist secret
        let c = "024369d2d22a80ecf78f3937da9d5f30c1b9f74f0c32684d583cca0fa6a61cdcfc";
        let e = "b31e58ac6527f34975ffab13e70a48b6d2b0d35abc4b03f0151f09ee1a9763d4";
        let s = "8fbae004c59e754d71df67e392b6ae4e29293113ddc2ec86592a0431d16306d8";
        let r = "a6d13fcd7a18442e6076f5e1e7c887ad5de40a019824bdfa9fe740d302e8d861";
        assert_eq!(check_dleq_proof(a, secret, c, e, s, r), Ok(()));
        // A different secret (another token) fails.
        assert!(check_dleq_proof(a, "x", c, e, s, r).is_err());
    }

    // Block 100000: four transactions and their Merkle root, a well-known
    // worked example (constants only; nothing is fetched).
    const B100K_ROOT: &str = "f3e94742aca4b5ef85488dc37c06c3282295ffec960994b2c0d5ac2a25a95766";
    const B100K_TXIDS: [&str; 4] = [
        "8c14f0db3df150123e6f3dbbf30f8b955a8249b62ac1d1ff16284aefa3d06d87",
        "fff2525b8931402dd09222c50775608f75787bd2b87e56995a7bdd30f79702c4",
        "6359f0868171b1d194cbee1af2f16ea598ae8fad666d9b012c8ed2b79a236ec4",
        "e9a66845e05d5abc0ad04ec80f774a7e585c6e8db975962d069a522137b80c1d",
    ];

    fn pair(a: &str, b: &str) -> String {
        let (a, b) = (reversed(unhex32(a).unwrap()), reversed(unhex32(b).unwrap()));
        hex(&reversed(sha256d(&[a, b].concat())))
    }

    #[test]
    fn merkle_branch_folds_to_the_block_root() {
        let left = pair(B100K_TXIDS[0], B100K_TXIDS[1]);
        let right = pair(B100K_TXIDS[2], B100K_TXIDS[3]);
        assert_eq!(pair(&left, &right), B100K_ROOT);
        // Proof for tx 2: sibling tx 3, then the left subtree.
        let branch = vec![B100K_TXIDS[3].to_string(), left.clone()];
        assert_eq!(check_inclusion(B100K_TXIDS[2], &branch, 2, B100K_ROOT), Ok(()));
        assert!(check_inclusion(B100K_TXIDS[2], &branch, 3, B100K_ROOT).is_err());
        assert!(check_inclusion(B100K_TXIDS[1], &branch, 2, B100K_ROOT).is_err());
        assert!(merkle_root_from_branch(B100K_TXIDS[2], &branch, 4).is_err());
    }

    #[test]
    fn payment_tx_needs_amount_and_commitment() {
        use bitcoin::{absolute::LockTime, transaction::Version, Amount, ScriptBuf, Transaction, TxOut};
        let reference = [9u8; 32];
        let pay = ScriptBuf::from_bytes(unhex("0014751e76e8199196d454941c45d1b3a323f1433bd6").unwrap());
        let commit = ScriptBuf::from_bytes([&[0x6a, 0x20][..], &reference].concat());
        let tx = Transaction {
            version: Version::TWO,
            lock_time: LockTime::ZERO,
            input: vec![],
            output: vec![TxOut { value: Amount::from_sat(5_000), script_pubkey: pay.clone() }, TxOut { value: Amount::ZERO, script_pubkey: commit }],
        };
        let raw = hex(&bitcoin::consensus::serialize(&tx));
        let spk = hex(pay.as_bytes());
        let (txid, vout) = check_payment_tx(&raw, &spk, 5_000, &reference).unwrap();
        assert_eq!((txid, vout), (tx.compute_txid().to_string(), 0));
        assert!(check_payment_tx(&raw, &spk, 5_001, &reference).is_err());
        assert!(check_payment_tx(&raw, &spk, 1, &[8; 32]).is_err());
    }

    // Nostr: events signed here with a throwaway test key.
    fn signed(kind: u32, tags: Vec<Vec<String>>, content: &str, secret: u8) -> Event {
        use bitcoin::secp256k1::{Keypair, Message, Secp256k1};
        let secp = Secp256k1::new();
        let kp = Keypair::from_seckey_slice(&secp, &[secret; 32]).unwrap();
        let pubkey = hex(&kp.x_only_public_key().0.serialize());
        let id = crate::nostr::event_id(&pubkey, 1_700_000_000, kind, &tags, content);
        let sig = secp.sign_schnorr_no_aux_rand(&Message::from_digest(unhex32(&id).unwrap()), &kp);
        Event { id, pubkey, created_at: 1_700_000_000, kind, tags, content: content.into(), sig: hex(sig.as_ref()) }
    }

    fn step_tag(instance: &str, step: u32) -> Vec<String> {
        vec!["binst".into(), instance.into(), step.to_string()]
    }

    #[test]
    fn nostr_event_step() {
        let e = signed(1985, vec![step_tag("0xabc", 1), vec!["L".into(), "binst".into()]], "", 1);
        let signers = vec![e.pubkey.clone()];
        assert_eq!(check_event_step(&e, 1985, &signers, "0xABC", 1), Ok(()));
        assert!(check_event_step(&e, 1985, &signers, "0xabc", 2).is_err());
        assert!(check_event_step(&e, 1, &signers, "0xabc", 1).is_err());
        assert!(check_event_step(&e, 1985, &["00".repeat(32)], "0xabc", 1).is_err());
        let mut forged = e.clone();
        forged.content = "changed".into();
        assert!(check_event_step(&forged, 1985, &signers, "0xabc", 1).is_err());
    }

    #[test]
    fn nostr_threshold() {
        let votes: Vec<Event> = (1..=3).map(|k| signed(1, vec![step_tag("0xabc", 3)], "approve", k)).collect();
        let board: Vec<String> = votes.iter().map(|e| e.pubkey.clone()).collect();
        assert_eq!(check_threshold(&votes[..2], 2, 1, &board, "0xabc", 3).unwrap().len(), 2);
        // The same signer twice counts once.
        let dup = vec![votes[0].clone(), votes[0].clone()];
        assert!(check_threshold(&dup, 2, 1, &board, "0xabc", 3).is_err());
        // An outsider does not count.
        let outsider = signed(1, vec![step_tag("0xabc", 3)], "approve", 9);
        assert!(check_threshold(&[votes[0].clone(), outsider], 2, 1, &board, "0xabc", 3).is_err());
    }

    fn catalog_step(kind: &str, params: serde_json::Value) -> crate::model::Step {
        let mut step = crate::model::Step::plain("example-step", "approval");
        step.kind = kind.into();
        step.params = params.as_object().unwrap().clone();
        step
    }

    #[test]
    fn verify_step_preimage_and_unchecked() {
        let hash = "66687aadf862bd776c8fc18b8e9f8e20089714856ee233b3902a591d0d5f2925";
        let step = catalog_step("ln.preimage-reveal@1", serde_json::json!({ "payment_hash": hash }));
        let good = serde_json::json!({ "preimage": "00".repeat(32) });
        assert!(matches!(verify_step(&step, &good, "0xabc", 4), Ok(Verdict::Verified(_))));
        let bad = serde_json::json!({ "preimage": "01".repeat(32) });
        assert!(verify_step(&step, &bad, "0xabc", 4).is_err());
        assert!(verify_step(&step, &serde_json::json!({}), "0xabc", 4).unwrap_err().contains("preimage"));

        let join = catalog_step("fedimint.join@1", serde_json::json!({ "federation_id": "ab" }));
        assert!(matches!(verify_step(&join, &serde_json::json!({}), "0xabc", 0), Ok(Verdict::Unchecked(_))));
    }

    #[test]
    fn verify_step_label_and_role_bound_events_are_unchecked() {
        let label = catalog_step("nostr.label@1", serde_json::json!({ "signer_role": "example-treasurer", "label": "dues-paid" }));
        let tags = vec![step_tag("0xabc", 1), vec!["L".into(), "binst".into()], vec!["l".into(), "dues-paid".into(), "binst".into()]];
        let ev = signed(1985, tags, "", 4);
        let e = serde_json::json!({ "event": ev });
        // Any key can sign a label, so without role resolution it is not ✓.
        match verify_step(&label, &e, "0xabc", 1) {
            Ok(Verdict::Unchecked(t)) => assert!(t.contains("example-treasurer"), "{t}"),
            other => panic!("{other:?}"),
        }
        assert!(verify_step(&label, &e, "0xabc", 2).is_err());
    }

    fn board_vote(k: u64) -> crate::model::Step {
        catalog_step("nostr.threshold-sign@1", serde_json::json!({ "k": k, "signer_role": "example-board-member", "kind": 7, "proposal_step": 0 }))
    }

    fn proposal() -> Event {
        signed(1, vec![step_tag("0xabc", 0)], "Approve the 2027 budget", 1)
    }

    fn vote(proposal: &Event, secret: u8) -> Event {
        signed(7, vec![step_tag("0xabc", 1), vec!["e".into(), proposal.id.clone()]], "+", secret)
    }

    #[test]
    fn threshold_vote_needs_the_proposal_and_never_shows_verified() {
        let p = proposal();
        let votes = vec![vote(&p, 2), vote(&p, 3)];
        let e = serde_json::json!({ "proposal": p, "events": votes });
        assert!(matches!(verify_step(&board_vote(2), &e, "0xabc", 1), Ok(Verdict::Unchecked(_))));
        // Too few votes.
        let one = serde_json::json!({ "proposal": p, "events": [votes[0]] });
        assert!(verify_step(&board_vote(2), &one, "0xabc", 1).unwrap_err().contains("1 of 2"));
        // A vote that is not on the proposal.
        let stray = signed(7, vec![step_tag("0xabc", 1)], "+", 5);
        let e = serde_json::json!({ "proposal": p, "events": [votes[0], stray] });
        assert!(verify_step(&board_vote(2), &e, "0xabc", 1).unwrap_err().contains("not on the proposal"));
        // The vote kind is pinned: kind-1 votes do not count.
        let kind1: Vec<Event> = (2..=3).map(|k| signed(1, vec![step_tag("0xabc", 1), vec!["e".into(), p.id.clone()]], "+", k)).collect();
        assert!(verify_step(&board_vote(2), &serde_json::json!({ "proposal": p, "events": kind1 }), "0xabc", 1).is_err());
        // A proposal for another step is refused.
        let other = signed(1, vec![step_tag("0xabc", 5)], "x", 1);
        let e = serde_json::json!({ "proposal": other, "events": [vote(&other, 2), vote(&other, 3)] });
        assert!(verify_step(&board_vote(2), &e, "0xabc", 1).unwrap_err().contains("step 0"));
    }

    #[test]
    fn outsider_keys_never_pass_a_board_vote_as_verified() {
        // Two throwaway keys that are not on the board: the signatures are
        // valid, so this is not an error, but it must not show as ✓.
        let p = proposal();
        let e = serde_json::json!({ "proposal": p, "events": [vote(&p, 0x41), vote(&p, 0x42)] });
        match verify_step(&board_vote(2), &e, "0xabc", 1) {
            Ok(Verdict::Unchecked(t)) => assert!(t.contains("not checked"), "{t}"),
            other => panic!("an outsider vote must not verify: {other:?}"),
        }
    }

    // ── Invoices made here, signed with a throwaway node key ──

    fn bytes_to_fes(bytes: &[u8]) -> Vec<u8> {
        let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0u32);
        for &b in bytes {
            acc = (acc << 8) | b as u32;
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                out.push(((acc >> bits) & 31) as u8);
            }
        }
        if bits > 0 {
            out.push(((acc << (5 - bits)) & 31) as u8);
        }
        out
    }

    fn tagged(tag: u8, fes: Vec<u8>) -> Vec<u8> {
        [vec![tag, (fes.len() / 32) as u8, (fes.len() % 32) as u8], fes].concat()
    }

    /// A signed BOLT11 invoice: `hrp` like `lntbs10u`, the payment hash and
    /// an optional description hash, signed by node key `[key; 32]`.
    fn make_invoice(hrp: &str, payment_hash: [u8; 32], description_hash: Option<[u8; 32]>, key: u8) -> (String, [u8; 33]) {
        use bitcoin::bech32::{primitives::iter::Fe32IterExt, Hrp};
        let ts = 1_700_000_000u64;
        let mut body: Vec<u8> = (0..7).rev().map(|i| ((ts >> (5 * i)) & 31) as u8).collect();
        body.extend(tagged(1, bytes_to_fes(&payment_hash)));
        if let Some(h) = description_hash {
            body.extend(tagged(23, bytes_to_fes(&h)));
        }
        let mut signed_bytes = hrp.as_bytes().to_vec();
        signed_bytes.extend(fe_to_bytes(&body));
        let sk = k256::ecdsa::SigningKey::from_slice(&[key; 32]).unwrap();
        let (sig, recid) = sk.sign_prehash_recoverable(&sha256(&signed_bytes)).unwrap();
        let mut sig_bytes = sig.to_bytes().to_vec();
        sig_bytes.push(recid.to_byte());
        body.extend(bytes_to_fes(&sig_bytes));
        let invoice: String = body
            .into_iter()
            .map(|f| Fe32::try_from(f).unwrap())
            .with_checksum::<Bech32>(&Hrp::parse(hrp).unwrap())
            .chars()
            .collect();
        let node: [u8; 33] = sk.verifying_key().to_encoded_point(true).as_bytes().try_into().unwrap();
        (invoice, node)
    }

    const PREIMAGE: [u8; 32] = [7; 32];

    #[test]
    fn made_invoices_decode() {
        let (inv, node) = make_invoice("lntbs10u", sha256(&PREIMAGE), Some([3; 32]), 9);
        let d = decode_bolt11(&inv).unwrap();
        assert_eq!(d.network, LnNetwork::Signet);
        assert_eq!(d.amount_msat, Some(1_000_000));
        assert_eq!(d.payee, node);
        assert_eq!(d.description_hash, Some([3; 32]));
    }

    #[test]
    fn bolt11_pay_verifies_only_when_bound_to_step_and_payee() {
        let reference = crate::steps::binst_ref(crate::steps::CITREA_TESTNET, "0xabc", 2, None);
        let (inv, node) = make_invoice("lntbs10u", sha256(&PREIMAGE), Some(reference), 9);
        let step = catalog_step("ln.bolt11-pay@1", serde_json::json!({ "amount_msat": 1_000_000, "payee_node_id": hex(&node) }));
        let e = serde_json::json!({ "bolt11": inv, "preimage": hex(&PREIMAGE) });
        assert!(matches!(verify_step(&step, &e, "0xabc", 2), Ok(Verdict::Verified(_))));
        // The same payment does not serve another step.
        assert!(verify_step(&step, &e, "0xabc", 3).unwrap_err().contains("commit"));
        // An unbound payment (lnurl-pay) is proven but not linked.
        let lnurl = catalog_step("ln.lnurl-pay@1", serde_json::json!({ "lightning_address": "a@b.c", "amount_msat": 1_000 }));
        match verify_step(&lnurl, &e, "0xabc", 3) {
            Ok(Verdict::Unchecked(t)) => assert!(t.starts_with("Payment proven, link to step not proven"), "{t}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn hold_invoice_pins_payee_and_refuses_mainnet() {
        let hash = sha256(&PREIMAGE);
        let (inv, node) = make_invoice("lntbs10u", hash, None, 9);
        let step = catalog_step("ln.hold-invoice@1", serde_json::json!({ "payee_node_id": hex(&node), "amount_msat": 1_000_000, "payment_hash": hex(&hash) }));
        assert!(matches!(verify_step(&step, &serde_json::json!({ "bolt11": inv }), "0x1", 0), Ok(Verdict::Unchecked(_))));
        let (other, _) = make_invoice("lntbs10u", hash, None, 8);
        assert!(verify_step(&step, &serde_json::json!({ "bolt11": other }), "0x1", 0).unwrap_err().contains("payee"));
        let (main, _) = make_invoice("lnbc10u", hash, None, 9);
        assert!(verify_step(&step, &serde_json::json!({ "bolt11": main }), "0x1", 0).unwrap_err().contains("mainnet"));
    }

    fn xonly(secret: u8) -> String {
        signed(1, vec![], "", secret).pubkey
    }

    /// A zap for one step: request by key 1 to `recipient`, receipt by
    /// zapper key 2, invoice from node key 9.
    fn zap(recipient: &str, msat_hrp: &str, amount_msat: u64, reference: [u8; 32]) -> serde_json::Value {
        let request = signed(
            9734,
            vec![vec!["p".into(), recipient.into()], vec!["binst-ref".into(), hex(&reference)], vec!["amount".into(), amount_msat.to_string()]],
            "",
            1,
        );
        let description = serde_json::to_string(&request).unwrap();
        let (inv, _) = make_invoice(msat_hrp, sha256(&PREIMAGE), Some(sha256(description.as_bytes())), 9);
        let receipt = signed(9735, vec![vec!["p".into(), recipient.into()], vec!["bolt11".into(), inv], vec!["description".into(), description]], "", 2);
        serde_json::json!({ "zap_request": request, "zap_receipt": receipt, "preimage": hex(&PREIMAGE) })
    }

    #[test]
    fn zap_with_real_invoice_and_preimage() {
        let reference = crate::steps::binst_ref(crate::steps::CITREA_TESTNET, "0xabc", 2, None);
        let step = catalog_step(
            "nostr.zap@1",
            serde_json::json!({ "lightning_address": "t@x.ts.net", "zapper_pubkey": xonly(2), "recipient_pubkey": xonly(3), "amount_msat": 1_000_000 }),
        );
        let good = zap(&xonly(3), "lntbs10u", 1_000_000, reference);
        assert!(matches!(verify_step(&step, &good, "0xabc", 2), Ok(Verdict::Verified(_))));
        // A 1-msat zap does not pay a 1,000-sat step.
        let tiny = zap(&xonly(3), "lntbs10p", 1, reference);
        assert!(verify_step(&step, &tiny, "0xabc", 2).unwrap_err().contains("below"));
        // A zap to someone else does not count.
        let elsewhere = zap(&xonly(4), "lntbs10u", 1_000_000, reference);
        assert!(verify_step(&step, &elsewhere, "0xabc", 2).unwrap_err().contains("recipient"));
        // Another step's zap does not count.
        assert!(verify_step(&step, &good, "0xabc", 3).unwrap_err().contains("commit to this step"));
        // Another zapper's receipt does not count.
        let mut wrong_zapper = step.clone();
        wrong_zapper.params.insert("zapper_pubkey".into(), xonly(5).into());
        assert!(verify_step(&wrong_zapper, &good, "0xabc", 2).unwrap_err().contains("zapper"));
    }

    #[test]
    fn btc_pay_never_verifies_without_a_fetched_root_and_refuses_an_empty_branch() {
        use bitcoin::{absolute::LockTime, transaction::Version, Amount, ScriptBuf, Transaction, TxOut};
        let reference = crate::steps::binst_ref(crate::steps::CITREA_TESTNET, "0xabc", 0, None);
        let pay = ScriptBuf::from_bytes(unhex("0014751e76e8199196d454941c45d1b3a323f1433bd6").unwrap());
        let commit = ScriptBuf::from_bytes([&[0x6a, 0x20][..], &reference].concat());
        let tx = Transaction {
            version: Version::TWO,
            lock_time: LockTime::ZERO,
            input: vec![],
            output: vec![TxOut { value: Amount::from_sat(5_000), script_pubkey: pay.clone() }, TxOut { value: Amount::ZERO, script_pubkey: commit }],
        };
        let txid = tx.compute_txid().to_string();
        let step = catalog_step("btc.pay@1", serde_json::json!({ "script_pubkey": hex(pay.as_bytes()), "amount_sat": 5_000 }));
        let raw = hex(&bitcoin::consensus::serialize(&tx));
        // The review's forgery: no branch, position 0, root = txid.
        let forged = serde_json::json!({ "raw_tx": raw, "merkle": [], "pos": 0, "merkle_root": txid });
        assert!(verify_step(&step, &forged, "0xabc", 0).unwrap_err().contains("empty Merkle branch"));
        // A real-looking branch still stops at Unchecked: the root is not fetched.
        let branch = serde_json::json!({ "raw_tx": raw, "merkle": [B100K_TXIDS[0]], "pos": 1 });
        assert!(matches!(verify_step(&step, &branch, "0xabc", 0), Ok(Verdict::Unchecked(_))));
    }

    #[test]
    fn sixty_four_byte_transactions_are_refused() {
        use bitcoin::{absolute::LockTime, transaction::Version, Amount, ScriptBuf, Transaction, TxOut};
        // 4 + 1 + 1 + (8 + 1 + 45) + 4 = 64 bytes without witness.
        let tx = Transaction {
            version: Version::TWO,
            lock_time: LockTime::ZERO,
            input: vec![],
            output: vec![TxOut { value: Amount::from_sat(1), script_pubkey: ScriptBuf::from_bytes(vec![0x51; 45]) }],
        };
        assert_eq!(tx.base_size(), 64);
        let raw = hex(&bitcoin::consensus::serialize(&tx));
        assert!(check_payment_tx(&raw, "51", 1, &[0; 32]).unwrap_err().contains("64-byte"));
    }

    fn bip322_sign(secret: u8, message: &str) -> (String, String) {
        use bitcoin::base64::{engine::general_purpose::STANDARD, Engine};
        use bitcoin::key::TapTweak;
        use bitcoin::secp256k1::{Keypair, Message, Secp256k1};
        let secp = Secp256k1::new();
        let kp = Keypair::from_seckey_slice(&secp, &[secret; 32]).unwrap();
        let address = bitcoin::Address::p2tr(&secp, kp.x_only_public_key().0, None, bitcoin::KnownHrp::Testnets).to_string();
        let output_key = crate::bip322::taproot_output_key(&address).unwrap();
        let digest = crate::bip322::sighash(&output_key, message.as_bytes(), 0);
        let sig = secp.sign_schnorr_no_aux_rand(&Message::from_digest(digest), &kp.tap_tweak(&secp, None).to_keypair());
        (address, STANDARD.encode([&[0x01, 0x40][..], sig.as_ref()].concat()))
    }

    #[test]
    fn bip322_is_bound_to_the_step_message() {
        let step = catalog_step("btc.bip322-sign@1", serde_json::json!({ "signer_role": "example-holder", "message": "I hold the institution" }));
        let message = crate::steps::bip322_step_message(crate::steps::CITREA_TESTNET, "0xabc", 2, Some("I hold the institution"));
        let (address, sig) = bip322_sign(3, &message);
        let good = serde_json::json!({ "address": address, "signature": sig });
        match verify_step(&step, &good, "0xabc", 2) {
            Ok(Verdict::Unchecked(t)) => assert!(t.contains("example-holder"), "{t}"),
            other => panic!("{other:?}"),
        }
        // The same signature does not serve another step.
        assert!(verify_step(&step, &good, "0xabc", 3).is_err());
        // A signature over another message fails, whatever the evidence claims.
        let (address, sig) = bip322_sign(3, "Hello World");
        assert!(verify_step(&step, &serde_json::json!({ "address": address, "signature": sig }), "0xabc", 2).is_err());
        let claimed = serde_json::json!({ "address": address, "message": "Hello World", "signature": sig });
        assert!(verify_step(&step, &claimed, "0xabc", 2).unwrap_err().contains("not this step's message"));
        // The spec vector (mainnet, "Hello World") is refused.
        let vector = serde_json::json!({
            "address": "bc1ppv609nr0vr25u07u95waq5lucwfm6tde4nydujnu8npg4q75mr5sxq8lt3",
            "signature": "AUHd69PrJQEv+oKTfZ8l+WROBHuy9HKrbFCJu7U1iK2iiEy1vMU5EfMtjc+VSHM7aU0SDbak5IUZRVno2P5mjSafAQ=="
        });
        assert!(verify_step(&step, &vector, "0xabc", 2).is_err());
    }

    #[test]
    fn lnurl_auth_verifies_only_with_a_linking_key() {
        use k256::ecdsa::signature::hazmat::PrehashSigner;
        let reference = crate::steps::binst_ref(crate::steps::CITREA_TESTNET, "0xabc", 0, None);
        let sk = k256::ecdsa::SigningKey::from_slice(&[4; 32]).unwrap();
        let sig: Signature = sk.sign_prehash(&reference).unwrap();
        let key = hex(sk.verifying_key().to_encoded_point(true).as_bytes());
        let e = serde_json::json!({ "k1": hex(&reference), "key": key, "sig": hex(sig.to_der().as_bytes()) });
        let open = catalog_step("ln.lnurl-auth@1", serde_json::json!({}));
        assert!(matches!(verify_step(&open, &e, "0xabc", 0), Ok(Verdict::Unchecked(_))));
        let pinned = catalog_step("ln.lnurl-auth@1", serde_json::json!({ "linking_key": key }));
        assert!(matches!(verify_step(&pinned, &e, "0xabc", 0), Ok(Verdict::Verified(_))));
        let other = catalog_step("ln.lnurl-auth@1", serde_json::json!({ "linking_key": format!("02{}", "11".repeat(32)) }));
        assert!(verify_step(&other, &e, "0xabc", 0).is_err());
    }

    // ── Cashu: a mint made here (private key `mint`) ──

    fn compressed(p: &ProjectivePoint) -> String {
        hex(p.to_affine().to_encoded_point(true).as_bytes())
    }

    /// The mint's key and a proof `{amount, C, dleq}` for `y`, signed by mint
    /// key `mint` with blinding `r` and DLEQ nonce `nonce`.
    fn mint_proof(mint: u64, y: ProjectivePoint, amount: u64, r: u64, nonce: u64) -> (String, serde_json::Value) {
        let (a, r, p) = (Scalar::from(mint), Scalar::from(r), Scalar::from(nonce));
        let a_pub = ProjectivePoint::GENERATOR * a;
        let b_ = y + ProjectivePoint::GENERATOR * r;
        let c_ = b_ * a;
        let c = c_ - a_pub * r;
        let e = Option::<Scalar>::from(Scalar::from_repr(hash_e(&[ProjectivePoint::GENERATOR * p, b_ * p, a_pub, c_]).into())).unwrap();
        let s = p + e * a;
        let proof = serde_json::json!({
            "amount": amount,
            "C": compressed(&c),
            "dleq": { "e": hex(&e.to_bytes()), "s": hex(&s.to_bytes()), "r": hex(&r.to_bytes()) }
        });
        (compressed(&a_pub), proof)
    }

    #[test]
    fn cashu_send_publishes_y_only_and_a_fake_mint_fails() {
        let secret = "a fresh random secret"; // pragma: allowlist secret
        let y = hash_to_curve(secret.as_bytes()).unwrap();
        let (key, mut proof) = mint_proof(11, y, 8, 21, 31);
        proof["Y"] = compressed(&y).into();
        let step = catalog_step("cashu.send@1", serde_json::json!({ "mint_url": "https://testnut.cashu.space", "amount": 8, "payee_role": "example-member" }));
        let e = serde_json::json!({ "proofs": [proof], "keyset": { "8": key } });
        assert!(matches!(verify_step(&step, &e, "0x1", 0), Ok(Verdict::Unchecked(_))));
        // A fake mint: the DLEQ was made by another key than the keyset's.
        let fake = serde_json::json!({ "proofs": [proof], "keyset": { "8": compressed(&(ProjectivePoint::GENERATOR * Scalar::from(12u64))) } });
        assert!(verify_step(&step, &fake, "0x1", 0).unwrap_err().contains("DLEQ"));
        // The keyset key for another amount does not serve.
        assert!(verify_step(&step, &serde_json::json!({ "proofs": [proof], "keyset": { "1": key } }), "0x1", 0).is_err());
        // Too little.
        let mut more = step.clone();
        more.params.insert("amount".into(), 9.into());
        assert!(verify_step(&more, &e, "0x1", 0).unwrap_err().contains("less than"));
        // A secret next to C is spendable ecash: refused.
        let mut spendable = proof.clone();
        spendable["secret"] = secret.into();
        let e = serde_json::json!({ "proofs": [spendable], "keyset": { "8": key } });
        assert!(verify_step(&step, &e, "0x1", 0).unwrap_err().contains("spendable"));
    }

    #[test]
    fn cashu_htlc_needs_the_hashlock_and_a_pubkeys_lock() {
        let grantee = format!("02{}", "22".repeat(32));
        let hashlock = hex(&sha256(&PREIMAGE));
        let step = catalog_step(
            "cashu.htlc-lock@1",
            serde_json::json!({ "mint_url": "https://testnut.cashu.space", "hashlock": hashlock, "pubkeys": [grantee] }),
        );
        let secret = |tags: serde_json::Value| serde_json::json!(["HTLC", { "nonce": "00", "data": hashlock, "tags": tags }]).to_string();
        let run = |secret: String| {
            let (key, mut proof) = mint_proof(11, hash_to_curve(secret.as_bytes()).unwrap(), 4, 5, 6);
            proof["secret"] = secret.into();
            verify_step(&step, &serde_json::json!({ "proofs": [proof], "keyset": { "4": key } }), "0x1", 0)
        };
        match run(secret(serde_json::json!([["pubkeys", grantee]]))) {
            Ok(Verdict::Unchecked(t)) => assert!(t.contains("matches the step's lock"), "{t}"),
            other => panic!("{other:?}"),
        }
        // No pubkeys lock: once the preimage is public anyone could redeem.
        assert!(run(secret(serde_json::json!([]))).unwrap_err().contains("pubkeys"));
        // Another hashlock.
        let other = serde_json::json!(["HTLC", { "nonce": "00", "data": "11".repeat(32), "tags": [["pubkeys", grantee]] }]).to_string();
        assert!(run(other).unwrap_err().contains("hashlock"));
        assert_eq!(parse_nut10("not json").unwrap_err(), "not a NUT-10 secret");
    }

    #[test]
    fn nutzap_takes_proofs_from_the_event() {
        let lock = format!("02{}", "33".repeat(32));
        let secret = serde_json::json!(["P2PK", { "nonce": "01", "data": lock }]).to_string();
        let (key, mut proof) = mint_proof(13, hash_to_curve(secret.as_bytes()).unwrap(), 2, 7, 8);
        proof["secret"] = secret.into();
        let ev = signed(9321, vec![step_tag("0xabc", 1), vec!["proof".into(), proof.to_string()]], "", 6);
        let step = catalog_step("nostr.nutzap@1", serde_json::json!({ "recipient_role": "example-treasurer", "amount": 2 }));
        let e = serde_json::json!({ "event": ev, "keyset": { "2": key } });
        assert!(matches!(verify_step(&step, &e, "0xabc", 1), Ok(Verdict::Unchecked(_))));
        assert!(verify_step(&step, &e, "0xabc", 2).is_err());
        let empty = signed(9321, vec![step_tag("0xabc", 1)], "", 6);
        assert!(verify_step(&step, &serde_json::json!({ "event": empty, "keyset": {} }), "0xabc", 1).is_err());
    }

    #[test]
    fn contract_level_types_without_a_browser_check_say_so() {
        let step = catalog_step("btc.timelock@1", serde_json::json!({ "kind": "cltv", "value": 1, "script_pubkey": "51" }));
        match verify_step(&step, &serde_json::json!({}), "0x1", 0) {
            Ok(Verdict::Unchecked(t)) => assert!(t.contains("does not check it yet"), "{t}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn step_data_round_trips() {
        let e = serde_json::json!({ "preimage": "00" });
        let data = step_data("ln.preimage-reveal@1", &e);
        assert_eq!(parse_step_data(&data), Some(("ln.preimage-reveal@1".to_string(), e)));
        assert_eq!(parse_step_data(""), None);
    }

}
