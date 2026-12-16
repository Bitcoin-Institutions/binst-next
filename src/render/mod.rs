//! Rendering: the state becomes HTML strings, one per page region, and one
//! delegated listener turns clicks back into messages.
//!
//! A region's DOM is replaced only when its HTML changed, so typing in a form
//! or scrolling a tree is not interrupted by unrelated updates.

pub mod common;
pub mod detail;
pub mod icons;
pub mod members;
pub mod pages;
pub mod shell;
pub mod tree;

use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, Element, HtmlInputElement, HtmlSelectElement, HtmlTextAreaElement};

use crate::model::{Layer, NodeRef, Step};
use crate::state::{AppState, DefineThen, Msg, ToastKind};
use crate::store::{self, dispatch};

fn document() -> Option<Document> {
    web_sys::window().and_then(|w| w.document())
}

/// Replace a region's HTML if it changed since the last render.
fn put(document: &Document, id: &str, html: &str) {
    let Some(region) = document.get_element_by_id(id) else { return };
    let mark = common::fingerprint(html);
    if region.get_attribute("data-h").as_deref() == Some(mark.as_str()) {
        return;
    }
    region.set_inner_html(html);
    region.set_attribute("data-h", &mark).ok();
}

fn sheet(state: &AppState) -> String {
    if let Some(layer) = state.picker {
        let btc: Vec<shell::BtcCandidate> = crate::wallet::detect_all_btc_providers()
            .into_iter()
            .map(|p| shell::BtcCandidate { key: p.window_path.to_string(), name: p.display_name, icon: p.icon_url })
            .collect();
        let evm = crate::connect::evm_candidates();
        let walletconnect = web_sys::window()
            .and_then(|w| js_sys::Reflect::get(&w, &JsValue::from_str("__wc")).ok())
            .is_some_and(|wc| !wc.is_undefined() && !wc.is_null());
        return shell::picker(layer, &btc, &evm, walletconnect);
    }
    if let Some(draft) = &state.define {
        return detail::define_form(state, draft);
    }
    state.selected.as_ref().map(|node| detail::detail(state, node)).unwrap_or_default()
}

/// Render every region from the current state.
pub fn render() {
    let Some(document) = document() else { return };
    let (topbar, ops, view, sheet, toasts, has_sheet, title) = store::with(|s| {
        let sheet = sheet(s);
        (shell::topbar(s), shell::ops(s), pages::view(s), sheet.clone(), shell::toasts(s), !sheet.is_empty(), page_title(s))
    });
    put(&document, "topbar", &topbar);
    put(&document, "ops", &ops);
    put(&document, "view", &view);
    put(&document, "sheet", &sheet);
    put(&document, "toasts", &toasts);
    if let Some(body) = document.body() {
        body.class_list().toggle_with_force("has-sheet", has_sheet).ok();
    }
    document.set_title(&title);
}

fn page_title(state: &AppState) -> String {
    use crate::router::Route;
    let page = match &state.route {
        Route::Home => return "BINST — Bitcoin Institutions".to_string(),
        Route::Institutions => "My institutions".to_string(),
        Route::Institution { id, .. } => {
            state.tree(id).map(|t| t.institution.name.clone()).unwrap_or_else(|| "Institution".to_string())
        }
        Route::Members { id } => {
            format!("Members · {}", state.tree(id).map(|t| t.institution.name.clone()).unwrap_or_else(|| "Institution".to_string()))
        }
        Route::Instance { .. } => "Instance".to_string(),
        Route::New => "Create an institution".to_string(),
        Route::Lab(_) => "Lab".to_string(),
        Route::NotFound(_) => "Not found".to_string(),
    };
    format!("{page} · BINST")
}

// ── Events ───────────────────────────────────────────────────────

fn attr(el: &Element, name: &str) -> String {
    el.get_attribute(name).unwrap_or_default()
}

fn layer_of(el: &Element) -> Layer {
    if attr(el, "data-layer") == "evm" { Layer::Citrea } else { Layer::Bitcoin }
}

