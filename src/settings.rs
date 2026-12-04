//! Where the page reads chain data from: the defaults, or the user's own
//! servers (their ord, their esplora/mempool, their Citrea node).
//!
//! An empty field means the default. Saved in localStorage per browser.

use serde::{Deserialize, Serialize};

use crate::storage::{get_local_storage, L2Network};
use crate::store;

const KEY: &str = "binst_next:v1:settings";

/// Public mempool.space API for testnet4.
pub const DEFAULT_ESPLORA: &str = "https://mempool.space/testnet4/api";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// The user's ord server (e.g. `http://127.0.0.1:8080`). It must run with
    /// `--index-addresses`. Empty: the UniSat indexer through `/api/indexer`.
    #[serde(default)]
    pub ord_url: String,
    /// Esplora-compatible API (a self-hosted mempool or esplora) for UTXOs,
    /// transactions, fees and broadcast. Empty: mempool.space.
    #[serde(default)]
    pub esplora_url: String,
    /// Citrea testnet JSON-RPC for reads. Empty: rpc.testnet.citrea.xyz.
    #[serde(default)]
    pub citrea_rpc: String,
}

impl Settings {
    /// Trim, drop trailing slashes, and refuse anything but http(s) URLs.
    pub fn normalized(self) -> Result<Settings, String> {
        fn url(field: &str, value: String) -> Result<String, String> {
            let v = value.trim().trim_end_matches('/').to_string();
            let rest = v.strip_prefix("http://").or_else(|| v.strip_prefix("https://"));
            match rest {
                _ if v.is_empty() => Ok(v),
                None => Err(format!("{field} must start with http:// or https://")),
                // A user:pass@ part would be stored, and echoed in error messages.
                Some(rest) if rest.split('/').next().unwrap_or("").contains('@') => {
                    Err(format!("{field}: leave the user name and password out of the URL"))
                }
                Some(_) => Ok(v),
            }
        }
        Ok(Settings {
            ord_url: url("ord server", self.ord_url)?,
            esplora_url: url("Chain API", self.esplora_url)?,
            citrea_rpc: url("Citrea RPC", self.citrea_rpc)?,
        })
    }
}

/// testnet4's genesis block hash, from rust-bitcoin's chain constants.
pub fn testnet4_genesis() -> String {
    bitcoin::constants::genesis_block(bitcoin::Network::Testnet4).block_hash().to_string()
}

/// Citrea testnet's `eth_chainId`.
pub const CITREA_TESTNET_CHAIN_ID: u64 = 5115;

/// A server's answer for block 0 (plain text, or a JSON string) must be
/// testnet4's genesis hash.
pub(crate) fn check_genesis(field: &str, body: &str) -> Result<(), String> {
    let got = body.trim().trim_matches('"');
    if got == testnet4_genesis() {
        Ok(())
    } else {
        Err(format!(
            "{field} is not serving testnet4 (block 0 is {}). Point it at a testnet4 server.",
            got.chars().take(64).collect::<String>()
        ))
    }
}

/// A JSON-RPC `eth_chainId` answer must be Citrea testnet's.
pub(crate) fn check_chain_id(body: &str) -> Result<(), String> {
    let id = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("result").and_then(|r| r.as_str()).map(str::to_string))
        .and_then(|hex| u64::from_str_radix(hex.trim_start_matches("0x"), 16).ok());
    match id {
        Some(CITREA_TESTNET_CHAIN_ID) => Ok(()),
        Some(other) => Err(format!("Citrea RPC is on chain {other}, not Citrea testnet ({CITREA_TESTNET_CHAIN_ID})")),
        None => Err("Citrea RPC did not answer eth_chainId".into()),
    }
}

