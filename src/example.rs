//! Example Institution drafts (STEPS-CATALOG.md §6, decisions in §8).
//!
//! `examples/example-institution/example.json` lists the processes, steps,
//! roles and params. These tests check every step against the catalog, build
//! each inscription body with the same code the define form uses, and compare
//! the generated drafts with the committed files beside it. Run
//! `BLESS=1 cargo test --lib example` to rewrite them after editing the source.
//!
//! Nothing here signs, broadcasts or publishes. Values written `{{name}}` are
//! filled in at M4, when the keys, hashes and addresses exist.

use binst_inscription::{BinstEntity, InstitutionBody, ProcessTemplateBody, StepDef};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::model::Step;
use crate::nostr::{self, Template};
use crate::steps::{self, StepRef};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/example-institution");
const SOURCE: &str = include_str!("../examples/example-institution/example.json");

/// Placeholders as they appear in the drafts.
const INSTITUTION_ID: &str = "{{institution_id}}";

#[derive(Deserialize)]
struct Example {
    institution: Institution,
    roles: Vec<Role>,
    processes: Vec<Process>,
    extra_instances: Vec<ExtraInstance>,
}

#[derive(Deserialize)]
struct Institution {
    name: String,
    /// The Nostr key the holder binds; it defines roles and awards badges.
    issuer: String,
    slug: String,
    description: String,
    website: String,
}

#[derive(Deserialize)]
struct Role {
    slug: String,
    name: String,
    description: String,
    holders: Vec<String>,
}

#[derive(Deserialize)]
struct Process {
    name: String,
    description: String,
    steps: Vec<ExampleStep>,
}

#[derive(Deserialize)]
struct ExampleStep {
    name: String,
    step: String,
    role: String,
    params: Map<String, Value>,
}

#[derive(Deserialize)]
struct ExtraInstance {
    process: String,
    ends: String,
    reject_step: u32,
    note: String,
}

fn example() -> Example {
    serde_json::from_str(SOURCE).expect("example.json parses")
}

fn is_placeholder(v: &Value) -> bool {
    v.as_str().is_some_and(|s| s.starts_with("{{") && s.ends_with("}}"))
}

/// A well-formed stand-in for a placeholder, so the catalog check runs on
/// every param, including the ones only known at M4.
fn dummy(kind: &str) -> Value {
    const X: &str = "79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";
    match kind {
        "msat" | "sat" | "u64" => json!(1),
        "hex32" => json!("00".repeat(32)),
        "hex" => json!("5120".to_string() + &"00".repeat(32)),
        "xonly" => json!(X),
        "pubkey" => json!(format!("02{X}")),
        "pubkey_list" => json!([format!("02{X}")]),
        "slug" => json!("example"),
        "url" => json!("https://example.com"),
        "string_list" => json!(["x"]),
        k if k.starts_with("enum:") => json!(k[5..].split('|').next().unwrap_or_default()),
        _ => json!("x"),
    }
}

fn filled(step: &ExampleStep) -> Map<String, Value> {
    let ty = steps::catalog().get(&step.step).unwrap_or_else(|| panic!("{}: unknown type {}", step.name, step.step));
    step.params
        .iter()
        .map(|(name, value)| {
            let value = match value {
                v if is_placeholder(v) => dummy(&ty.params.iter().find(|p| &p.name == name).map(|p| p.kind.clone()).unwrap_or_default()),
                Value::Array(items) if items.iter().any(is_placeholder) => {
                    dummy(&ty.params.iter().find(|p| &p.name == name).map(|p| p.kind.clone()).unwrap_or_default())
                }
                v => v.clone(),
            };
            (name.clone(), value)
        })
        .collect()
}

fn model_steps(process: &Process) -> Vec<Step> {
    process
        .steps
        .iter()
        .map(|s| {
            let ty = steps::catalog().get(&s.step).expect("catalog type");
            let mut step = Step::plain(s.name.clone(), ty.action_type.clone());
            step.kind = s.step.clone();
            step.role = s.role.clone();
            step.params = s.params.clone();
            step
        })
        .collect()
}

fn template_entity(process: &Process, institution_id: &str) -> BinstEntity {
    BinstEntity::ProcessTemplate(ProcessTemplateBody {
        v: 1,
        name: process.name.clone(),
        institution_id: institution_id.to_string(),
        description: Some(process.description.clone()),
        citrea_contract: None,
        steps: model_steps(process).iter().map(|s| StepDef { name: s.name.clone(), action_type: Some(s.action.clone()) }).collect(),
    })
}

fn template_body(process: &Process, institution_id: &str) -> String {
    let entity = template_entity(process, institution_id);
    let bytes = crate::actions::template_v1_body(&entity, &model_steps(process)).expect("every example step has a role").to_json().expect("body serialises");
    String::from_utf8(bytes).expect("utf-8")
}