fn input_value(document: &Document, id: &str) -> String {
    let Some(el) = document.get_element_by_id(id) else { return String::new() };
    if let Some(input) = el.dyn_ref::<HtmlInputElement>() {
        input.value()
    } else if let Some(area) = el.dyn_ref::<HtmlTextAreaElement>() {
        area.value()
    } else {
        String::new()
    }
}

/// Read the define form's fields as they are on screen.
fn define_fields(document: &Document) -> (String, String, Vec<Step>) {
    let mut steps = Vec::new();
    if let (Ok(names), Ok(actions)) =
        (document.query_selector_all(".d-step-name"), document.query_selector_all(".d-step-action"))
    {
        for index in 0..names.length() {
            let name = names.item(index).and_then(|n| n.dyn_into::<HtmlInputElement>().ok()).map(|i| i.value()).unwrap_or_default();
            let action = actions
                .item(index)
                .and_then(|n| n.dyn_into::<HtmlSelectElement>().ok())
                .map(|s| s.value())
                .unwrap_or_else(|| "approval".to_string());
            steps.push(Step { name, action });
        }
    }
    (input_value(document, "d-name"), input_value(document, "d-desc"), steps)
}

/// The message for a clicked `[data-act]` element, if any.
fn message_for(document: &Document, el: &Element) -> Option<Msg> {
    let inst = attr(el, "data-inst");
    let id = attr(el, "data-id");
    Some(match attr(el, "data-act").as_str() {
        "connect" => Msg::OpenPicker(layer_of(el)),
        "close-picker" => Msg::ClosePicker,
        "pick-btc" => Msg::ConnectBtc { key: attr(el, "data-key"), name: attr(el, "data-name") },
        "pick-evm" => Msg::ConnectEvm { index: attr(el, "data-index").parse().ok()? },
        "pick-wc" => Msg::ConnectWalletConnect,
        "disconnect" => Msg::Disconnect(layer_of(el)),
        "select" => Msg::Select(Some(match attr(el, "data-kind").as_str() {
            "institution" => NodeRef::Institution(inst),
            "definition" => NodeRef::Definition { institution: inst, id },
            "instance" => NodeRef::Instance { institution: inst, address: id },
            _ => return None,
        })),
        "close-detail" => Msg::Select(None),
        "reload-tree" => Msg::ReloadTree(id),
        "reload-mine" => Msg::ReloadMine,
        "view-tree" => Msg::ListView(false),
        "view-list" => Msg::ListView(true),
        "zoom" => Msg::Zoom(attr(el, "data-delta").parse().ok()?),
        "dismiss-toast" => Msg::DismissToast(id.parse().ok()?),
        "copy" => {
            let text = attr(el, "data-text");
            // A link to this app is copied as a full URL.
            let text = if text.starts_with("#/") {
                let base = document.location().and_then(|l| l.href().ok()).unwrap_or_default();
                format!("{}{text}", base.split('#').next().unwrap_or(""))
            } else {
                text
            };
            if let Some(window) = web_sys::window() {
                let _ = window.navigator().clipboard().write_text(&text);
            }
            Msg::Toast(ToastKind::Info, "Copied to the clipboard.".to_string())
        }
        "create-review" => Msg::CreateReview {
            name: input_value(document, "f-name"),
            description: input_value(document, "f-desc"),
            website: input_value(document, "f-web"),
        },
        "create-back" => Msg::CreateBack,
        "create-submit" => Msg::CreateSubmit,
        "create-reset" => Msg::CreateReset,
        "define-open" => Msg::DefineOpen(inst),
        "define-close" => Msg::DefineClose,
        act @ ("define-add" | "define-remove" | "define-submit") => {
            let (name, description, steps) = define_fields(document);
            let then = match act {
                "define-add" => DefineThen::AddStep,
                "define-remove" => DefineThen::RemoveStep(attr(el, "data-index").parse().ok()?),
                _ => DefineThen::Submit,
            };
            Msg::DefineEdit { name, description, steps, then }
        }
        "reload-members" => Msg::ReloadMembers(id),
        "reload-announced" => Msg::ReloadAnnounced,
        "bind-nostr" => Msg::BindNostrKey(inst),
        "define-role" => Msg::DefineRole {
            institution: inst,
            name: input_value(document, "r-name"),
            description: input_value(document, "r-desc"),
        },
        "award-role" => {
            let slug = attr(el, "data-slug");
            let member = input_value(document, &format!("award-{slug}"));
            Msg::AwardRole { institution: inst, slug, member }
        }
        act @ ("revoke-role" | "reinstate-role") => Msg::SetRevoked {
            institution: inst,
            slug: attr(el, "data-slug"),
            member: attr(el, "data-member"),
            revoked: act == "revoke-role",
        },
        act if act.starts_with("arkade-") => {
            use crate::arkade::Ev;
            let slug = attr(el, "data-slug");
            let event = match act {
                "arkade-open" => Ev::Open,
                "arkade-settle" => Ev::Settle,
                "arkade-backup" => Ev::Backup,
                "arkade-issue-control" => Ev::IssueControl,
                "arkade-issue-role" => Ev::IssueRole { supply: input_value(document, &format!("ark-supply-{slug}")), slug },
                "arkade-award" => Ev::Send {
                    asset_id: attr(el, "data-asset"),
                    address: input_value(document, &format!("ark-award-{slug}")),
                    amount: "1".to_string(),
                    slug: Some(slug),
                },
                "arkade-send" => {
                    let index = attr(el, "data-idx");
                    Ev::Send {
                        asset_id: attr(el, "data-asset"),
                        address: input_value(document, &format!("ark-to-{index}")),
                        amount: input_value(document, &format!("ark-amt-{index}")),
                        slug: None,
                    }
                }
                "arkade-check" => Ev::Check { address: input_value(document, "ark-check-addr") },
                "arkade-verify" => Ev::Verify { asset_id: input_value(document, "ark-verify-asset"), issuer: input_value(document, "ark-verify-issuer") },
                _ => return None,
            };
            Msg::Arkade(inst, event)
        }
        "start-instance" => Msg::StartInstance { institution: inst, definition: id },
        "execute-step" => Msg::ExecuteStep { institution: inst, definition: attr(el, "data-def"), address: id },
        _ => return None,
    })
}

