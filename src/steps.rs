//! The BINST step catalog v1: standard step types built on payments,
//! signatures and Nostr actions. The spec is `STEPS-CATALOG.md`; the
//! machine-readable copy is `assets/steps-catalog.v1.json`.
//!
//! A template v1 step names a type by ID (`nostr.zap@1`) and fills its
//! params. This module loads the catalog, checks IDs and params, and computes
//! the `binst_ref` commitment that binds a payment to one step.

use serde::Deserialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

const CATALOG_JSON: &str = include_str!("../assets/steps-catalog.v1.json");

/// The v0 schema's `action_type` values. Each catalog type maps to one of
/// them so readers that know only v0 still show something sensible.
#[cfg_attr(not(test), allow(dead_code))]
pub const V0_ACTION_TYPES: [&str; 5] = ["approval", "signature", "verification", "payment", "upload"];

#[cfg_attr(not(test), allow(dead_code))]
pub const FAMILIES: [&str; 5] = ["ln", "cashu", "fedimint", "btc", "nostr"];

/// Citrea testnet, the chain every `binst_ref` names.
pub const CITREA_TESTNET: u64 = 5115;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum Verify {
    /// Citrea can check the evidence itself (R8).
    C,
    /// A role key signs that it checked the evidence.
    A,
    /// Only a client can check; a third party is involved.
    X,
}