fn institution_body(ex: &Example) -> String {
    let entity = BinstEntity::Institution(InstitutionBody {
        v: 0,
        name: ex.institution.name.clone(),
        admin: "{{admin_xonly_pubkey}}".into(),
        citrea_contract: None,
        membership_rune: None,
        description: Some(ex.institution.description.clone()),
        website: (!ex.institution.website.is_empty()).then(|| ex.institution.website.clone()),
        vault: Some("{{admin_vault_address}}".into()),
    });
    let bytes = crate::txbuilder::Body::from(&entity).to_json().expect("body serialises");
    String::from_utf8(bytes).expect("utf-8")
}

fn file_name(index: usize, process: &Process) -> String {
    format!("templates/{:02}-{}.json", index + 1, process.name)
}

fn instance_ph(process: &str, n: u32) -> String {
    if n == 1 { format!("{{{{instance:{process}}}}}") } else { format!("{{{{instance:{process}#{n}}}}}") }
}

/// The tag every step event carries (`check_event_step`).
fn step_tag(instance: &str, step: usize) -> Vec<String> {
    vec!["binst".into(), instance.into(), step.to_string()]
}

fn event(signer: &str, when: &str, purpose: &str, t: Template) -> Value {
    json!({ "signer": signer, "when": when, "purpose": purpose, "kind": t.kind, "tags": t.tags, "content": t.content })
}

/// Unsigned Nostr drafts: setup events, then one entry per step event.
fn nostr_drafts(ex: &Example) -> Value {
    let issuer = ex.institution.issuer.as_str();
    let holders = |slug: &str| ex.roles.iter().find(|r| r.slug == slug).map(|r| r.holders.clone()).unwrap_or_default();
    let first = |slug: &str| holders(slug).first().cloned().unwrap_or_default();
    let treasurer = first("example-treasurer");
    let member = first("example-member");
    let board = holders("example-board-member");
    let mut setup = vec![event(
        issuer,
        "after the institution confirms; the holder signs the BIP-322 binding first",
        "binding announcement (kind 30078)",
        nostr::announcement_template(INSTITUTION_ID, &ex.institution.name, "{{holder_address}}", "{{bip322_binding_signature}}", 0),
    )];
    for role in &ex.roles {
        setup.push(event(issuer, "setup", &format!("role definition {}", role.slug), nostr::role_template(INSTITUTION_ID, &role.slug, &role.name, &role.description, 0)));
    }
    for role in &ex.roles {
        for holder in &role.holders {
            setup.push(event(issuer, "setup", &format!("award {} to {holder}", role.slug), nostr::award_template(INSTITUTION_ID, issuer, &role.slug, holder, 0)));
        }
    }
    setup.push(json!({
        "signer": treasurer, "when": "setup, before any nutzap", "purpose": "NIP-61 nutzap info (kind 10019)",
        "kind": 10019, "tags": [["mint", "https://testnut.cashu.space", "sat"], ["pubkey", "{{treasurer_p2pk_pubkey}}"], ["relay", "{{relay_url}}"]], "content": ""
    }));
    setup.push(event(issuer, "setup", "revocation list, empty (kind 30078)", nostr::revocations_template(INSTITUTION_ID, &[], 0)));

    let mut per_step = Vec::new();
    for process in &ex.processes {
        let inst = instance_ph(&process.name, 1);
        for (i, s) in process.steps.iter().enumerate() {
            let signer = first(&s.role);
            let tag = step_tag(&inst, i);
            let mut add = |signer: &str, purpose: &str, kind: u32, mut tags: Vec<Vec<String>>, content: &str| {
                tags.push(tag.clone());
                per_step.push(json!({ "process": process.name, "step": i, "step_name": s.name, "signer": signer,
                    "when": "at the step", "purpose": purpose, "kind": kind, "tags": tags, "content": content }));
            };
            match s.step.as_str() {
                "nostr.zap@1" => {
                    add(&signer, "zap request (kind 9734), sent to the LNURL server, not to relays", 9734,
                        vec![vec!["p".into(), treasurer.clone()], vec!["amount".into(), s.params["amount_msat"].to_string()],
                             vec!["relays".into(), "{{relay_url}}".into()], vec!["binst-ref".into(), format!("{{{{binst_ref:{}:{i}}}}}", process.name)]], "");
                    add("{{lnurl_nostr_pubkey}}", "zap receipt (kind 9735), published by the LNURL server", 9735,
                        vec![vec!["p".into(), treasurer.clone()], vec!["bolt11".into(), "{{zap_bolt11}}".into()], vec!["description".into(), "{{zap_request_json}}".into()]], "");
                }
                "nostr.label@1" => add(&signer, "NIP-32 label (kind 1985)", 1985,
                    vec![vec!["L".into(), "binst".into()], vec!["l".into(), s.params["label"].as_str().unwrap_or_default().into(), "binst".into()]], ""),
                "nostr.badge-award@1" => {
                    let role = s.params["role"].as_str().unwrap_or_default();
                    let t = nostr::award_template(INSTITUTION_ID, issuer, role, &member, 0);
                    add(issuer, &format!("badge award {role} (kind 8), from the institution's bound key"), 8, t.tags, "");
                }
                "nostr.nutzap@1" => add(&signer, "nutzap (kind 9321) with DLEQ-carrying proofs", 9321,
                    vec![vec!["proof".into(), "{{cashu_proof_json}}".into()], vec!["u".into(), "https://testnut.cashu.space".into()], vec!["p".into(), treasurer.clone()]], ""),
                "nostr.event-sign@1" => add(&signer, "signed note (kind 1)", 1, vec![], "{{text}}"),
                "nostr.threshold-sign@1" => {
                    for n in 1..=2 {
                        add(&board[n - 1], "approval (kind 7) of the previous step's event", 7,
                            vec![vec!["e".into(), format!("{{{{event_id:{}:{}}}}}", process.name, i.saturating_sub(1))]], "+");
                    }
                }
                _ => {}
            }
        }
    }
    json!({
        "note": "Unsigned drafts. Nothing is published without Diego's OK. created_at, pubkey, id and sig are set when signing. Every step event carries [\"binst\", <instance address, lowercase>, <step index>].",
        "setup": setup,
        "steps": per_step,
    })
}