/// Before saving: each custom server must answer, and on the right chain.
pub async fn verify(s: &Settings) -> Result<(), String> {
    use crate::fetch::fetch_text;
    if !s.esplora_url.is_empty() {
        let body = fetch_text(&format!("{}/block-height/0", s.esplora_url))
            .await
            .map_err(|e| format!("Chain API did not answer: {e}"))?;
        check_genesis("The chain API", &body)?;
    }
    if !s.ord_url.is_empty() {
        let body = fetch_text(&format!("{}/blockhash/0", s.ord_url))
            .await
            .map_err(|e| format!("ord server did not answer: {e}"))?;
        check_genesis("The ord server", &body)?;
    }
    if !s.citrea_rpc.is_empty() {
        check_chain_id(&rpc_post(&s.citrea_rpc, r#"{"jsonrpc":"2.0","method":"eth_chainId","params":[],"id":1}"#).await?)?;
    }
    Ok(())
}

async fn rpc_post(url: &str, body: &str) -> Result<String, String> {
    use wasm_bindgen::{JsCast, JsValue};
    let opts = web_sys::RequestInit::new();
    opts.set_method("POST");
    opts.set_body(&JsValue::from_str(body));
    let req = web_sys::Request::new_with_str_and_init(url, &opts).map_err(|_| "Citrea RPC: bad URL")?;
    req.headers().set("Content-Type", "application/json").ok();
    let window = web_sys::window().ok_or("no window")?;
    let resp: web_sys::Response = wasm_bindgen_futures::JsFuture::from(window.fetch_with_request(&req))
        .await
        .map_err(|_| "Citrea RPC did not answer")?
        .dyn_into()
        .map_err(|_| "Citrea RPC: no response")?;
    wasm_bindgen_futures::JsFuture::from(resp.text().map_err(|_| "text()")?)
        .await
        .map_err(|_| "Citrea RPC: unreadable answer")?
        .as_string()
        .ok_or_else(|| "Citrea RPC: unreadable answer".into())
}

pub fn load() -> Settings {
    get_local_storage()
        .and_then(|s| s.get_item(KEY).ok().flatten())
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save() {
    let json = store::with(|s| serde_json::to_string(&s.settings));
    if let (Some(storage), Ok(json)) = (get_local_storage(), json) {
        storage.set_item(KEY, &json).ok();
    }
}

fn current() -> Settings {
    store::with(|s| s.settings.clone())
}

/// Esplora-style API base, without a trailing slash.
pub fn esplora_base() -> String {
    let s = current();
    if s.esplora_url.is_empty() { DEFAULT_ESPLORA.to_string() } else { s.esplora_url }
}

/// The user's ord server, when set.
pub fn ord_base() -> Option<String> {
    let s = current();
    (!s.ord_url.is_empty()).then_some(s.ord_url)
}

/// JSON-RPC URL for Citrea reads.
pub fn citrea_rpc(net: L2Network) -> String {
    let s = current();
    match net {
        L2Network::CitreaTestnet if !s.citrea_rpc.is_empty() => s.citrea_rpc,
        _ => net.rpc_url().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_trims_and_checks_schemes() {
        let s = Settings {
            ord_url: " http://127.0.0.1:8080/ ".into(),
            esplora_url: String::new(),
            citrea_rpc: "https://my.node/rpc//".into(),
        }
        .normalized()
        .unwrap();
        assert_eq!(s.ord_url, "http://127.0.0.1:8080");
        assert_eq!(s.esplora_url, "");
        assert_eq!(s.citrea_rpc, "https://my.node/rpc");
        let bad = Settings { ord_url: "javascript:alert(1)".into(), ..Default::default() }.normalized();
        assert!(bad.is_err());
    }

    #[test]
    fn credentials_in_urls_are_refused() {
        let s = Settings { ord_url: "http://alice:hunter2@127.0.0.1:8080".into(), ..Default::default() }; // pragma: allowlist secret
        assert!(s.normalized().unwrap_err().contains("password"));
        // An @ later in the path is not userinfo.
        let ok = Settings { esplora_url: "https://example.org/api/@x".into(), ..Default::default() };
        assert!(ok.normalized().is_ok());
    }

    #[test]
    fn genesis_check_accepts_only_testnet4() {
        assert_eq!(testnet4_genesis(), "00000000da84f2bafbbc53dee25a72ae507ff4914b867c565be350b0da8bf043");
        assert!(check_genesis("x", "00000000da84f2bafbbc53dee25a72ae507ff4914b867c565be350b0da8bf043\n").is_ok());
        assert!(check_genesis("x", "\"00000000da84f2bafbbc53dee25a72ae507ff4914b867c565be350b0da8bf043\"").is_ok());
        // Mainnet genesis.
        assert!(check_genesis("x", "000000000019d6689c085ae165831e934ff763ae46a2a6c172b3f1b60a8ce26f").is_err());
        assert!(check_genesis("x", "Not Found").is_err());
    }

    #[test]
    fn chain_id_check_wants_citrea_testnet() {
        assert!(check_chain_id(r#"{"jsonrpc":"2.0","id":1,"result":"0x13fb"}"#).is_ok());
        assert!(check_chain_id(r#"{"jsonrpc":"2.0","id":1,"result":"0x1"}"#).unwrap_err().contains("chain 1"));
        assert!(check_chain_id("bad gateway").is_err());
    }
}
