//! Transferable membership tokens on Arkade (signet).
//!
//! NIP-58 role badges (see `nostr.rs`) cannot be passed on. These tokens can:
//! the institution's holder issues one control asset and one asset per role,
//! awards a member by sending 1 unit, and members send it on.
//!
//! Two halves:
//! - **Keys** live in `assets/js/arkade.js` (`window.__arkade`), a lazy module
//!   around the vendored Arkade SDK. Every method returns a JSON string.
//! - **Reads** need no key and no SDK: the operator's indexer answers plain
//!   GETs with open CORS, so holdings of any address and the owner behind an
//!   issuance are read here, in Rust, and checked against fixtures captured
//!   from the live signet operator (`tests/fixtures/arkade`).
//!
//! The spike (see `progress.md`) found that an asset's `controlAsset` is only
//! a label anyone can write. What proves who issued an asset is who owned the
//! input of its issuing transaction, so [`verify`] follows that.

use std::collections::BTreeMap;

use js_sys::{Array, Function, Promise, Reflect};
use serde::{Deserialize, Serialize};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

use crate::model::{Load, UserError};
use crate::state::Msg;
use crate::store::dispatch;

/// The signet operator. The SDK's own default is the mainnet one.
pub const OPERATOR: &str = "https://signet.arkade.sh";
pub const LABEL: &str = "Signet · Arkade (Ark Labs, beta) · keys in this browser";

const REGISTRY_PREFIX: &str = "binst_next:v1:arkade-assets:";
const MAX_UNITS: u64 = 1_000_000_000;

// ── Small helpers ────────────────────────────────────────────────

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()).collect()
}

/// The ticker for a role's token.
pub fn ticker(slug: &str) -> String {
    format!("BINST-{slug}")
}

/// `d` value stored in the control asset's metadata (roles use `nostr::role_d`).
pub fn control_d(inscription: &str) -> String {
    format!("binst:{inscription}:control")
}

/// A whole number of units, at least 1.
pub fn parse_units(input: &str) -> Result<u64, String> {
    let n: u64 = input.trim().parse().map_err(|_| "Enter a whole number of units.".to_string())?;
    match n {
        0 => Err("Enter at least 1 unit.".to_string()),
        n if n > MAX_UNITS => Err(format!("At most {MAX_UNITS} units.")),
        n => Ok(n),
    }
}