impl Verify {
    pub fn label(self) -> &'static str {
        match self {
            Verify::C => "Contract-verifiable",
            Verify::A => "Attested by a role",
            Verify::X => "Client-checked only",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ParamSpec {
    pub name: String,
    pub kind: String,
    pub required: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct StepType {
    pub id: String,
    pub family: String,
    pub title: String,
    pub action_type: String,
    pub verify: Verify,
    pub trust: String,
    pub networks: Vec<String>,
    pub params: Vec<ParamSpec>,
    pub evidence: Vec<String>,
    pub spec: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Catalog {
    pub catalog: String,
    pub version: u32,
    pub types: Vec<StepType>,
}

impl Catalog {
    pub fn get(&self, id: &str) -> Option<&StepType> {
        self.types.iter().find(|t| t.id == id)
    }

    pub fn family<'a>(&'a self, family: &'a str) -> impl Iterator<Item = &'a StepType> {
        self.types.iter().filter(move |t| t.family == family)
    }
}

/// The bundled catalog, parsed once. The JSON is checked by the tests, so a
/// parse failure here is a build defect.
pub fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| serde_json::from_str(CATALOG_JSON).expect("assets/steps-catalog.v1.json is valid"))
}

/// The catalog reference a v1 template inscribes (schema `$defs/catalog_ref`):
/// `{"id": "binst-steps@1", "sha256": <hex>}`. The hash covers the exact bytes
/// of `assets/steps-catalog.v1.json`, so a template stays bound to the
/// catalog it was written against even if the file changes later.
pub fn catalog_ref() -> Value {
    static SHA256: OnceLock<String> = OnceLock::new();
    let sha256 = SHA256.get_or_init(|| crate::evidence::hex(&Sha256::digest(CATALOG_JSON.as_bytes())));
    let cat = catalog();
    serde_json::json!({ "id": format!("{}@{}", cat.catalog, cat.version), "sha256": sha256 })
}

/// `<family>.<name>@<major>`: lowercase ASCII, at most 32 characters.
#[cfg_attr(not(test), allow(dead_code))]
pub fn valid_id(id: &str) -> bool {
    let Some((head, major)) = id.split_once('@') else { return false };
    let Some((family, name)) = head.split_once('.') else { return false };
    id.len() <= 32
        && FAMILIES.contains(&family)
        && !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !major.is_empty()
        && major.bytes().all(|b| b.is_ascii_digit())
        && !major.starts_with('0')
}

// ── Params ───────────────────────────────────────────────────────

fn is_hex(s: &str) -> bool {
    !s.is_empty() && s.len() % 2 == 0 && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn is_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !s.starts_with('-')
}

fn is_pubkey(s: &str) -> bool {
    s.len() == 66 && is_hex(s) && (s.starts_with("02") || s.starts_with("03"))
}

fn check_kind(kind: &str, value: &Value) -> Result<(), String> {
    let ok = match kind {
        "msat" | "sat" => value.as_u64().is_some_and(|v| v > 0),
        "u64" => value.as_u64().is_some(),
        "hex" => value.as_str().is_some_and(is_hex),
        "hex32" => value.as_str().is_some_and(|s| s.len() == 64 && is_hex(s)),
        "xonly" => value.as_str().is_some_and(|s| s.len() == 64 && is_hex(s)),
        "pubkey" => value.as_str().is_some_and(is_pubkey),
        "pubkey_list" => value
            .as_array()
            .is_some_and(|a| !a.is_empty() && a.iter().all(|v| v.as_str().is_some_and(is_pubkey))),
        "string" => value.as_str().is_some_and(|s| !s.trim().is_empty()),
        "string_list" => value
            .as_array()
            .is_some_and(|a| !a.is_empty() && a.iter().all(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))),
        "slug" => value.as_str().is_some_and(is_slug),
        "url" => value.as_str().is_some_and(|s| s.starts_with("https://") && s.len() > "https://".len()),
        _ => match kind.strip_prefix("enum:") {
            Some(options) => value.as_str().is_some_and(|s| options.split('|').any(|o| o == s)),
            None => return Err(format!("unknown param kind {kind}")),
        },
    };
    if ok { Ok(()) } else { Err(format!("expected {kind}")) }
}

/// Check a step's params against its type: every required param present,
/// every value of the right kind, nothing unknown.
pub fn validate_params(step: &StepType, params: &Map<String, Value>) -> Result<(), String> {
    for spec in &step.params {
        match params.get(&spec.name) {
            Some(value) => check_kind(&spec.kind, value).map_err(|e| format!("{}: {e}", spec.name))?,
            None if spec.required => return Err(format!("{}: missing", spec.name)),
            None => {}
        }
    }
    if let Some(unknown) = params.keys().find(|k| !step.params.iter().any(|p| &p.name == *k)) {
        return Err(format!("{unknown}: not a param of {}", step.id));
    }
    Ok(())
}

// ── Template v1 steps ────────────────────────────────────────────

/// The v1 fields of one template step, read from the raw inscription JSON.
/// `binst-inscription` ignores them, so they are read here until the crate
/// gains them.
#[derive(Clone, Debug, PartialEq)]
pub struct StepRef {
    pub name: String,
    pub step: String,
    pub role: Option<String>,
    pub params: Map<String, Value>,
}

/// Read the v1 step fields of a template body. Steps without `step` are v0
/// steps and come back as `None`.
pub fn step_refs(template_json: &str) -> Result<Vec<Option<StepRef>>, String> {
    let body: Value = serde_json::from_str(template_json).map_err(|e| format!("not JSON: {e}"))?;
    let steps = body.get("steps").and_then(Value::as_array).ok_or("no steps")?;
    Ok(steps
        .iter()
        .map(|s| {
            let step = s.get("step")?.as_str()?.to_string();
            Some(StepRef {
                name: s.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
                step,
                role: s.get("role").and_then(Value::as_str).map(str::to_string),
                params: s.get("params").and_then(Value::as_object).cloned().unwrap_or_default(),
            })
        })
        .collect())
}

/// Check one v1 step against the catalog.
pub fn check_step(step: &StepRef) -> Result<&'static StepType, String> {
    let ty = catalog().get(&step.step).ok_or_else(|| format!("{}: unknown step type {}", step.name, step.step))?;
    validate_params(ty, &step.params).map_err(|e| format!("{}: {e}", step.name))?;
    if let Some(role) = &step.role {
        if !is_slug(role) {
            return Err(format!("{}: role must be a slug", step.name));
        }
    }
    Ok(ty)
}

// ── binst_ref ────────────────────────────────────────────────────