/// Citrea calls in order: createInstance per template, then executeStep per
/// step with the shape of its `data`.
fn citrea_drafts(ex: &Example) -> Value {
    let mut calls = Vec::new();
    let mut create = |process: &Process, n: u32| {
        let steps = model_steps(process);
        calls.push(json!({
            "call": "createInstance(string,string[],string[])", "selector": "0x6f794b70",
            "to": crate::storage::CITREA_FACTORY_ADDRESS,
            "args": { "templateInscriptionId": format!("{{{{template_id:{}}}}}", process.name),
                      "stepNames": steps.iter().map(|s| s.name.clone()).collect::<Vec<_>>(),
                      "stepActionTypes": steps.iter().map(|s| s.l2_action().to_string()).collect::<Vec<_>>() },
            "yields": instance_ph(&process.name, n),
        }));
    };
    for process in &ex.processes {
        create(process, 1);
    }
    for extra in &ex.extra_instances {
        let process = ex.processes.iter().find(|p| p.name == extra.process).expect("extra instance names a process");
        create(process, 2);
    }
    for process in &ex.processes {
        for (i, s) in process.steps.iter().enumerate() {
            let ty = steps::catalog().get(&s.step).expect("catalog type");
            let evidence: Map<String, Value> = ty.evidence.iter().map(|f| (f.clone(), json!(format!("{{{{{f}}}}}")))).collect();
            calls.push(json!({
                "call": "executeStep(uint8,string)", "selector": "0xf16e3a23", "to": instance_ph(&process.name, 1),
                "args": { "status": 1, "data": crate::evidence::step_data(&s.step, &Value::Object(evidence)) },
                "step": i, "step_name": s.name,
            }));
        }
    }
    for extra in &ex.extra_instances {
        let process = ex.processes.iter().find(|p| p.name == extra.process).expect("process");
        for i in 0..=extra.reject_step {
            let s = &process.steps[i as usize];
            let rejected = i == extra.reject_step;
            calls.push(json!({
                "call": "executeStep(uint8,string)", "selector": "0xf16e3a23", "to": instance_ph(&process.name, 2),
                "args": { "status": if rejected { 2 } else { 1 }, "data": if rejected { json!(extra.note) } else { json!(format!("{{{{data:{}#2:{i}}}}}", process.name)) } },
                "step": i, "step_name": s.name,
                "note": if rejected { "status 2 = Rejected. The app always sends 1, so this call is sent by hand (cast or a small script)." } else { "" },
            }));
        }
    }
    json!({
        "note": "Citrea testnet (chain 5115). Nothing is sent without Diego's OK. Placeholders are filled from earlier results: template ids from the inscriptions, instance addresses from createInstance receipts.",
        "ends": ex.extra_instances.iter().map(|e| format!("{}#2 ends {}", e.process, e.ends)).collect::<Vec<_>>(),
        "calls": calls,
    })
}

/// Every draft file: (path relative to DIR, contents).
fn drafts() -> Vec<(String, String)> {
    let ex = example();
    let mut out = vec![("institution.json".to_string(), institution_body(&ex) + "\n")];
    for (i, process) in ex.processes.iter().enumerate() {
        out.push((file_name(i, process), template_body(process, INSTITUTION_ID) + "\n"));
    }
    out.push(("nostr-events.json".into(), serde_json::to_string_pretty(&nostr_drafts(&ex)).unwrap() + "\n"));
    out.push(("citrea-calls.json".into(), serde_json::to_string_pretty(&citrea_drafts(&ex)).unwrap() + "\n"));
    out
}