/// An asset id is the issuing Ark transaction id plus a two-byte group index.
pub fn is_asset_id(s: &str) -> bool {
    s.len() == 68 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

// ── Addresses ────────────────────────────────────────────────────

/// A signet Arkade address: version byte, the operator's key and the owner's
/// Taproot output key, bech32m with the `tark` prefix. The operator's key is
/// not kept: the SDK refuses addresses that belong to another operator when
/// it sends.
#[derive(Clone, Debug, PartialEq)]
pub struct ArkAddress {
    pub vtxo_key: String,
}

impl ArkAddress {
    /// The output script the indexer files this address's coins under.
    pub fn script_hex(&self) -> String {
        format!("5120{}", self.vtxo_key)
    }
}

pub fn parse_address(input: &str) -> Result<ArkAddress, String> {
    let input = input.trim();
    if input.starts_with("ark1") {
        return Err("That is a mainnet Arkade address. This build works on signet (tark1…).".to_string());
    }
    let (hrp, data) = bitcoin::bech32::decode(input).map_err(|_| "That is not an Arkade address (it starts with tark1).".to_string())?;
    if hrp.as_str() != "tark" {
        return Err("That is not a signet Arkade address (it starts with tark1).".to_string());
    }
    if data.len() != 65 || data[0] != 0 {
        return Err("That Arkade address has an unexpected format.".to_string());
    }
    Ok(ArkAddress { vtxo_key: to_hex(&data[33..65]) })
}

// ── Reading what the operator's indexer says ─────────────────────

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssetAmountJson {
    asset_id: String,
    #[serde(default)]
    amount: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VtxoJson {
    #[serde(default)]
    amount: String,
    #[serde(default)]
    script: String,
    #[serde(default)]
    is_spent: bool,
    #[serde(default)]
    is_swept: bool,
    #[serde(default)]
    is_unrolled: bool,
    #[serde(default)]
    assets: Vec<AssetAmountJson>,
}

#[derive(Deserialize)]
struct VtxosJson {
    #[serde(default)]
    vtxos: Vec<VtxoJson>,
}

/// What an address holds: sats and asset units in coins that are still live.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Holdings {
    pub sats: u64,
    pub assets: Vec<(String, u128)>,
    pub coins: usize,
}

/// Sum the live coins in a `GET /v1/indexer/vtxos?scripts=…` response.
pub fn parse_holdings(json: &str) -> Result<Holdings, String> {
    let parsed: VtxosJson = serde_json::from_str(json).map_err(|e| format!("unreadable indexer answer: {e}"))?;
    let mut holdings = Holdings::default();
    let mut assets: BTreeMap<String, u128> = BTreeMap::new();
    for coin in parsed.vtxos.iter().filter(|c| !c.is_spent && !c.is_swept && !c.is_unrolled) {
        holdings.coins += 1;
        holdings.sats += coin.amount.parse::<u64>().unwrap_or(0);
        for asset in &coin.assets {
            *assets.entry(asset.asset_id.clone()).or_default() += asset.amount.parse::<u128>().unwrap_or(0);
        }
    }
    holdings.assets = assets.into_iter().collect();
    Ok(holdings)
}

/// The script of the first coin in an answer (the owner of an outpoint).
pub fn parse_owner(json: &str) -> Result<Option<String>, String> {
    let parsed: VtxosJson = serde_json::from_str(json).map_err(|e| format!("unreadable indexer answer: {e}"))?;
    Ok(parsed.vtxos.first().map(|c| c.script.clone()).filter(|s| !s.is_empty()))
}

/// What the indexer knows about an asset.
#[derive(Clone, Debug, PartialEq)]
pub struct AssetInfo {
    pub asset_id: String,
    pub supply: String,
    /// What the issuer *declared*. Anyone can name any control asset.
    pub control: Option<String>,
    pub meta: Vec<(String, String)>,
}

impl AssetInfo {
    pub fn meta(&self, key: &str) -> Option<&str> {
        self.meta.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
    pub fn ticker(&self) -> Option<&str> {
        self.meta("ticker")
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssetJson {
    asset_id: String,
    #[serde(default)]
    supply: String,
    #[serde(default)]
    metadata: String,
    #[serde(default)]
    control_asset: String,
}

fn compact_size(bytes: &[u8], at: &mut usize) -> Option<usize> {
    let first = *bytes.get(*at)?;
    *at += 1;
    match first {
        0..=0xfc => Some(first as usize),
        0xfd => {
            let n = u16::from_le_bytes(bytes.get(*at..*at + 2)?.try_into().ok()?);
            *at += 2;
            Some(n as usize)
        }
        _ => None,
    }
}

/// Asset metadata as the indexer stores it: a count, then length-prefixed
/// key and value byte strings.
pub fn decode_metadata(hex: &str) -> Result<Vec<(String, String)>, String> {
    if hex.is_empty() {
        return Ok(Vec::new());
    }
    let bytes = from_hex(hex).ok_or("the asset metadata is not hex")?;
    let mut at = 0;
    let count = compact_size(&bytes, &mut at).ok_or("the asset metadata is cut short")?;
    let mut out = Vec::new();
    for _ in 0..count {
        let mut field = || -> Option<String> {
            let len = compact_size(&bytes, &mut at)?;
            let raw = bytes.get(at..at + len)?;
            at += len;
            Some(String::from_utf8(raw.to_vec()).unwrap_or_else(|_| to_hex(raw)))
        };
        let key = field().ok_or("the asset metadata is cut short")?;
        let value = field().ok_or("the asset metadata is cut short")?;
        out.push((key, value));
    }
    Ok(out)
}

pub fn parse_asset(json: &str) -> Result<AssetInfo, String> {
    let parsed: AssetJson = serde_json::from_str(json).map_err(|e| format!("unreadable indexer answer: {e}"))?;
    Ok(AssetInfo {
        asset_id: parsed.asset_id,
        supply: parsed.supply,
        control: Some(parsed.control_asset).filter(|c| !c.is_empty()),
        meta: decode_metadata(&parsed.metadata)?,
    })
}

// ── Who issued an asset ──────────────────────────────────────────

/// The outpoints an Arkade virtual transaction spends, from a
/// `GET /v1/indexer/virtualTx/<txid>` answer (a list of base64 PSBTs).
pub fn parse_virtual_tx_inputs(json: &str) -> Result<Vec<(String, u32)>, String> {
    #[derive(Deserialize)]
    struct Answer {
        #[serde(default)]
        txs: Vec<String>,
    }
    let answer: Answer = serde_json::from_str(json).map_err(|e| format!("unreadable indexer answer: {e}"))?;
    let psbt = answer.txs.first().ok_or("the indexer has no such transaction")?;
    let psbt: bitcoin::psbt::Psbt = psbt.trim().parse().map_err(|e| format!("could not read the transaction: {e}"))?;
    Ok(psbt.unsigned_tx.input.iter().map(|i| (i.previous_output.txid.to_string(), i.previous_output.vout)).collect())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// Every input of the issuing transaction was the issuer's.
    Issuer,
    /// Someone else paid for the issuance.
    Other(Vec<String>),
    Unknown(String),
}

/// Compare the owners behind an issuance's inputs with the issuer's script.
pub fn judge(owners: &[Option<String>], issuer_script: &str) -> Verdict {
    if owners.is_empty() {
        return Verdict::Unknown("the issuing transaction has no inputs the indexer can trace".to_string());
    }
    let others: Vec<String> = owners.iter().flatten().filter(|s| s.as_str() != issuer_script).cloned().collect();
    if !others.is_empty() {
        return Verdict::Other(others);
    }
    if owners.iter().any(Option::is_none) {
        return Verdict::Unknown("an input of the issuing transaction could not be traced".to_string());
    }
    Verdict::Issuer
}

// ── Local record of what this browser issued ─────────────────────

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Issued {
    pub asset_id: String,
    pub ticker: String,
    pub d: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Award {
    pub slug: String,
    pub address: String,
    pub txid: String,
    pub at: u64,
}

/// The assets this browser's wallet issued and the awards it made. The
/// wallet's own balance is the truth; this only remembers which asset is
/// which role.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Registry {
    #[serde(default)]
    pub control: Option<Issued>,
    #[serde(default)]
    pub roles: BTreeMap<String, Issued>,
    #[serde(default)]
    pub awards: Vec<Award>,
}

pub fn load_registry(institution: &str) -> Registry {
    crate::storage::get_local_storage()
        .and_then(|s| s.get_item(&format!("{REGISTRY_PREFIX}{institution}")).ok().flatten())
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_registry(institution: &str, registry: &Registry) {
    if let (Some(storage), Ok(json)) = (crate::storage::get_local_storage(), serde_json::to_string(registry)) {
        let _ = storage.set_item(&format!("{REGISTRY_PREFIX}{institution}"), &json);
    }
}

// ── The key-holding bridge ───────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sats {
    #[serde(default)]
    pub available: u64,
    #[serde(default)]
    pub settled: u64,
    #[serde(default)]
    pub preconfirmed: u64,
    #[serde(default)]
    pub boarding_confirmed: u64,
    #[serde(default)]
    pub boarding_unconfirmed: u64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Held {
    pub asset_id: String,
    pub amount: String,
}

/// What `window.__arkade.open` returns.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Snapshot {
    pub ark: String,
    pub boarding: String,
    pub sats: Sats,
    #[serde(default)]
    pub assets: Vec<Held>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub asset_id: String,
    pub amount: u128,
    pub info: Option<AssetInfo>,
}

impl Token {
    pub fn name(&self) -> String {
        self.info.as_ref().and_then(|i| i.ticker()).map(str::to_string).unwrap_or_else(|| format!("{}…", &self.asset_id[..8]))
    }
}

/// An opened token wallet.
#[derive(Clone, Debug, PartialEq)]
pub struct Wallet {
    pub snapshot: Snapshot,
    pub tokens: Vec<Token>,
    pub registry: Registry,
}

impl Wallet {
    pub fn units_of(&self, asset_id: &str) -> u128 {
        self.tokens.iter().find(|t| t.asset_id == asset_id).map(|t| t.amount).unwrap_or(0)
    }
}

fn js_text(e: &JsValue) -> String {
    e.as_string()
        .or_else(|| Reflect::get(e, &JsValue::from_str("message")).ok().and_then(|m| m.as_string()))
        .unwrap_or_else(|| "the Arkade bridge returned an error".to_string())
}

/// Call `window.__arkade.<method>(...args)`, loading the module first. The
/// bridge answers with a JSON string; `ok: false` becomes an `Err`.
async fn bridge(method: &str, args: &[&str]) -> Result<serde_json::Value, String> {
    let window = web_sys::window().ok_or("No window")?;
    let loader: Function = Reflect::get(&window, &JsValue::from_str("__arkadeLoad"))
        .ok()
        .and_then(|f| f.dyn_into().ok())
        .ok_or("The token wallet is not part of this build.")?;
    let loaded = loader.call0(&JsValue::NULL).map_err(|e| js_text(&e))?;
    JsFuture::from(loaded.dyn_into::<Promise>().map_err(|_| "The token wallet could not start.".to_string())?)
        .await
        .map_err(|_| "The Arkade SDK could not be loaded. Check your connection and retry.".to_string())?;
    let api = Reflect::get(&window, &JsValue::from_str("__arkade")).map_err(|e| js_text(&e))?;
    let function: Function = Reflect::get(&api, &JsValue::from_str(method))
        .ok()
        .and_then(|f| f.dyn_into().ok())
        .ok_or_else(|| format!("{method} is not available"))?;
    let call_args = Array::new();
    for arg in args {
        call_args.push(&JsValue::from_str(arg));
    }
    let result = function.apply(&api, &call_args).map_err(|e| js_text(&e))?;
    let result = match result.dyn_into::<Promise>() {
        Ok(promise) => JsFuture::from(promise).await.map_err(|e| js_text(&e))?,
        Err(value) => value,
    };
    let text = result.as_string().ok_or("The token wallet returned an unexpected answer.")?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|_| "The token wallet returned an unexpected answer.".to_string())?;
    if value.get("ok").and_then(|v| v.as_bool()) == Some(false) {
        return Err(value.get("error").and_then(|v| v.as_str()).unwrap_or("The token wallet reported an error.").to_string());
    }
    Ok(value)
}

// ── Reads over HTTP ──────────────────────────────────────────────

async fn indexer_text(path: &str) -> Result<String, String> {
    crate::fetch::fetch_text(&format!("{OPERATOR}/v1/indexer/{path}")).await.map_err(|_| "The Arkade signet operator did not answer.".to_string())
}

async fn fetch_asset(asset_id: &str) -> Option<AssetInfo> {
    parse_asset(&indexer_text(&format!("asset/{asset_id}")).await.ok()?).ok().filter(|info| info.asset_id == asset_id)
}

async fn fetch_tokens(holdings: &[(String, u128)]) -> Vec<Token> {
    let mut tokens = Vec::new();
    for (asset_id, amount) in holdings {
        tokens.push(Token { asset_id: asset_id.clone(), amount: *amount, info: fetch_asset(asset_id).await });
    }
    tokens
}

/// Holdings of any address. Needs no key: the indexer answers anyone.
#[derive(Clone, Debug, PartialEq)]
pub struct Lookup {
    pub address: String,
    pub sats: u64,
    pub coins: usize,
    pub tokens: Vec<Token>,
}

async fn lookup(address: &str) -> Result<Lookup, String> {
    let parsed = parse_address(address)?;
    let json = indexer_text(&format!("vtxos?scripts={}&page.size=500", parsed.script_hex())).await?;
    let holdings = parse_holdings(&json)?;
    Ok(Lookup { address: address.trim().to_string(), sats: holdings.sats, coins: holdings.coins, tokens: fetch_tokens(&holdings.assets).await })
}

/// Who paid for an asset's issuance, one script per traced input.
async fn issuance_owners(asset_id: &str) -> Result<Vec<Option<String>>, String> {
    let issuing = parse_virtual_tx_inputs(&indexer_text(&format!("virtualTx/{}", &asset_id[..64])).await?)?;
    let mut owners = Vec::new();
    for (txid, vout) in issuing {
        // An Ark transaction spends checkpoint outputs; the checkpoint spends the owner's coin.
        let direct = parse_owner(&indexer_text(&format!("vtxos?outpoints={txid}:{vout}&page.size=1")).await?)?;
        if direct.is_some() {
            owners.push(direct);
            continue;
        }
        let checkpoint = parse_virtual_tx_inputs(&indexer_text(&format!("virtualTx/{txid}")).await?)?;
        for (txid, vout) in checkpoint {
            owners.push(parse_owner(&indexer_text(&format!("vtxos?outpoints={txid}:{vout}&page.size=1")).await?)?);
        }
    }
    Ok(owners)
}

/// The result of checking one token against an issuer's address.
#[derive(Clone, Debug, PartialEq)]
pub struct Verification {
    pub asset_id: String,
    pub issuer: String,
    pub info: Option<AssetInfo>,
    pub verdict: Verdict,
    /// The declared control asset, checked the same way.
    pub control: Option<(String, Verdict)>,
}

pub async fn verify(asset_id: &str, issuer_address: &str) -> Result<Verification, String> {
    let asset_id = asset_id.trim().to_ascii_lowercase();
    if !is_asset_id(&asset_id) {
        return Err("An asset id is 68 hexadecimal characters.".to_string());
    }
    let issuer = parse_address(issuer_address)?;
    let script = issuer.script_hex();
    let info = fetch_asset(&asset_id).await;
    if info.is_none() {
        return Err("The operator does not know that asset.".to_string());
    }
    let verdict = match issuance_owners(&asset_id).await {
        Ok(owners) => judge(&owners, &script),
        Err(why) => Verdict::Unknown(why),
    };
    let control = match info.as_ref().and_then(|i| i.control.clone()) {
        Some(control_id) if is_asset_id(&control_id) => {
            let verdict = match issuance_owners(&control_id).await {
                Ok(owners) => judge(&owners, &script),
                Err(why) => Verdict::Unknown(why),
            };
            Some((control_id, verdict))
        }
        _ => None,
    };
    Ok(Verification { asset_id, issuer: issuer_address.trim().to_string(), info, verdict, control })
}

// ── State and update ─────────────────────────────────────────────

/// One institution's token panel, as the page shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    pub wallet: Load<Wallet>,
    pub busy: Option<String>,
    pub error: Option<String>,
    pub reading: bool,
    pub lookup: Option<Result<Lookup, String>>,
    pub verification: Option<Result<Verification, String>>,
}

impl Default for Panel {
    fn default() -> Self {
        Panel { wallet: Load::Idle, busy: None, error: None, reading: false, lookup: None, verification: None }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ev {
    /// Open the wallet (or reload it).
    Open,
    Loaded(Result<Wallet, UserError>),
    Settle,
    IssueControl,
    IssueRole { slug: String, supply: String },
    /// Send units of a token. `slug` marks an award made by the issuer.
    Send { asset_id: String, address: String, amount: String, slug: Option<String> },
    Backup,
    Check { address: String },
    Looked(Result<Lookup, String>),
    Verify { asset_id: String, issuer: String },
    Verified(Result<Verification, String>),
    Progress(String),
    Done(String),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fx {
    Open,
    Settle,
    IssueControl,
    IssueRole { slug: String, supply: u64 },
    Send { asset_id: String, address: String, amount: u64, slug: Option<String> },
    Backup,
    Check { address: String },
    Verify { asset_id: String, issuer: String },
}

/// Apply an event. Returns the effects to run and, if any, a toast.
pub fn reduce(panel: &mut Panel, ev: Ev, holds: bool) -> (Vec<Fx>, Option<String>) {
    let mut fx = Vec::new();
    let mut toast = None;
    let idle = panel.busy.is_none();
    match ev {
        Ev::Open if idle => {
            panel.wallet = Load::Loading;
            panel.error = None;
            fx.push(Fx::Open);
        }
        Ev::Open => {}
        Ev::Loaded(result) => {
            panel.wallet = match result {
                Ok(wallet) => Load::Ready(wallet),
                Err(error) => Load::Failed(error),
            };
        }
        Ev::Settle if idle && matches!(panel.wallet, Load::Ready(_)) => {
            panel.error = None;
            panel.busy = Some("Waiting for the next Ark round (about a minute)…".to_string());
            fx.push(Fx::Settle);
        }
        Ev::IssueControl if idle => {
            panel.error = None;
            match &panel.wallet {
                Load::Ready(_) if !holds => panel.error = Some("Only the wallet that holds the institution can issue tokens.".to_string()),
                Load::Ready(w) if w.registry.control.is_some() => panel.error = Some("The control token already exists.".to_string()),
                Load::Ready(w) if w.snapshot.sats.available < 330 => {
                    panel.error = Some("Issuing needs a few hundred sats in the wallet. Fund it and settle first.".to_string())
                }
                Load::Ready(_) => {
                    panel.busy = Some("Issuing the control token on Arkade…".to_string());
                    fx.push(Fx::IssueControl);
                }
                _ => {}
            }
        }
        Ev::IssueRole { slug, supply } if idle => {
            panel.error = None;
            let supply = parse_units(&supply);
            match (&panel.wallet, supply) {
                (Load::Ready(_), _) if !holds => panel.error = Some("Only the wallet that holds the institution can issue tokens.".to_string()),
                (Load::Ready(w), _) if w.registry.control.is_none() => panel.error = Some("Issue the control token first.".to_string()),
                (Load::Ready(w), _) if w.registry.roles.contains_key(&slug) => panel.error = Some("That role already has a token.".to_string()),
                (Load::Ready(w), _) if w.snapshot.sats.available < 330 => {
                    panel.error = Some("Issuing needs a few hundred sats in the wallet. Fund it and settle first.".to_string())
                }
                (Load::Ready(_), Err(why)) => panel.error = Some(format!("Supply: {why}")),
                (Load::Ready(_), Ok(supply)) => {
                    panel.busy = Some(format!("Issuing the {} token on Arkade…", ticker(&slug)));
                    fx.push(Fx::IssueRole { slug, supply });
                }
                _ => {}
            }
        }
        Ev::Send { asset_id, address, amount, slug } if idle => {
            panel.error = None;
            let amount = parse_units(&amount);
            let held = match &panel.wallet {
                Load::Ready(w) => Some(w.units_of(&asset_id)),
                _ => None,
            };
            match (held, parse_address(&address), amount) {
                (None, ..) => {}
                (Some(_), Err(why), _) => panel.error = Some(why),
                (Some(_), _, Err(why)) => panel.error = Some(format!("Amount: {why}")),
                (Some(held), Ok(_), Ok(amount)) if u128::from(amount) > held => {
                    panel.error = Some(format!("This wallet holds {held} unit{} of that token.", if held == 1 { "" } else { "s" }))
                }
                (Some(_), Ok(_), Ok(amount)) => {
                    panel.busy = Some("Sending on Arkade…".to_string());
                    fx.push(Fx::Send { asset_id, address: address.trim().to_string(), amount, slug });
                }
            }
        }
        Ev::Backup => fx.push(Fx::Backup),
        Ev::Check { address } if !panel.reading => match parse_address(&address) {
            Ok(_) => {
                panel.reading = true;
                panel.lookup = None;
                fx.push(Fx::Check { address });
            }
            Err(why) => panel.lookup = Some(Err(why)),
        },
        Ev::Looked(result) => {
            panel.reading = false;
            panel.lookup = Some(result);
        }
        Ev::Verify { asset_id, issuer } if !panel.reading => {
            let asset_id = asset_id.trim().to_ascii_lowercase();
            match (is_asset_id(&asset_id), parse_address(&issuer)) {
                (false, _) => panel.verification = Some(Err("An asset id is 68 hexadecimal characters.".to_string())),
                (_, Err(why)) => panel.verification = Some(Err(format!("Issuer address: {why}"))),
                (true, Ok(_)) => {
                    panel.reading = true;
                    panel.verification = None;
                    fx.push(Fx::Verify { asset_id, issuer });
                }
            }
        }
        Ev::Verified(result) => {
            panel.reading = false;
            panel.verification = Some(result);
        }
        Ev::Progress(text) if panel.busy.is_some() => panel.busy = Some(text),
        Ev::Done(text) => {
            panel.busy = None;
            panel.error = None;
            toast = Some(text);
            fx.push(Fx::Open);
        }
        Ev::Failed(why) => {
            panel.busy = None;
            panel.error = Some(why);
        }
        // Anything else arrived while another action was running, or is stale.
        _ => {}
    }
    (fx, toast)
}

// ── Running effects ──────────────────────────────────────────────

fn emit(institution: &str, ev: Ev) {
    dispatch(Msg::Arkade(institution.to_string(), ev));
}

fn now() -> u64 {
    (js_sys::Date::now() / 1000.0) as u64
}

pub async fn run(institution: String, fx: Fx) {
    match fx {
        Fx::Open => emit(&institution, Ev::Loaded(open(&institution).await)),
        Fx::Settle => match bridge("settle", &[&institution]).await {
            Ok(_) => emit(&institution, Ev::Done("Funds settled into Ark".to_string())),
            Err(why) => emit(&institution, Ev::Failed(why)),
        },
        Fx::IssueControl => {
            let result = issue(&institution, "control", ticker("control"), control_d(&institution), 1, None).await;
            finish(&institution, result.map(|issued| {
                let mut registry = load_registry(&institution);
                registry.control = Some(issued);
                save_registry(&institution, &registry);
                "Control token issued".to_string()
            }));
        }
        Fx::IssueRole { slug, supply } => {
            let control = load_registry(&institution).control.map(|c| c.asset_id);
            let result = issue(&institution, &slug, ticker(&slug), crate::nostr::role_d(&institution, &slug), supply, control).await;
            finish(&institution, result.map(|issued| {
                let mut registry = load_registry(&institution);
                registry.roles.insert(slug.clone(), issued);
                save_registry(&institution, &registry);
                format!("{} token issued", ticker(&slug))
            }));
        }
        Fx::Send { asset_id, address, amount, slug } => {
            let result = bridge("send", &[&institution, &address, &asset_id, &amount.to_string()]).await;
            finish(&institution, result.map(|value| {
                let txid = value.get("txid").and_then(|t| t.as_str()).unwrap_or_default().to_string();
                if let Some(slug) = slug {
                    let mut registry = load_registry(&institution);
                    registry.awards.push(Award { slug, address: address.clone(), txid, at: now() });
                    save_registry(&institution, &registry);
                }
                format!("Sent {amount} unit{} on Arkade", if amount == 1 { "" } else { "s" })
            }));
        }
        Fx::Backup => {
            if let Err(why) = bridge("backup", &[&institution]).await {
                emit(&institution, Ev::Failed(why));
            }
        }
        Fx::Check { address } => emit(&institution, Ev::Looked(lookup(&address).await)),
        Fx::Verify { asset_id, issuer } => emit(&institution, Ev::Verified(verify(&asset_id, &issuer).await)),
    }
}

fn finish(institution: &str, result: Result<String, String>) {
    match result {
        Ok(text) => emit(institution, Ev::Done(text)),
        Err(why) => emit(institution, Ev::Failed(why)),
    }
}

async fn issue(institution: &str, what: &str, ticker: String, d: String, supply: u64, control: Option<String>) -> Result<Issued, String> {
    let mut spec = serde_json::json!({
        "amount": supply.to_string(),
        "ticker": ticker,
        "metadata": { "inscription": institution, "d": d },
    });
    if let Some(control) = control {
        spec["controlAssetId"] = serde_json::Value::String(control);
    }
    emit(institution, Ev::Progress(format!("Issuing the {what} token on Arkade…")));
    let value = bridge("issue", &[institution, &spec.to_string()]).await?;
    let asset_id = value.get("assetId").and_then(|a| a.as_str()).ok_or("The wallet did not return an asset id.")?.to_string();
    Ok(Issued { asset_id, ticker, d })
}

async fn open(institution: &str) -> Result<Wallet, UserError> {
    let value = bridge("open", &[institution]).await.map_err(|why| UserError::new("Opening the token wallet", why))?;
    let snapshot: Snapshot = serde_json::from_value(value).map_err(|_| UserError::new("Opening the token wallet", "the wallet answered in an unexpected form"))?;
    let held: Vec<(String, u128)> = snapshot.assets.iter().map(|a| (a.asset_id.clone(), a.amount.parse().unwrap_or(0))).collect();
    let tokens = fetch_tokens(&held).await;
    Ok(Wallet { snapshot, tokens, registry: load_registry(institution) })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Captured from https://signet.arkade.sh on 2026-12-02 (see progress.md).
    const ASSET_ROLE: &str = include_str!("../tests/fixtures/arkade/asset-role.json");
    const ASSET_FORGED: &str = include_str!("../tests/fixtures/arkade/asset-forged.json");
    const ASSET_CONTROL: &str = include_str!("../tests/fixtures/arkade/asset-control.json");
    const VTXOS_C: &str = include_str!("../tests/fixtures/arkade/vtxos-c.json");
    const TX_ROLE: &str = include_str!("../tests/fixtures/arkade/virtualtx-role.json");
    const TX_ROLE_CHECKPOINT: &str = include_str!("../tests/fixtures/arkade/virtualtx-role-checkpoint.json");
    const OWNER_ROLE: &str = include_str!("../tests/fixtures/arkade/vtxo-role-owner.json");
    const TX_FORGED: &str = include_str!("../tests/fixtures/arkade/virtualtx-forged.json");
    const TX_FORGED_CHECKPOINT: &str = include_str!("../tests/fixtures/arkade/virtualtx-forged-checkpoint.json");
    const OWNER_FORGED: &str = include_str!("../tests/fixtures/arkade/vtxo-forged-owner.json");

    const INSCRIPTION: &str = "8c511a203232ace2bf5c643a29b329720da1d840a01a94b0dc7cc3ae65c6145di0";
    const ROLE_ASSET: &str = "d0cc8b20e70cf1cd28152f5e88c1d3b76461b02dc4189c8c3530de5a6f6f3d740000";
    const CONTROL_ASSET: &str = "78b7b7e90f59db3ffe0c603218147d2ffc92f48e2eb4a714941c807e151decf00000";
    const ADDR_A: &str = "tark1qz9l2ctqalrkjyftxcw7gytm83cm3r9pdudmna4v0gncry56h30x4z40f9kycyzzc55v9zja6g45xvmasyzealh03ayqekxfg073pjg7xjv6p9";
    const ADDR_B: &str = "tark1qz9l2ctqalrkjyftxcw7gytm83cm3r9pdudmna4v0gncry56h30x5xa37gjge99eq6q5w6c33pd6wy0qz3frd75jy27m6cdeg0hv62ej688l8p";
    const ADDR_C: &str = "tark1qz9l2ctqalrkjyftxcw7gytm83cm3r9pdudmna4v0gncry56h30x5jex5hdvqc99l4eqq3g56pg45xdmwelg25l3u8h5r5e4y2t7p0t9489qhl";
    const SCRIPT_A: &str = "51208aaf496c4c1042c528c28a5dd22b43337d81059efeef8f480cd8c943fd10c91e";
    const SCRIPT_B: &str = "51201bb1f2248c94b90681476b11885ba711e0145236fa9222bdbd61b943eecd2b32";
    const SCRIPT_C: &str = "51204b26a5dac060a5fd72004514d0515a19bb767e8553f1e1ef41d3352297e0bd65";

    fn wallet(held: &[(&str, u128)], control: bool, available: u64) -> Wallet {
        Wallet {
            snapshot: Snapshot {
                ark: ADDR_A.into(),
                boarding: "tb1pexample".into(),
                sats: Sats { available, ..Sats::default() },
                assets: vec![],
            },
            tokens: held.iter().map(|(id, n)| Token { asset_id: (*id).into(), amount: *n, info: None }).collect(),
            registry: Registry {
                control: control.then(|| Issued { asset_id: CONTROL_ASSET.into(), ticker: "BINST-control".into(), d: String::new() }),
                ..Registry::default()
            },
        }
    }

    fn ready(w: Wallet) -> Panel {
        Panel { wallet: Load::Ready(w), ..Panel::default() }
    }

    // ── Addresses ──

    #[test]
    fn addresses_from_the_spike_map_to_the_scripts_the_indexer_files_them_under() {
        for (address, script) in [(ADDR_A, SCRIPT_A), (ADDR_B, SCRIPT_B), (ADDR_C, SCRIPT_C)] {
            assert_eq!(parse_address(address).unwrap().script_hex(), script);
        }
        assert_eq!(parse_address(&format!("  {ADDR_A}\n")).unwrap().vtxo_key, &SCRIPT_A[4..]);
    }

    #[test]
    fn bad_addresses_are_refused_in_plain_words() {
        assert!(parse_address("").unwrap_err().contains("not an Arkade address"));
        assert!(parse_address("tb1pwvultt3uatc2qk0jzs62jmzzujv6p4mxxhad042qh4srwwnt5j5smh9lw6").unwrap_err().contains("not a signet Arkade address"));
        assert!(parse_address("ark1qw508d6qejxtdg4y5r3zarvary0c5xw7k").unwrap_err().contains("mainnet"));
        // One character changed: the checksum fails.
        let mut broken = ADDR_A.to_string();
        broken.replace_range(20..21, if &broken[20..21] == "q" { "p" } else { "q" });
        assert!(parse_address(&broken).is_err());
    }

    #[test]
    fn units_and_asset_ids_are_checked() {
        assert_eq!(parse_units(" 5 "), Ok(5));
        assert!(parse_units("0").is_err() && parse_units("-1").is_err() && parse_units("1.5").is_err() && parse_units("").is_err());
        assert!(parse_units("1000000001").is_err());
        assert!(is_asset_id(ROLE_ASSET) && !is_asset_id(&ROLE_ASSET[..64]) && !is_asset_id("zz"));
    }

    // ── What the indexer says ──

    #[test]
    fn metadata_decodes_to_the_ticker_inscription_and_role() {
        let info = parse_asset(ASSET_ROLE).unwrap();
        assert_eq!(info.asset_id, ROLE_ASSET);
        assert_eq!(info.supply, "10");
        assert_eq!(info.ticker(), Some("BINST-board"));
        assert_eq!(info.meta("inscription"), Some(INSCRIPTION));
        assert_eq!(info.meta("d"), Some(format!("binst:{INSCRIPTION}:role:board").as_str()));
        assert_eq!(info.meta("decimals"), Some("0"));
        assert_eq!(info.control.as_deref(), Some(CONTROL_ASSET));
        // The control asset names no control asset of its own.
        assert_eq!(parse_asset(ASSET_CONTROL).unwrap().control, None);
    }

    #[test]
    fn truncated_or_odd_metadata_is_an_error_not_a_panic() {
        assert!(decode_metadata("zz").is_err());
        assert!(decode_metadata("0406").is_err());
        assert_eq!(decode_metadata("").unwrap(), vec![]);
        // One field whose bytes are not UTF-8 is shown as hex.
        assert_eq!(decode_metadata("01016101ff").unwrap(), vec![("a".to_string(), "ff".to_string())]);
    }

    #[test]
    fn holdings_count_live_coins_only() {
        let held = parse_holdings(VTXOS_C).unwrap();
        assert_eq!(held, Holdings { sats: 330, coins: 1, assets: vec![(ROLE_ASSET.to_string(), 1)] });
        let spent = VTXOS_C.replace(r#""isSpent":false"#, r#""isSpent":true"#);
        assert_eq!(parse_holdings(&spent).unwrap(), Holdings::default());
        assert_eq!(parse_holdings(r#"{"vtxos":[],"page":null}"#).unwrap(), Holdings::default());
        assert!(parse_holdings("not json").is_err());
    }

    // ── Who issued an asset ──

    /// What `issuance_owners` does, over the captured answers.
    fn owners(tx: &str, checkpoint: &str, owner: &str) -> Vec<Option<String>> {
        let arkade_inputs = parse_virtual_tx_inputs(tx).unwrap();
        assert_eq!(arkade_inputs.len(), 1);
        let checkpoint_inputs = parse_virtual_tx_inputs(checkpoint).unwrap();
        assert_eq!(checkpoint_inputs.len(), 1);
        vec![parse_owner(owner).unwrap()]
    }

    #[test]
    fn the_real_role_asset_traces_to_the_issuer_and_the_forged_one_does_not() {
        let real = owners(TX_ROLE, TX_ROLE_CHECKPOINT, OWNER_ROLE);
        assert_eq!(real, vec![Some(SCRIPT_A.to_string())]);
        assert_eq!(judge(&real, SCRIPT_A), Verdict::Issuer);

        // Profile B minted this one with A's control asset as its label.
        assert_eq!(parse_asset(ASSET_FORGED).unwrap().control.as_deref(), Some(CONTROL_ASSET));
        let forged = owners(TX_FORGED, TX_FORGED_CHECKPOINT, OWNER_FORGED);
        assert_eq!(forged, vec![Some(SCRIPT_B.to_string())]);
        assert_eq!(judge(&forged, SCRIPT_A), Verdict::Other(vec![SCRIPT_B.to_string()]));
    }

    #[test]
    fn the_checkpoint_hop_is_a_different_transaction_from_the_issuance() {
        let issuing = parse_virtual_tx_inputs(TX_ROLE).unwrap();
        let checkpoint = parse_virtual_tx_inputs(TX_ROLE_CHECKPOINT).unwrap();
        assert_eq!(issuing[0].0, "6540c9510ada26531c410b966abc45463965913cf066267f7efe99d8720a1cd6");
        assert_ne!(issuing, checkpoint);
        // The asset id starts with the issuing transaction's id.
        assert_eq!(&ROLE_ASSET[..64], "d0cc8b20e70cf1cd28152f5e88c1d3b76461b02dc4189c8c3530de5a6f6f3d74");
    }

    #[test]
    fn untraceable_inputs_are_unknown_never_verified() {
        assert!(matches!(judge(&[], SCRIPT_A), Verdict::Unknown(_)));
        assert!(matches!(judge(&[None], SCRIPT_A), Verdict::Unknown(_)));
        assert!(matches!(judge(&[Some(SCRIPT_A.into()), None], SCRIPT_A), Verdict::Unknown(_)));
        // One input from anyone else is enough to refuse.
        assert!(matches!(judge(&[Some(SCRIPT_A.into()), Some(SCRIPT_B.into())], SCRIPT_A), Verdict::Other(_)));
        assert!(parse_virtual_tx_inputs(r#"{"txs":[]}"#).is_err());
        assert!(parse_virtual_tx_inputs(r#"{"txs":["bm90IGEgcHNidA=="]}"#).is_err());
    }

    // ── The reducer ──

    #[test]
    fn opening_the_wallet_loads_it_once() {
        let mut panel = Panel::default();
        assert_eq!(reduce(&mut panel, Ev::Open, false).0, vec![Fx::Open]);
        assert!(matches!(panel.wallet, Load::Loading));
        panel.busy = Some("working".into());
        assert!(reduce(&mut panel, Ev::Open, false).0.is_empty());
    }

    #[test]
    fn only_the_holder_issues_and_only_with_funds_and_a_control_token() {
        let mut panel = ready(wallet(&[], false, 9_000));
        let (fx, _) = reduce(&mut panel, Ev::IssueControl, false);
        assert!(fx.is_empty() && panel.error.as_deref().unwrap().contains("holds the institution"));

        assert_eq!(reduce(&mut panel, Ev::IssueControl, true).0, vec![Fx::IssueControl]);
        assert!(panel.busy.is_some());

        let mut panel = ready(wallet(&[], false, 9_000));
        let ev = Ev::IssueRole { slug: "board".into(), supply: "100".into() };
        assert!(reduce(&mut panel, ev.clone(), true).0.is_empty());
        assert_eq!(panel.error.as_deref(), Some("Issue the control token first."));

        let mut panel = ready(wallet(&[], true, 100));
        assert!(reduce(&mut panel, ev.clone(), true).0.is_empty());
        assert!(panel.error.as_deref().unwrap().contains("few hundred sats"));

        let mut panel = ready(wallet(&[], true, 9_000));
        assert_eq!(reduce(&mut panel, ev, true).0, vec![Fx::IssueRole { slug: "board".into(), supply: 100 }]);
        let mut panel = ready(wallet(&[], true, 9_000));
        let bad = Ev::IssueRole { slug: "board".into(), supply: "many".into() };
        assert!(reduce(&mut panel, bad, true).0.is_empty() && panel.error.as_deref().unwrap().starts_with("Supply:"));
    }

    #[test]
    fn a_role_gets_one_token() {
        let mut w = wallet(&[], true, 9_000);
        w.registry.roles.insert("board".into(), Issued { asset_id: ROLE_ASSET.into(), ticker: "BINST-board".into(), d: String::new() });
        let mut panel = ready(w);
        let ev = Ev::IssueRole { slug: "board".into(), supply: "5".into() };
        assert!(reduce(&mut panel, ev, true).0.is_empty());
        assert_eq!(panel.error.as_deref(), Some("That role already has a token."));
    }

    #[test]
    fn sending_checks_the_address_the_amount_and_the_balance() {
        let send = |address: &str, amount: &str| Ev::Send { asset_id: ROLE_ASSET.into(), address: address.into(), amount: amount.into(), slug: Some("board".into()) };

        let mut panel = ready(wallet(&[(ROLE_ASSET, 3)], true, 0));
        assert!(reduce(&mut panel, send("nonsense", "1"), false).0.is_empty());
        assert!(panel.error.as_deref().unwrap().contains("not an Arkade address"));
        assert!(reduce(&mut panel, send(ADDR_B, "0"), false).0.is_empty());
        assert!(panel.error.as_deref().unwrap().starts_with("Amount:"));
        assert!(reduce(&mut panel, send(ADDR_B, "4"), false).0.is_empty());
        assert!(panel.error.as_deref().unwrap().contains("holds 3 units"));

        // A member with no spare sats can still pass a token on: the carrier output travels with it.
        let fx = reduce(&mut panel, send(&format!(" {ADDR_B} "), "1"), false).0;
        assert_eq!(fx, vec![Fx::Send { asset_id: ROLE_ASSET.into(), address: ADDR_B.into(), amount: 1, slug: Some("board".into()) }]);
        assert_eq!(panel.error, None);
    }

    #[test]
    fn actions_wait_for_the_running_one_and_failures_clear_it() {
        let mut panel = ready(wallet(&[(ROLE_ASSET, 3)], true, 9_000));
        panel.busy = Some("Sending on Arkade…".into());
        assert!(reduce(&mut panel, Ev::Settle, true).0.is_empty());
        assert!(reduce(&mut panel, Ev::IssueControl, true).0.is_empty());
        reduce(&mut panel, Ev::Failed("The operator did not answer.".into()), true);
        assert_eq!((panel.busy.clone(), panel.error.as_deref()), (None, Some("The operator did not answer.")));
        let (fx, toast) = reduce(&mut panel, Ev::Done("Sent 1 unit on Arkade".into()), true);
        assert_eq!(fx, vec![Fx::Open]);
        assert_eq!(toast.as_deref(), Some("Sent 1 unit on Arkade"));
        assert_eq!(panel.error, None);
    }

    #[test]
    fn visitors_can_check_without_a_wallet() {
        let mut panel = Panel::default();
        assert!(reduce(&mut panel, Ev::Check { address: "x".into() }, false).0.is_empty());
        assert!(matches!(panel.lookup, Some(Err(_))));
        assert_eq!(reduce(&mut panel, Ev::Check { address: ADDR_C.into() }, false).0, vec![Fx::Check { address: ADDR_C.into() }]);
        assert!(panel.reading);
        // A second check waits for the first.
        assert!(reduce(&mut panel, Ev::Check { address: ADDR_B.into() }, false).0.is_empty());

        let mut panel = Panel::default();
        let bad_asset = Ev::Verify { asset_id: "abc".into(), issuer: ADDR_A.into() };
        assert!(reduce(&mut panel, bad_asset, false).0.is_empty() && matches!(panel.verification, Some(Err(_))));
        let ok = Ev::Verify { asset_id: ROLE_ASSET.to_uppercase(), issuer: ADDR_A.into() };
        assert_eq!(reduce(&mut panel, ok, false).0, vec![Fx::Verify { asset_id: ROLE_ASSET.into(), issuer: ADDR_A.into() }]);
    }

    #[test]
    fn registry_round_trips_and_tolerates_old_or_partial_json() {
        let mut registry = Registry::default();
        registry.roles.insert("board".into(), Issued { asset_id: ROLE_ASSET.into(), ticker: ticker("board"), d: crate::nostr::role_d(INSCRIPTION, "board") });
        registry.awards.push(Award { slug: "board".into(), address: ADDR_B.into(), txid: "ab".into(), at: 1 });
        let json = serde_json::to_string(&registry).unwrap();
        assert_eq!(serde_json::from_str::<Registry>(&json).unwrap(), registry);
        assert_eq!(serde_json::from_str::<Registry>("{}").unwrap(), Registry::default());
        assert_eq!(ticker("board"), "BINST-board");
        assert_eq!(control_d(INSCRIPTION), format!("binst:{INSCRIPTION}:control"));
    }

    #[test]
    fn snapshots_parse_the_bridge_json() {
        let json = r#"{"ok":true,"ark":"tark1x","boarding":"tb1px","sats":{"available":9340,"settled":0,"preconfirmed":0,"boardingConfirmed":10000,"boardingUnconfirmed":0},"assets":[{"assetId":"ab","amount":"9"}]}"#;
        let snapshot: Snapshot = serde_json::from_str(json).unwrap();
        assert_eq!(snapshot.sats.boarding_confirmed, 10_000);
        assert_eq!(snapshot.assets, vec![Held { asset_id: "ab".into(), amount: "9".into() }]);
    }
}
