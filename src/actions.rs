//! Things that sign or broadcast: inscribing on testnet4, transactions on
//! Citrea testnet, and following them until they settle.

use binst_decoder::vault::wasm::derive_admin_vault_address;
use binst_inscription::{BinstEntity, InstitutionBody, ProcessTemplateBody, StepDef};

use crate::citrea;
use crate::connect::friendly;
use crate::fetch::{fetch_json, fetch_text, sleep_ms};
use crate::inscribe::{fetch_inscription_sat_utxo, inscribe_serverless};
use crate::model::Step;
use crate::state::{LocalDefinition, LocalInstitution, Msg, OpStage};
use crate::store::dispatch;
use crate::wallet::get_connected_pubkey;

/// Used when the fee estimate cannot be fetched.
const FALLBACK_FEE_RATE: u64 = 2;

pub async fn fetch_fee_rate() {
    let base = crate::settings::esplora_base();
    // mempool's endpoint first; plain esplora only has /fee-estimates.
    let mempool = fetch_json(&format!("{base}/v1/fees/recommended"))
        .await
        .ok()
        .and_then(|v| v.get("halfHourFee").and_then(|f| f.as_u64()));
    let rate = match mempool {
        Some(rate) => Some(rate),
        None => fetch_json(&format!("{base}/fee-estimates"))
            .await
            .ok()
            .and_then(|v| v.get("3").and_then(|f| f.as_f64()))
            .map(|f| f.ceil().max(1.0) as u64),
    };
    dispatch(Msg::FeeRate(rate.unwrap_or(FALLBACK_FEE_RATE)));
}

// ── Bitcoin: institution ─────────────────────────────────────────

pub async fn inscribe_institution(name: String, description: String, website: String, fee_rate: u64) {
    let admin = get_connected_pubkey();
    if admin.starts_with('<') {
        dispatch(Msg::CreateFailed("Connect a Bitcoin wallet first.".to_string()));
        return;
    }
    // The vault address is a declaration in the body; the sat itself stays at
    // the wallet address so indexers can list it there.
    let vault = derive_admin_vault_address(&admin, true).ok().filter(|s| !s.is_empty());
    let entity = BinstEntity::Institution(InstitutionBody {
        v: 0,
        name: name.clone(),
        admin: admin.clone(),
        citrea_contract: None,
        membership_rune: None,
        description: (!description.is_empty()).then(|| description.clone()),
        website: (!website.is_empty()).then(|| website.clone()),
        vault,
    });
    dispatch(Msg::CreateProgress("Waiting for your wallet to sign the commit. The page signs the reveal with a one-time key.".to_string()));
    match inscribe_serverless((&entity).into(), fee_rate, None, None).await {
        Ok(result) => dispatch(Msg::CreateDone(LocalInstitution {
            id: result.inscription_id,
            reveal_txid: result.reveal_txid,
            name,
            description,
            website,
            admin,
            holder: crate::session::l1_address(),
        })),
        Err(why) => dispatch(Msg::CreateFailed(friendly(&why))),
    }
}

// ── Bitcoin: process definition ──────────────────────────────────

pub async fn inscribe_definition(institution: String, name: String, description: String, steps: Vec<Step>, fee_rate: u64) {
    // Refuse before any wallet prompt; the form checks this too.
    if let Some(s) = steps.iter().find(|s| !s.kind.is_empty() && s.role.trim().is_empty()) {
        dispatch(Msg::DefineFailed(missing_role(s)));
        return;
    }
    // Provenance needs the institution's sat spent in the child's reveal, so
    // without that UTXO nothing is inscribed.
    let parent_utxo = match fetch_inscription_sat_utxo(&institution).await {
        Ok(utxo) => utxo,
        Err(why) => {
            dispatch(Msg::DefineFailed(format!("Could not locate the institution's UTXO: {why}")));
            return;
        }
    };
    // Any catalog step makes this a v1 template (STEPS-CATALOG §4).
    let v1 = steps.iter().any(|s| !s.kind.is_empty());
    let entity = BinstEntity::ProcessTemplate(ProcessTemplateBody {
        v: if v1 { 1 } else { 0 },
        name: name.clone(),
        institution_id: institution.clone(),
        description: (!description.is_empty()).then(|| description.clone()),
        citrea_contract: None,
        steps: steps
            .iter()
            .map(|s| StepDef { name: s.name.clone(), action_type: Some(s.action.clone()) })
            .collect(),
    });
    dispatch(Msg::DefineProgress("Waiting for your wallet: sign the commit, then the institution's input in the reveal.".to_string()));
    let body = if v1 {
        match template_v1_body(&entity, &steps) {
            Ok(body) => body,
            Err(why) => {
                dispatch(Msg::DefineFailed(why));
                return;
            }
        }
    } else {
        (&entity).into()
    };
    match inscribe_serverless(body, fee_rate, Some(&institution), Some(parent_utxo)).await {
        Ok(result) => dispatch(Msg::DefineDone(LocalDefinition {
            id: result.inscription_id,
            reveal_txid: result.reveal_txid,
            institution_id: institution,
            name,
            description,
            steps,
        })),
        Err(why) => dispatch(Msg::DefineFailed(friendly(&why))),
    }
}

