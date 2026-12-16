//! The side panel: details of the selected node with its actions in place,
//! and the define-process form.

use crate::model::{short, Definition, Instance, NodeRef, Provenance, Step, Tree};
use crate::render::common::{btc_address_url, btc_tx_url, citrea_address_url, copyable, esc, ext_link, txid_of};
use crate::state::{AppState, Busy, DefineDraft};

const ACTIONS: [(&str, &str); 4] =
    [("approval", "Approval"), ("signature", "Signature"), ("payment", "Payment"), ("verification", "Verification")];

fn panel(kicker: &str, title: &str, body: &str) -> String {
    format!(
        r#"<div class="sheet-panel" role="complementary" aria-label="{kicker}"><header class="sheet-head"><div><p class="kicker">{kicker}</p><h2>{}</h2></div><button class="icon-btn" data-act="close-detail" aria-label="Close panel">×</button></header><div class="sheet-body">{body}</div></div>"#,
        esc(title)
    )
}

fn fact(label: &str, value_html: &str) -> String {
    format!(r#"<div class="fact"><dt>{label}</dt><dd>{value_html}</dd></div>"#)
}

fn needs(layer: &str, text: &str) -> String {
    format!(r#"<p class="needs"><span class="needs-chip needs-chip--{layer}">{}</span>{text}</p>"#, if layer == "btc" { "₿ Bitcoin wallet" } else { "⬡ Citrea wallet" })
}

pub fn detail(state: &AppState, node: &NodeRef) -> String {
    match node {
        NodeRef::Institution(id) => state.tree(id).map(|tree| institution(state, tree)).unwrap_or_default(),
        NodeRef::Definition { institution, id } => state
            .tree(institution)
            .and_then(|tree| tree.definition(id).map(|def| definition(state, tree, def)))
            .unwrap_or_default(),
        NodeRef::Instance { institution, address } => state
            .tree(institution)
            .and_then(|tree| tree.instance(address).map(|(def, inst)| instance(state, tree, def, inst)))
            .unwrap_or_default(),
    }
}

fn institution(state: &AppState, tree: &Tree) -> String {
    let inst = &tree.institution;
    let mut body = String::new();
    if !inst.description.is_empty() {
        body.push_str(&format!(r#"<p class="lede">{}</p>"#, esc(&inst.description)));
    }
    body.push_str(r#"<dl class="facts">"#);
    body.push_str(&fact(
        "Inscription",
        &format!("{} {}", copyable(&inst.id, &short(&inst.id)), ext_link(&btc_tx_url(txid_of(&inst.id)), "Reveal transaction")),
    ));
    if !inst.holder.is_empty() {
        body.push_str(&fact(
            "Held by",
            &format!("{} {}", copyable(&inst.holder, &short(&inst.holder)), ext_link(&btc_address_url(&inst.holder), "Address")),
        ));
    }
    if !inst.admin.is_empty() {
        body.push_str(&fact("Admin key (declared)", &copyable(&inst.admin, &short(&inst.admin))));
    }
    if inst.website.starts_with("https://") {
        body.push_str(&fact("Website", &ext_link(&esc(&inst.website), &inst.website)));
    }
    body.push_str("</dl>");
    if !inst.pending {
        body.push_str(&format!(
            r##"<div class="actions"><a class="btn" href="#/i/{}/members">Members and roles</a></div>"##,
            esc(&inst.id)
        ));
    }
    body.push_str(r#"<p class="explain">Whoever holds this inscription controls the institution. A process definition is its child: the child's reveal must spend the institution's sat, and the indexer checks that.</p>"#);

    let inst_id = esc(&inst.id);
    if inst.pending {
        body.push_str(r#"<p class="needs">This institution is still in the mempool. You can define processes once it has one confirmation.</p>"#);
    } else if state.holds(tree) {
        body.push_str(&format!(
            r#"<div class="actions"><button class="btn primary" data-act="define-open" data-inst="{inst_id}">Define a process</button></div>"#
        ));
        body.push_str(&needs("btc", "Two signatures: the commit, then the institution's input in the reveal."));
    } else if state.btc.is_some() {
        body.push_str(&format!(
            r#"<div class="actions"><button class="btn" disabled>Define a process</button></div>{}"#,
            needs("btc", &format!("Only the holder can define processes. Your wallet is not {}.", esc(&short(&inst.holder))))
        ));
    } else {
        body.push_str(&format!(
            r#"<div class="actions"><button class="btn" data-act="connect" data-layer="btc">Connect Bitcoin wallet</button></div>{}"#,
            needs("btc", "Connect the wallet that holds this institution to define processes.")
        ));
    }
    panel("Institution", &inst.name, &body)
}

fn step_list(def: &Definition, instance: Option<&Instance>) -> String {
    let mut out = String::from(r#"<ol class="steps">"#);
    for (index, step) in def.steps.iter().enumerate() {
        let (class, status) = match instance {
            Some(i) if i.completed || (index as u32) < i.current_step => ("is-done", "Done"),
            Some(i) if index as u32 == i.current_step => ("is-current", "Next"),
            Some(_) => ("", "Waiting"),
            None => ("", ""),
        };
        out.push_str(&format!(
            r#"<li class="step {class}"><span class="step-n">{}</span><span class="step-name">{}</span><span class="chip">{}</span>{}</li>"#,
            index + 1,
            esc(&step.name),
            esc(step.l2_action()),
            if status.is_empty() { String::new() } else { format!(r#"<span class="step-status">{status}</span>"#) }
        ));
    }
    out.push_str("</ol>");
    out
}

fn definition(state: &AppState, tree: &Tree, def: &Definition) -> String {
    let mut body = String::new();
    if !def.description.is_empty() {
        body.push_str(&format!(r#"<p class="lede">{}</p>"#, esc(&def.description)));
    }
    body.push_str(&step_list(def, None));
    body.push_str(r#"<dl class="facts">"#);
    body.push_str(&fact(
        "Inscription",
        &format!("{} {}", copyable(&def.id, &short(&def.id)), ext_link(&btc_tx_url(txid_of(&def.id)), "Reveal transaction")),
    ));
    body.push_str(&fact(
        "Provenance",
        match def.provenance {
            Provenance::Verified => r#"<span class="badge badge-live">✓ Verified child</span> its reveal spent the institution's sat"#,
            Provenance::Declared => r#"<span class="badge badge-warn">⚠ Declared, unverified</span> its body names this institution, but its reveal did not spend the institution's sat"#,
            Provenance::Pending => r#"<span class="badge badge-pending">Pending</span> broadcast from this browser, not indexed yet"#,
        },
    ));
    body.push_str(&fact("Instances", &def.instances.len().to_string()));
    body.push_str("</dl>");

    let (inst_id, def_id) = (esc(&tree.institution.id), esc(&def.id));
    if def.provenance == Provenance::Pending {
        body.push_str(r#"<p class="needs">Instances can be started once this definition confirms and the indexer lists it.</p>"#);
    } else {
        let busy = matches!(&state.busy, Some(Busy::StartingInstance(id)) if *id == def.id);
        body.push_str(&format!(
            r#"<div class="actions"><button class="btn primary" data-act="start-instance" data-inst="{inst_id}" data-id="{def_id}"{}>{}</button></div>"#,
            if busy || state.busy.is_some() { " disabled" } else { "" },
            if busy { "Waiting for your wallet…" } else { "Start an instance" }
        ));
        body.push_str(&needs("evm", "One transaction on Citrea testnet."));
        body.push_str(r#"<p class="explain">On this pilot factory anyone can start an instance. Requiring the institution's Bitcoin key is in the Lab.</p>"#);
    }
    panel("Process definition", &def.name, &body)
}

fn instance(state: &AppState, tree: &Tree, def: &Definition, inst: &Instance) -> String {
    let mut body = format!(
        r#"<p class="lede">{}</p>"#,
        if inst.completed {
            "Every step is done.".to_string()
        } else {
            format!("Step {} of {} is next.", inst.current_step + 1, inst.total_steps.max(1))
        }
    );
    body.push_str(&step_list(def, Some(inst)));
    body.push_str(r#"<dl class="facts">"#);
    body.push_str(&fact(
        "Contract",
        &format!("{} {}", copyable(&inst.address, &short(&inst.address)), ext_link(&citrea_address_url(&inst.address), "Citrea explorer")),
    ));
    if !inst.creator.is_empty() {
        body.push_str(&fact("Started by", &copyable(&inst.creator, &short(&inst.creator))));
    }
    body.push_str(&fact("Definition", &esc(&def.name)));
    body.push_str(&fact(
        "Share",
        &copyable(&format!("#/x/{}", inst.address), "Link to this instance"),
    ));
    body.push_str("</dl>");
    body.push_str(&evidence_section(state, def, inst));

    if !inst.completed {
        let busy = matches!(&state.busy, Some(Busy::ExecutingStep(a)) if *a == inst.address);
        let next = def.steps.get(inst.current_step as usize).map(|s| s.name.as_str()).unwrap_or("next step");
        if let Some(step) = def.steps.get(inst.current_step as usize).filter(|s| !s.kind.is_empty()) {
            body.push_str(&evidence_input(step, inst));
        }
        body.push_str(&format!(
            r#"<div class="actions"><button class="btn primary" data-act="execute-step" data-inst="{}" data-def="{}" data-id="{}"{}>{}</button></div>"#,
            esc(&tree.institution.id),
            esc(&def.id),
            esc(&inst.address),
            if busy || state.busy.is_some() { " disabled" } else { "" },
            if busy { "Waiting for your wallet and the chain…".to_string() } else { format!("Execute “{}”", esc(next)) }
        ));
        body.push_str(&needs("evm", "One transaction on Citrea testnet."));
        body.push_str(r#"<p class="explain">On this pilot factory anyone can execute a step.</p>"#);
    }
    panel("Instance", &def.name, &body)
}

/// What each executed step recorded on Citrea, with this browser's check.
fn evidence_section(state: &AppState, def: &Definition, inst: &Instance) -> String {
    use crate::evidence::{parse_step_data, verify_step, Verdict};
    use crate::model::Load;
    let body = match state.records.get(&inst.address) {
        None | Some(Load::Idle) | Some(Load::Loading) => r#"<p class="progress"><i class="spinner"></i>Reading the step records on Citrea…</p>"#.to_string(),
        Some(Load::Failed(e)) => format!(r#"<p class="form-error">{}: {}</p>"#, esc(&e.what), esc(&e.why)),
        Some(Load::Ready(records)) => {
            let mut out = String::new();
            for (index, record) in records.iter().enumerate().filter(|(_, r)| r.status != 0) {
                let step = def.steps.get(index).cloned().unwrap_or_default();
                let status = if record.status == 2 { "Rejected" } else { "Completed" };
                let (badge, text) = match parse_step_data(&record.data) {
                    None if record.data.is_empty() => ("badge-muted", "No evidence recorded (a plain step).".to_string()),
                    None => ("badge-muted", "Free-text data, not catalog evidence.".to_string()),
                    Some((kind, _)) if kind != step.kind => {
                        ("badge-warn", format!("Recorded as {kind}, but the definition says {}.", if step.kind.is_empty() { "a plain step" } else { &step.kind }))
                    }
                    Some((_, e)) => match verify_step(&step, &e, &inst.address, index as u32) {
                        Ok(Verdict::Verified(t)) => ("badge-live", format!("✓ {t}")),
                        Ok(Verdict::Unchecked(t)) => ("badge-pending", t),
                        Err(why) => ("badge-warn", format!("✗ {why}")),
                    },
                };
                let raw = if record.data.is_empty() {
                    String::new()
                } else {
                    format!(r#"<details><summary>Recorded data</summary><pre class="mono">{}</pre></details>"#, esc(&record.data))
                };
                out.push_str(&format!(
                    r#"<li class="evidence"><div><strong>{}. {}</strong> <span class="badge {badge}">{status}</span> <span class="muted mono">{}</span></div><p>{}</p>{raw}</li>"#,
                    index + 1,
                    esc(&step.name),
                    esc(&short(&record.actor)),
                    esc(&text),
                ));
            }
            if out.is_empty() { r#"<p class="sub">No step has been executed yet.</p>"#.to_string() } else { format!(r#"<ul class="evidence-list">{out}</ul>"#) }
        }
    };
    format!(r#"<h3 class="card-title">Evidence</h3>{body}<p class="explain">Checked in this browser from what Citrea recorded. The open pilot contract accepts any data, so a failed check means the step was recorded with bad evidence.</p>"#)
}

/// The evidence box for a catalog step about to be executed.
fn evidence_input(step: &Step, inst: &Instance) -> String {
    let Some(ty) = crate::steps::catalog().get(&step.kind) else { return String::new() };
    let reference = crate::steps::binst_ref(crate::steps::CITREA_TESTNET, &inst.address, inst.current_step, None);
    let reference = crate::evidence::hex(&reference);
    let fields = if ty.evidence.is_empty() { "none".to_string() } else { ty.evidence.join(", ") };
    format!(
        r#"<div class="field evidence-input"><span>Evidence for “{}” <code>{}</code> <span class="badge {}">{}</span></span><textarea id="x-evidence" rows="5" spellcheck="false" placeholder='{{"{}": "…"}}'></textarea><p class="explain">JSON with: {}. A payment to this step commits to <code>binst_ref</code> {} (without a payer). The checks this browser can run happen before anything is sent.</p></div>"#,
        esc(&step.name),
        esc(&ty.id),
        verify_badge_class(ty.verify),
        ty.verify.label(),
        esc(ty.evidence.first().map(String::as_str).unwrap_or("evidence")),
        esc(&fields),
        copyable(&reference, &short(&reference)),
    )
}

/// The `<option>`s of a step's type picker: the four plain v0 actions, then
/// the catalog grouped by family.
fn step_type_options(step: &Step) -> String {
    let current = if step.kind.is_empty() { step.action.as_str() } else { step.kind.as_str() };
    let option = |value: &str, label: &str| {
        format!(r#"<option value="{}"{}>{}</option>"#, esc(value), if value == current { " selected" } else { "" }, esc(label))
    };
    let mut out = String::from(r#"<optgroup label="Plain step">"#);
    for (value, label) in ACTIONS {
        out.push_str(&option(value, label));
    }
    out.push_str("</optgroup>");
    let catalog = crate::steps::catalog();
    for (family, label) in FAMILY_LABELS {
        out.push_str(&format!(r#"<optgroup label="{label}">"#));
        for ty in catalog.family(family) {
            out.push_str(&option(&ty.id, &ty.title));
        }
        out.push_str("</optgroup>");
    }
    out
}

pub(crate) const FAMILY_LABELS: [(&str, &str); 5] =
    [("ln", "Lightning"), ("cashu", "Cashu ecash"), ("fedimint", "Fedimint ecash"), ("btc", "On-chain BTC"), ("nostr", "Nostr")];

/// The params and role of a catalog step, under its row.
fn step_extra(index: usize, step: &Step, disabled: &str) -> String {
    let Some(ty) = crate::steps::catalog().get(&step.kind) else { return String::new() };
    let mut fields = format!(
        r#"<label class="param"><span>role <em>optional</em></span><input class="d-step-role" data-step="{index}" type="text" maxlength="64" placeholder="e.g. example-treasurer" value="{}"{disabled}></label>"#,
        esc(&step.role)
    );
    for p in &ty.params {
        let value = match step.params.get(&p.name) {
            Some(serde_json::Value::String(v)) => v.clone(),
            Some(serde_json::Value::Array(list)) => {
                list.iter().map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).collect::<Vec<_>>().join(", ")
            }
            Some(other) => other.to_string(),
            None => String::new(),
        };
        fields.push_str(&format!(
            r#"<label class="param"><span>{}{}</span><input class="d-param" data-step="{index}" data-name="{}" data-kind="{}" type="text" placeholder="{}" value="{}"{disabled}></label>"#,
            esc(&p.name),
            if p.required { "" } else { " <em>optional</em>" },
            esc(&p.name),
            esc(&p.kind),
            esc(&param_hint(&p.kind)),
            esc(&value),
        ));
    }
    format!(
        r#"<div class="step-extra"><p class="step-meta">{} <span class="badge {}">{}</span> <span class="step-trust">Trust: {}</span></p><div class="params">{fields}</div></div>"#,
        esc(&ty.id),
        verify_badge_class(ty.verify),
        ty.verify.label(),
        esc(&ty.trust),
    )
}

pub(crate) fn verify_badge_class(v: crate::steps::Verify) -> &'static str {
    match v {
        crate::steps::Verify::C => "badge-live",
        crate::steps::Verify::A => "badge-pending",
        crate::steps::Verify::X => "badge-warn",
    }
}

fn param_hint(kind: &str) -> String {
    match kind {
        "msat" => "millisatoshis".into(),
        "sat" => "satoshis".into(),
        "u64" => "number".into(),
        "hex" => "hex".into(),
        "hex32" => "32-byte hex".into(),
        "xonly" => "x-only key, 64 hex".into(),
        "pubkey" => "compressed key, 66 hex".into(),
        "pubkey_list" | "string_list" => "comma-separated".into(),
        "slug" => "lowercase-slug".into(),
        "url" => "https://…".into(),
        k => k.strip_prefix("enum:").map(|o| o.replace('|', " / ")).unwrap_or_default(),
    }
}

/// Payment-recipe presets: each adds a step pre-set to one catalog type, with
/// its role and a default name. The holder then fills the type's params as usual.
fn payment_presets(disabled: &str) -> String {
    let mut buttons = String::new();
    for recipe in crate::recipes::book().recipes {
        buttons.push_str(&format!(
            r#"<button class="btn small" data-act="define-add-recipe" data-slug="{}"{disabled}>+ {}</button>"#,
            esc(&recipe.slug),
            esc(&recipe.title),
        ));
    }
    format!(r#"<div class="presets"><span class="presets-label">Payment presets</span>{buttons}</div>"#)
}

/// The define-process form. Inputs are read when a button is pressed, so
/// typing never re-renders the form.
pub fn define_form(state: &AppState, draft: &DefineDraft) -> String {
    let name = state.tree(&draft.institution).map(|t| t.institution.name.clone()).unwrap_or_default();
    let disabled = if draft.busy { " disabled" } else { "" };
    let mut steps = String::new();
    for (index, step) in draft.steps.iter().enumerate() {
        steps.push_str(&format!(
            r#"<div class="step-row"><span class="step-n">{n}</span><input class="d-step-name" type="text" maxlength="60" placeholder="Step name" aria-label="Step {n} name" value="{}"{disabled}><select class="d-step-action" aria-label="Step {n} type"{disabled}>{}</select><button class="icon-btn" data-act="define-remove" data-index="{index}" aria-label="Remove step {n}"{}>×</button></div>{}"#,
            esc(&step.name),
            step_type_options(step),
            if draft.busy || draft.steps.len() == 1 { " disabled" } else { "" },
            step_extra(index, step, disabled),
            n = index + 1,
        ));
    }
    let error = draft.error.as_ref().map(|e| format!(r#"<p class="form-error" role="alert">{}</p>"#, esc(e))).unwrap_or_default();
    let progress = if draft.busy { format!(r#"<p class="progress" role="status"><i class="spinner"></i>{}</p>"#, esc(&draft.progress)) } else { String::new() };
    let fee = if state.create.fee_rate > 0 { format!("{} sat/vB", state.create.fee_rate) } else { "estimating…".to_string() };
    let presets = payment_presets(disabled);
    let body = format!(
        r#"<p class="lede">A process definition is inscribed as a child of <strong>{}</strong>.</p>
<label class="field"><span>Name</span><input id="d-name" type="text" maxlength="80" placeholder="e.g. Member onboarding" value="{}"{disabled}></label>
<label class="field"><span>Description <em>optional</em></span><textarea id="d-desc" rows="2" maxlength="280"{disabled}>{}</textarea></label>
<div class="field"><span>Steps, in order</span>{steps}<button class="btn small" data-act="define-add"{disabled}>+ Add step</button>{presets}</div>
{error}{progress}
<div class="actions"><button class="btn primary" data-act="define-submit"{disabled}>Inscribe definition</button><button class="btn" data-act="define-close"{disabled}>Cancel</button></div>
{}<p class="explain">Fee rate {fee}. The institution's UTXO is spent in the reveal and returned to your address, which is what makes this a verified child.</p>"#,
        esc(&name),
        esc(&draft.name),
        esc(&draft.description),
        needs("btc", "Two signatures: the commit, then the institution's input in the reveal."),
    );
    panel("New process definition", "Define a process", &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Institution, Load, Source, Stage, Step};
    use crate::state::{BtcSession, EvmSession};

    const ID: &str = "46f5557a10e7a75ee0b03abea6c0ecaf9f74ce7ec7d3353359744cc518ca5226i0";
    const DEF: &str = "505eb39ed86053d5568a23bd128cd153142a21de02326e15354cb70059901e40i0";
    const ADDR: &str = "0x00000000000000000000000000000000000000a1";

    fn state() -> AppState {
        let mut s = AppState::new(ID);
        s.trees.insert(
            ID.into(),
            Load::Ready(Tree {
                institution: Institution {
                    id: ID.into(), name: "Acme".into(), description: "<i>x</i>".into(), website: "javascript:alert(1)".into(),
                    admin: "ab".repeat(32), holder: "tb1pholder".into(), pending: false, height: 0,
                },
                definitions: vec![Definition {
                    id: DEF.into(), name: "KYC".into(), description: String::new(),
                    steps: vec![
                        Step::plain("Review", "approval"),
                        Step::plain("Sign", "signature"),
                    ],
                    provenance: Provenance::Verified,
                    instances: vec![Instance { address: ADDR.into(), creator: String::new(), current_step: 1, total_steps: 2, completed: false }],
                    instances_stage: Stage::Ready,
                }],
                definitions_stage: Stage::Ready,
                source: Source::Live,
                notes: vec![],
            }),
        );
        s
    }

    #[test]
    fn institution_panel_escapes_and_drops_unsafe_links() {
        let html = detail(&state(), &NodeRef::Institution(ID.into()));
        assert!(html.contains("&lt;i&gt;x&lt;/i&gt;"));
        assert!(!html.contains("javascript:"));
    }

    #[test]
    fn define_is_offered_only_to_the_holder() {
        let mut s = state();
        let node = NodeRef::Institution(ID.into());
        assert!(detail(&s, &node).contains(r#"data-act="connect" data-layer="btc""#));
        s.btc = Some(BtcSession { address: "tb1pother".into(), ..BtcSession::default() });
        let html = detail(&s, &node);
        assert!(html.contains("Only the holder"));
        assert!(!html.contains(r#"data-act="define-open""#));
        s.btc = Some(BtcSession { address: "tb1pholder".into(), ..BtcSession::default() });
        assert!(detail(&s, &node).contains(r#"data-act="define-open""#));
    }

    #[test]
    fn instance_panel_marks_steps_and_offers_the_next_one() {
        let mut s = state();
        s.evm = Some(EvmSession { address: "0x1".into(), network: "citrea-testnet".into(), ..EvmSession::default() });
        let html = detail(&s, &NodeRef::Instance { institution: ID.into(), address: ADDR.into() });
        assert!(html.contains("is-done"));
        assert!(html.contains("is-current"));
        assert!(html.contains("Execute “Sign”"));
        assert!(html.contains(r#"data-act="execute-step""#));
    }

    #[test]
    fn busy_disables_the_action_and_says_why() {
        let mut s = state();
        s.busy = Some(Busy::ExecutingStep(ADDR.into()));
        let html = detail(&s, &NodeRef::Instance { institution: ID.into(), address: ADDR.into() });
        assert!(html.contains("disabled"));
        assert!(html.contains("Waiting for your wallet"));
    }

    #[test]
    fn define_form_keeps_typed_values_and_locks_while_busy() {
        let s = state();
        let mut draft = DefineDraft {
            institution: ID.into(),
            name: "On\"boarding".into(),
            steps: vec![Step::plain("A", "payment")],
            ..DefineDraft::default()
        };
        let html = define_form(&s, &draft);
        assert!(html.contains(r#"value="On&quot;boarding""#));
        assert!(html.contains(r#"<option value="payment" selected>"#));
        draft.busy = true;
        draft.progress = "Signing".into();
        let html = define_form(&s, &draft);
        assert!(html.contains("spinner"));
        assert!(html.contains(r#"data-act="define-submit" disabled"#));
    }

    #[test]
    fn define_form_shows_a_catalog_step_with_its_params() {
        let s = state();
        let mut step = Step::plain("example-dues-zap", "payment");
        step.kind = "nostr.zap@1".into();
        step.params.insert("amount_msat".into(), serde_json::json!(21000));
        let draft = DefineDraft { institution: ID.into(), steps: vec![step], ..DefineDraft::default() };
        let html = define_form(&s, &draft);
        assert!(html.contains(r#"<option value="nostr.zap@1" selected>"#));
        assert!(html.contains(r#"<optgroup label="Cashu ecash">"#));
        assert!(html.contains(r#"data-name="amount_msat" data-kind="msat""#));
        assert!(html.contains(r#"value="21000""#));
        assert!(html.contains(r#"data-name="zapper_pubkey""#));
        assert!(html.contains("Contract-verifiable"));
        assert!(html.contains("d-step-role"));
    }

    #[test]
    fn define_form_offers_payment_recipe_presets() {
        let s = state();
        let draft = DefineDraft { institution: ID.into(), steps: vec![Step::plain("", "approval")], ..DefineDraft::default() };
        let html = define_form(&s, &draft);
        assert!(html.contains("Payment presets"));
        for slug in ["pay-dues-wos", "pay-dues-cashu", "pay-dues-fedimint"] {
            assert!(html.contains(&format!(r#"data-act="define-add-recipe" data-slug="{slug}""#)), "missing preset {slug}");
        }
    }

    #[test]
    fn instance_panel_checks_recorded_evidence_and_asks_for_the_next() {
        use crate::model::{Load, StepRecord};
        let mut s = state();
        let hash = "66687aadf862bd776c8fc18b8e9f8e20089714856ee233b3902a591d0d5f2925";
        if let Some(Load::Ready(tree)) = s.trees.get_mut(ID) {
            let def = &mut tree.definitions[0];
            let mut reveal = Step::plain("example-grant-release", "signature");
            reveal.kind = "ln.preimage-reveal@1".into();
            reveal.params.insert("payment_hash".into(), serde_json::json!(hash));
            def.steps = vec![reveal.clone(), reveal.clone(), reveal];
            def.instances[0].total_steps = 3;
            def.instances[0].current_step = 2;
        }
        let good = crate::evidence::step_data("ln.preimage-reveal@1", &serde_json::json!({ "preimage": "00".repeat(32) }));
        let bad = crate::evidence::step_data("ln.preimage-reveal@1", &serde_json::json!({ "preimage": "01".repeat(32) }));
        let rec = |data: String, status| StepRecord { status, actor: ADDR.into(), data, timestamp: 1 };
        s.records.insert(ADDR.into(), Load::Ready(vec![rec(good, 1), rec(bad, 1), rec(String::new(), 0)]));
        let html = detail(&s, &NodeRef::Instance { institution: ID.into(), address: ADDR.into() });
        assert!(html.contains("✓ The preimage hashes"));
        assert!(html.contains("✗ the preimage does not hash"));
        assert!(html.contains(r#"id="x-evidence""#));
        assert!(html.contains("ln.preimage-reveal@1"));
    }

}