#[test]
fn every_example_step_is_a_valid_catalog_step() {
    let ex = example();
    assert_eq!(ex.institution.slug, "example-institution");
    for process in &ex.processes {
        assert!(process.name.starts_with("example-"), "{}", process.name);
        for s in &process.steps {
            assert!(s.name.starts_with("example-"), "{}", s.name);
            let r = StepRef { name: s.name.clone(), step: s.step.clone(), role: Some(s.role.clone()), params: filled(s) };
            steps::check_step(&r).unwrap_or_else(|e| panic!("{e}"));
            assert!(ex.roles.iter().any(|role| role.slug == s.role), "{}: unknown role {}", s.name, s.role);
        }
    }
    for role in &ex.roles {
        assert!(role.slug.starts_with("example-"));
    }
}

#[test]
fn example_templates_load_back_as_definitions() {
    let ex = example();
    let inst = "ab".repeat(32) + "i0";
    for process in &ex.processes {
        let body = template_body(process, &inst);
        let def = crate::load::definition_from_body(&("cd".repeat(32) + "i0"), &body, &inst, crate::model::Provenance::Verified)
            .unwrap_or_else(|| panic!("{} does not load", process.name));
        assert_eq!(def.steps, model_steps(process), "{}", process.name);
        assert!(body.len() < 2_000, "{} body is {} bytes", process.name, body.len());
    }
}

#[test]
fn example_drafts_match_the_committed_files() {
    let bless = std::env::var("BLESS").is_ok();
    for (path, contents) in drafts() {
        let full = format!("{DIR}/{path}");
        if bless {
            std::fs::create_dir_all(std::path::Path::new(&full).parent().unwrap()).unwrap();
            std::fs::write(&full, &contents).unwrap();
        } else {
            let committed = std::fs::read_to_string(&full).unwrap_or_default();
            assert!(committed == contents, "{path} is out of date: run BLESS=1 cargo test --lib example");
        }
    }
}

#[test]
fn example_counts_match_the_plan() {
    let ex = example();
    let steps: usize = ex.processes.iter().map(|p| p.steps.len()).sum();
    assert_eq!(ex.processes.len(), 6);
    assert_eq!(steps, 20, "STEPS-CATALOG §6.3 counts 20 step executions");
    let citrea = citrea_drafts(&ex);
    assert_eq!(citrea["calls"].as_array().unwrap().len(), 29, "7 createInstance + 20 steps + 2 on the rejected instance");
    let nostr = nostr_drafts(&ex);
    let n = nostr["setup"].as_array().unwrap().len() + nostr["steps"].as_array().unwrap().len();
    assert_eq!(n, 24, "11 setup events + 13 step events");
}

#[test]
fn example_drafts_carry_what_the_verifiers_check() {
    let ex = example();
    let drafts = nostr_drafts(&ex);
    let steps = drafts["steps"].as_array().unwrap();
    let tag = |e: &Value, name: &str| e["tags"].as_array().unwrap().iter().any(|t| t[0] == name);
    // Zap: the request carries `binst-ref` (the name `check_zap` reads) and
    // both request and receipt name the recipient in `p`.
    for kind in [9734, 9735] {
        let e = steps.iter().find(|e| e["kind"] == kind).unwrap();
        assert!(tag(e, "p"), "kind {kind} has no p tag");
    }
    assert!(tag(steps.iter().find(|e| e["kind"] == 9734).unwrap(), "binst-ref"));
    // Votes point at the event of the step their template names as the proposal.
    for process in &ex.processes {
        for (i, s) in process.steps.iter().enumerate().filter(|(_, s)| s.step == "nostr.threshold-sign@1") {
            let proposal = s.params["proposal_step"].as_u64().unwrap();
            let want = format!("{{{{event_id:{}:{proposal}}}}}", process.name);
            let votes: Vec<_> = steps.iter().filter(|e| e["process"] == process.name.as_str() && e["step"] == i).collect();
            assert_eq!(votes.len(), 2);
            assert!(votes.iter().all(|v| v["kind"] == 7 && v["tags"].as_array().unwrap().iter().any(|t| t[0] == "e" && t[1] == want.as_str())));
        }
    }
    // The grant's ecash HTLC is locked to the grantee, and the hold invoice
    // outlasts the escrow (Mutinynet: 30-second blocks).
    let grant = ex.processes.iter().find(|p| p.name == "example-grant-escrow").unwrap();
    assert!(grant.steps[1].params["pubkeys"].as_array().is_some_and(|a| !a.is_empty()));
    assert!(grant.steps[0].params["cltv_expiry"].as_u64().unwrap() >= 2000);
}