/// A v1 template body: the typed entity plus the pinned `catalog` and, per
/// catalog step, `step`, `role` and `params`. The schema requires a role on
/// every catalog step, so a step without one is refused here rather than
/// inscribed in a form validators reject.
pub(crate) fn template_v1_body<'a>(entity: &'a BinstEntity, steps: &[Step]) -> Result<crate::txbuilder::Body<'a>, String> {
    use serde_json::{Map, Value};
    if let Some(s) = steps.iter().find(|s| !s.kind.is_empty() && s.role.trim().is_empty()) {
        return Err(missing_role(s));
    }
    let mut top = Map::new();
    top.insert("catalog".into(), crate::steps::catalog_ref());
    let extras = steps
        .iter()
        .map(|s| {
            let mut m = Map::new();
            if !s.kind.is_empty() {
                m.insert("step".into(), Value::from(s.kind.clone()));
                m.insert("role".into(), Value::from(s.role.clone()));
                if !s.params.is_empty() {
                    m.insert("params".into(), Value::Object(s.params.clone()));
                }
            }
            m
        })
        .collect();
    Ok(crate::txbuilder::Body::Extended { entity, top, steps: extras })
}

/// Why a catalog step without a role cannot be inscribed.
pub(crate) fn missing_role(step: &Step) -> String {
    format!("{}: a catalog step needs a role, the slug of who performs it (e.g. example-treasurer).", step.name)
}

/// Follow a Bitcoin transaction until it has one confirmation.
pub async fn poll_confirmation(op: u32, txid: String) {
    let Some(window) = web_sys::window() else { return };
    let mut misses = 0;
    loop {
        sleep_ms(&window, 15_000).await;
        // mempool.space answers unknown txids with plain text, not JSON.
        let Ok(text) = fetch_text(&format!("{}/tx/{txid}/status", crate::settings::esplora_base())).await else { continue };
        let Ok(status) = serde_json::from_str::<serde_json::Value>(&text) else {
            misses += 1;
            if misses >= 8 {
                dispatch(Msg::OpUpdate { id: op, stage: OpStage::Failed("the transaction is not in the mempool".to_string()) });
                return;
            }
            continue;
        };
        if status.get("confirmed").and_then(|c| c.as_bool()) == Some(true) {
            let height = status.get("block_height").and_then(|h| h.as_u64()).unwrap_or(0) as u32;
            dispatch(Msg::OpUpdate { id: op, stage: OpStage::Confirmed(height) });
            return;
        }
    }
}

// ── Citrea: instances ────────────────────────────────────────────

pub async fn start_instance(institution: String, definition: String, steps: Vec<Step>) {
    let result = async {
        let factory = crate::storage::get_factory_address().ok_or("no factory address for this network")?;
        let names: Vec<String> = steps.iter().map(|s| s.name.clone()).collect();
        // Catalog steps put their type on L2, so the instance commits to it.
        let actions: Vec<String> = steps.iter().map(|s| s.l2_action().to_string()).collect();
        let (address, tx) = citrea::create_instance(&factory, &definition, &names, &actions).await?;
        crate::storage::save_instance_creation_tx(&address, &tx);
        Ok::<_, String>((address.to_lowercase(), tx))
    }
    .await
    .map_err(|why| friendly(&why));
    dispatch(Msg::InstanceStarted { institution, definition, result });
}

pub async fn execute_step(institution: String, definition: String, address: String, step: u32, data: String) {
    let result = async {
        let tx = citrea::execute_step(&address, step, &data).await?;
        crate::storage::save_instance_step_tx(&address, step, &tx);
        // The step counts once the chain reports it; wait for that before
        // reloading, or the tree would still show the old step.
        if let Some(window) = web_sys::window() {
            for _ in 0..20 {
                sleep_ms(&window, 1_500).await;
                let advanced = citrea::get_current_step_index(&address).await.is_ok_and(|current| current > step);
                if advanced || citrea::is_process_completed(&address).await.unwrap_or(false) {
                    break;
                }
            }
        }
        Ok::<_, String>(tx)
    }
    .await
    .map_err(|why| friendly(&why));
    dispatch(Msg::StepExecuted { institution, definition, address, result });
}

/// Read every step's record (status, actor, evidence) of an instance.
pub async fn load_records(address: String, total: u32) {
    let mut records = Vec::new();
    let mut failure = None;
    for index in 0..total {
        match citrea::get_step_record(&address, index).await {
            Ok(r) => records.push(r),
            Err(why) => {
                failure = Some(why);
                break;
            }
        }
    }
    let result = match failure {
        None => Ok(records),
        Some(why) => Err(crate::model::UserError::new("Could not read the step records", why)),
    };
    dispatch(Msg::RecordsLoaded { address, result });
}