fn acted_element(event: &web_sys::Event) -> Option<Element> {
    let target = event.target()?.dyn_into::<Element>().ok()?;
    let el = target.closest("[data-act]").ok()??;
    // A disabled control does nothing.
    (!el.has_attribute("disabled")).then_some(el)
}

/// Attach the delegated listeners. Call once at boot.
pub fn mount() {
    let Some(document) = document() else { return };

    let doc = document.clone();
    let on_click = Closure::wrap(Box::new(move |event: web_sys::Event| {
        if let Some(msg) = acted_element(&event).and_then(|el| message_for(&doc, &el)) {
            dispatch(msg);
        }
    }) as Box<dyn Fn(web_sys::Event)>);
    document.add_event_listener_with_callback("click", on_click.as_ref().unchecked_ref()).ok();
    on_click.forget();

    let doc = document.clone();
    let on_key = Closure::wrap(Box::new(move |event: web_sys::KeyboardEvent| {
        match event.key().as_str() {
            "Escape" => {
                let msg = store::with(|s| {
                    if s.picker.is_some() {
                        Some(Msg::ClosePicker)
                    } else if s.define.as_ref().is_some_and(|d| !d.busy) {
                        Some(Msg::DefineClose)
                    } else if s.selected.is_some() {
                        Some(Msg::Select(None))
                    } else {
                        None
                    }
                });
                if let Some(msg) = msg {
                    dispatch(msg);
                }
            }
            // Tree nodes are SVG groups: give them a button's keyboard behaviour.
            "Enter" | " " => {
                let Some(target) = event.target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
                if target.tag_name().eq_ignore_ascii_case("g") && target.has_attribute("data-act") {
                    event.prevent_default();
                    if let Some(msg) = message_for(&doc, &target) {
                        dispatch(msg);
                    }
                }
            }
            _ => {}
        }
    }) as Box<dyn Fn(web_sys::KeyboardEvent)>);
    document.add_event_listener_with_callback("keydown", on_key.as_ref().unchecked_ref()).ok();
    on_key.forget();
}
