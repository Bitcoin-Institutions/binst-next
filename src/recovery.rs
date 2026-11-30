//! One-time reveal keys, kept until the user forgets them.
//!
//! Each inscription locks its commit output to a fresh key that only this
//! browser holds (see `reveal.rs`). If the reveal never confirms, importing the
//! saved `rawtr(...)` descriptor into Bitcoin Core or Sparrow spends that
//! output back. The key controls only the commit output (the reveal fee plus
//! 546 sats), never the user's wallet. It sits in localStorage unencrypted:
//! there is nothing to encrypt it with that this page would not also hold.
//! A record is pruned on its own once its reveal confirms, and the descriptor
//! is never written into the page's DOM: copying reads it from storage.

use serde::{Deserialize, Serialize};

use crate::storage::get_local_storage;

const KEY: &str = "binst_next:v1:recovery";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// Planned commit txid (it does not change when the wallet signs).
    pub commit_txid: String,
    /// Empty until the reveal was broadcast.
    pub reveal_txid: String,
    /// The fully signed reveal (hex), once both sides signed it: broadcast it
    /// again if the first attempt failed after the commit went out.
    #[serde(default)]
    pub reveal_hex: String,
    /// `rawtr(<WIF>)#checksum`.
    pub descriptor: String,
    /// The commit output's address, to see what reached the chain.
    #[serde(default)]
    pub commit_address: String,
    pub label: String,
    pub created_ms: u64,
}

pub fn list() -> Vec<Record> {
    get_local_storage()
        .and_then(|s| s.get_item(KEY).ok().flatten())
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn write(records: &[Record]) -> bool {
    match (get_local_storage(), serde_json::to_string(records)) {
        (Some(storage), Ok(json)) => storage.set_item(KEY, &json).is_ok(),
        _ => false,
    }
}

/// Save a record and read it back. False when the browser did not keep it.
#[must_use]
pub fn remember(record: Record) -> bool {
    let mut all = list();
    all.retain(|r| r.commit_txid != record.commit_txid);
    let wanted = record.clone();
    all.push(record);
    write(&all) && list().iter().any(|r| *r == wanted)
}

pub fn signed_reveal(commit_txid: &str, reveal_hex: &str) {
    let mut all = list();
    for r in all.iter_mut().filter(|r| r.commit_txid == commit_txid) {
        r.reveal_hex = reveal_hex.to_string();
    }
    write(&all);
}

pub fn revealed(commit_txid: &str, reveal_txid: &str) {
    let mut all = list();
    for r in all.iter_mut().filter(|r| r.commit_txid == commit_txid) {
        r.reveal_txid = reveal_txid.to_string();
    }
    write(&all);
}

pub fn forget(commit_txid: &str) {
    let mut all = list();
    all.retain(|r| r.commit_txid != commit_txid);
    write(&all);
}

/// Where a kept record stands on chain (checked when Settings opens).
#[derive(Clone, Debug, PartialEq)]
pub enum ChainStatus {
    /// Nothing pays the commit address yet.
    CommitNotSeen,
    /// The planned commit is in the mempool or a block.
    CommitSeen { confirmed: bool },
    /// A different transaction pays the commit address: the commit was
    /// replaced (fee-bumped), so the saved reveal no longer fits it.
    Replaced(String),
}

/// Classify esplora's `/address/{commit_address}/txs` answer.
pub fn classify_commit(planned: &str, commit_address: &str, txs: &serde_json::Value) -> ChainStatus {
    let funding = txs.as_array().into_iter().flatten().find(|tx| {
        tx["vout"].as_array().into_iter().flatten().any(|o| o["scriptpubkey_address"].as_str() == Some(commit_address))
    });
    match funding {
        None => ChainStatus::CommitNotSeen,
        Some(tx) if tx["txid"].as_str() == Some(planned) => ChainStatus::CommitSeen {
            confirmed: tx["status"]["confirmed"].as_bool().unwrap_or(false),
        },
        Some(tx) => ChainStatus::Replaced(tx["txid"].as_str().unwrap_or("").to_string()),
    }
}

/// Drop records whose reveal confirmed, and report the others' chain status.
pub async fn check_all() {
    use crate::fetch::fetch_text;
    let base = crate::settings::esplora_base();
    for r in list() {
        if !r.reveal_txid.is_empty() {
            let body = fetch_text(&format!("{base}/tx/{}/status", r.reveal_txid)).await.unwrap_or_default();
            let confirmed = serde_json::from_str::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| v["confirmed"].as_bool())
                .unwrap_or(false);
            if confirmed {
                forget(&r.commit_txid);
                crate::store::dispatch(crate::state::Msg::RecoveryPruned(r.commit_txid.clone()));
                continue;
            }
        }
        if r.commit_address.is_empty() {
            continue;
        }
        let Ok(body) = fetch_text(&format!("{base}/address/{}/txs", r.commit_address)).await else { continue };
        let Ok(txs) = serde_json::from_str::<serde_json::Value>(&body) else { continue };
        let status = classify_commit(&r.commit_txid, &r.commit_address, &txs);
        crate::store::dispatch(crate::state::Msg::RecoveryChain(r.commit_txid.clone(), status));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLANNED: &str = "aa00000000000000000000000000000000000000000000000000000000000000";
    const ADDR: &str = "tb1pcommit";

    #[test]
    fn commit_status_from_address_history() {
        let none = serde_json::json!([]);
        assert_eq!(classify_commit(PLANNED, ADDR, &none), ChainStatus::CommitNotSeen);
        let seen = serde_json::json!([{ "txid": PLANNED, "status": { "confirmed": true },
            "vout": [{ "scriptpubkey_address": ADDR, "value": 1000 }, { "scriptpubkey_address": "tb1pchange" }] }]);
        assert_eq!(classify_commit(PLANNED, ADDR, &seen), ChainStatus::CommitSeen { confirmed: true });
        // The reveal spends the commit output: it lists the address only in vin.
        let bumped = serde_json::json!([
            { "txid": "cc", "vin": [{ "prevout": { "scriptpubkey_address": ADDR } }], "vout": [{ "scriptpubkey_address": "tb1pme" }] },
            { "txid": "bb", "status": { "confirmed": false }, "vout": [{ "scriptpubkey_address": ADDR }] }
        ]);
        assert_eq!(classify_commit(PLANNED, ADDR, &bumped), ChainStatus::Replaced("bb".into()));
    }
}