/// The message a payment commits to (STEPS-CATALOG §2.3).
pub fn binst_ref_message(chain: u64, instance: &str, step: u32, payer: Option<&str>) -> String {
    format!(
        "BINST pay v1\nchain:{chain}\ninstance:{}\nstep:{step}\npayer:{}",
        instance.to_ascii_lowercase(),
        payer.map(str::to_ascii_lowercase).unwrap_or_else(|| "-".to_string())
    )
}

/// `sha256(binst_ref_message)`, carried in a BOLT11 `h` tag, a zap request,
/// a NUT-18 request id or an OP_RETURN.
pub fn binst_ref(chain: u64, instance: &str, step: u32, payer: Option<&str>) -> [u8; 32] {
    Sha256::digest(binst_ref_message(chain, instance, step, payer).as_bytes()).into()
}

/// The message a `btc.bip322-sign@1` step's address signs: the step's own
/// `message` param bound to the chain, instance and step, so a signature made
/// for anything else does not verify.
pub fn bip322_step_message(chain: u64, instance: &str, step: u32, message: Option<&str>) -> String {
    format!(
        "BINST sign v1\nchain:{chain}\ninstance:{}\nstep:{step}\nmessage:{}",
        instance.to_ascii_lowercase(),
        message.unwrap_or("-")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The pin a v1 template inscribes. If `assets/steps-catalog.v1.json`
    /// changes, this value changes with it: templates already inscribed keep
    /// citing the old hash, so a change means a new catalog version, not an
    /// edit in place.
    #[test]
    fn catalog_ref_pins_the_exact_catalog_bytes() {
        assert_eq!(
            catalog_ref(),
            json!({ "id": "binst-steps@1", "sha256": "d154e01381a683fdca7a024106a99f88251e8727a6397c7bdcaa12605392accb" })
        );
    }

    /// Bodies inscribed before the pin carry the bare `"binst-steps@1"`;
    /// readers load both forms.
    #[test]
    fn step_refs_read_both_catalog_forms() {
        let step = r#"[{"name":"receipt","action_type":"signature","step":"nostr.label@1","role":"example-treasurer","params":{"label":"dues-paid","signer_role":"example-treasurer"}}]"#;
        let pinned = format!(r#"{{"type":"process_template","v":1,"catalog":{},"steps":{step}}}"#, catalog_ref());
        let bare = format!(r#"{{"type":"process_template","v":1,"catalog":"binst-steps@1","steps":{step}}}"#);
        for body in [pinned, bare] {
            let refs = step_refs(&body).unwrap();
            let r = refs[0].as_ref().unwrap();
            assert_eq!((r.step.as_str(), r.role.as_deref()), ("nostr.label@1", Some("example-treasurer")), "{body}");
            check_step(r).unwrap();
        }
    }

    #[test]
    fn catalog_parses_with_36_types() {
        let c = catalog();
        assert_eq!(c.catalog, "binst-steps");
        assert_eq!(c.version, 1);
        assert_eq!(c.types.len(), 36);
        for family in FAMILIES {
            assert!(c.family(family).count() >= 5, "{family} has too few types");
        }
    }

    #[test]
    fn every_type_is_well_formed() {
        let c = catalog();
        let mut ids: Vec<&str> = c.types.iter().map(|t| t.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), c.types.len(), "duplicate IDs");
        for t in &c.types {
            assert!(valid_id(&t.id), "{}", t.id);
            assert!(t.id.starts_with(&format!("{}.", t.family)), "{}", t.id);
            assert!(V0_ACTION_TYPES.contains(&t.action_type.as_str()), "{}", t.id);
            assert!(!t.spec.is_empty() && t.spec.iter().all(|u| u.starts_with("https://")), "{}", t.id);
            assert!(!t.networks.is_empty() && !t.networks.iter().any(|n| n == "mainnet"), "{}", t.id);
            for p in &t.params {
                // every kind the catalog uses is one check_kind knows
                assert_ne!(check_kind(&p.kind, &Value::Null), Err(format!("unknown param kind {}", p.kind)), "{}", t.id);
            }
        }
    }

    #[test]
    fn id_format() {
        assert!(valid_id("ln.bolt11-pay@1"));
        assert!(valid_id("nostr.zap@12"));
        assert!(!valid_id("ln.bolt11-pay"));
        assert!(!valid_id("ln.Bolt11@1"));
        assert!(!valid_id("evm.pay@1"));
        assert!(!valid_id("ln.pay@01"));
        assert!(!valid_id("ln.@1"));
        assert!(!valid_id("ln.a-very-long-step-type-name-here@1"));
    }

    #[test]
    fn params_are_checked() {
        let ty = catalog().get("ln.bolt11-pay@1").unwrap();
        let node = "03e7156ae33b0a208d0744199163177e909e80176e55d97a2f221ede0f934dd9ad";
        let ok = json!({ "amount_msat": 21000, "payee_node_id": node });
        assert_eq!(validate_params(ty, ok.as_object().unwrap()), Ok(()));

        let missing = json!({ "amount_msat": 21000 });
        assert!(validate_params(ty, missing.as_object().unwrap()).unwrap_err().contains("payee_node_id"));

        let zero = json!({ "amount_msat": 0, "payee_node_id": node });
        assert!(validate_params(ty, zero.as_object().unwrap()).is_err());

        let extra = json!({ "amount_msat": 1, "payee_node_id": node, "memo": "x" });
        assert!(validate_params(ty, extra.as_object().unwrap()).unwrap_err().contains("memo"));

        let enums = catalog().get("btc.timelock@1").unwrap();
        let p = json!({ "kind": "cltv", "value": 120000, "script_pubkey": "51" });
        assert_eq!(validate_params(enums, p.as_object().unwrap()), Ok(()));
        let p = json!({ "kind": "ctv", "value": 1, "script_pubkey": "51" });
        assert!(validate_params(enums, p.as_object().unwrap()).is_err());
    }

    #[test]
    fn v1_template_steps_are_read_and_checked() {
        let body = r#"{"v":1,"type":"process_template","name":"example-membership-dues","institution_id":"x",
            "steps":[
              {"name":"example-dues-zap","action_type":"payment","step":"nostr.zap@1","role":"example-member",
               "params":{"lightning_address":"treasurer@example.invalid","zapper_pubkey":"0000000000000000000000000000000000000000000000000000000000000001","recipient_pubkey":"0000000000000000000000000000000000000000000000000000000000000002","amount_msat":21000}},
              {"name":"legacy","action_type":"approval"}
            ]}"#;
        let refs = step_refs(body).unwrap();
        assert_eq!(refs.len(), 2);
        let zap = refs[0].as_ref().unwrap();
        assert_eq!(zap.step, "nostr.zap@1");
        assert_eq!(check_step(zap).unwrap().verify, Verify::C);
        assert!(refs[1].is_none());

        let mut bad = zap.clone();
        bad.step = "nostr.nope@1".into();
        assert!(check_step(&bad).is_err());
    }

    #[test]
    fn v1_body_still_parses_as_v0_entity() {
        // Existing readers must keep working on v1 templates.
        let body = r#"{"v":1,"type":"process_template","name":"t","institution_id":"x",
            "steps":[{"name":"s","action_type":"payment","step":"ln.bolt11-pay@1","params":{}}]}"#;
        let parsed = binst_inscription::parse_binst_body(body).unwrap();
        assert!(matches!(parsed, binst_inscription::BinstEntity::ProcessTemplate(_)));
    }

    #[test]
    fn binst_ref_is_stable() {
        let msg = binst_ref_message(CITREA_TESTNET, "0xABCDEF", 2, None);
        assert_eq!(msg, "BINST pay v1\nchain:5115\ninstance:0xabcdef\nstep:2\npayer:-");
        let a = binst_ref(CITREA_TESTNET, "0xABCDEF", 2, None);
        assert_eq!(a, binst_ref(CITREA_TESTNET, "0xabcdef", 2, None));
        assert_ne!(a, binst_ref(CITREA_TESTNET, "0xabcdef", 3, None));
        assert_eq!(a, <[u8; 32]>::from(Sha256::digest(msg.as_bytes())));
    }
}
