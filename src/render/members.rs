//! The members page: who holds which role in an institution, as published
//! on Nostr and verified against the institution's holder on Bitcoin.

use crate::arkade;
use crate::model::{short, Load, Tree};
use crate::nostr::{npub, Membership, Role};
use crate::render::common::{btc_address_url, clip, copyable, date, error_card, esc, ext_link};
use crate::state::{AppState, MembersView};

const STATUS: &str = r#"<span class="badge badge-pending">Experimental · Nostr relays · verified against Bitcoin</span>"#;

pub fn page(state: &AppState, id: &str) -> String {
    let esc_id = esc(id);
    let name = state.tree(id).map(|t| t.institution.name.clone()).unwrap_or_else(|| short(id));
    let head = format!(
        r##"<nav class="crumbs" aria-label="Breadcrumb"><a href="#/institutions">My institutions</a><span>/</span><a href="#/i/{esc_id}">{}</a><span>/</span><span>Members</span></nav><header class="page-head"><div>{STATUS}<h1>Members and roles</h1><p class="sub">Roles are Nostr badges issued by a key the institution's holder vouched for. They are shown here, not enforced on L2.</p></div><button class="btn small" data-act="reload-members" data-id="{esc_id}">Reload</button></header>"##,
        esc(&name)
    );
    let body = match (state.tree(id), state.members.get(id)) {
        (None, _) => match state.trees.get(id) {
            Some(Load::Failed(error)) => error_card(error, "reload-tree", &format!(r#"data-id="{esc_id}""#)),
            _ => r#"<div class="card" aria-busy="true"><p class="progress"><i class="spinner"></i>Loading the institution…</p></div>"#.to_string(),
        },
        (Some(_), None | Some(Load::Idle | Load::Loading)) => {
            r#"<div class="card" aria-busy="true"><p class="progress"><i class="spinner"></i>Asking the Nostr relays…</p></div>"#.to_string()
        }
        (Some(_), Some(Load::Failed(error))) => error_card(error, "reload-members", &format!(r#"data-id="{esc_id}""#)),
        (Some(tree), Some(Load::Ready(view))) => ready(state, tree, view),
    };
    let arkade = state.tree(id).map(|tree| arkade_section(state, tree)).unwrap_or_default();
    format!(r#"<section class="page narrow wide-ish">{head}{}{body}{arkade}{}</section>"#, feedback(state), explainer())
}

fn feedback(state: &AppState) -> String {
    let mut out = String::new();
    if let Some(busy) = &state.members_busy {
        out.push_str(&format!(r#"<p class="progress" role="status"><i class="spinner"></i>{}</p>"#, esc(busy)));
    }
    if let Some(error) = &state.members_error {
        out.push_str(&format!(r#"<p class="form-error" role="alert">{}</p>"#, esc(error)));
    }
    out
}

fn ready(state: &AppState, tree: &Tree, view: &MembersView) -> String {
    let inst_id = esc(&tree.institution.id);
    let holds = state.holds(tree);
    let disabled = if state.members_busy.is_some() { " disabled" } else { "" };
    let relays = format!("{} of {} relays answered", view.answered, view.asked);
    let rejected = if view.rejected.is_empty() {
        String::new()
    } else {
        format!(
            r#"<details class="rejected"><summary>{} announcement{} ignored</summary><ul>{}</ul></details>"#,
            view.rejected.len(),
            if view.rejected.len() == 1 { " was" } else { "s were" },
            view.rejected.iter().map(|why| format!("<li>{}</li>", esc(why))).collect::<String>()
        )
    };

    let Some(membership) = &view.membership else {
        let action = if holds {
            format!(
                r#"<div class="actions"><button class="btn primary" data-act="bind-nostr" data-inst="{inst_id}"{disabled}>Bind a Nostr key</button></div><p class="explain">Two prompts: your Bitcoin wallet signs a message that names your Nostr key (no transaction, no fee), then your Nostr signer publishes it. The message and the announcement are public.</p>"#
            )
        } else if state.btc.is_some() {
            format!(
                r#"<p class="needs"><span class="needs-chip needs-chip--btc">₿ Bitcoin wallet</span>Only the holder ({}) can bind a key.</p>"#,
                esc(&short(&tree.institution.holder))
            )
        } else {
            r#"<div class="actions"><button class="btn" data-act="connect" data-layer="btc">Connect Bitcoin wallet</button></div><p class="explain">The wallet that holds the institution can bind a Nostr key to it.</p>"#.to_string()
        };
        return format!(
            r#"<div class="card"><h2 class="card-title">No Nostr key is bound to this institution</h2><p class="sub">Nothing signed by its holder was found. {relays}.</p>{rejected}{action}</div>"#
        );
    };

    let binding = &membership.binding;
    let mut out = format!(
        r#"<div class="card"><h2 class="card-title">Issuer</h2><dl class="facts"><div class="fact"><dt>Nostr key</dt><dd>{}</dd></div><div class="fact"><dt>Vouched for by</dt><dd>{} {} <span class="badge badge-live">✓ current holder</span></dd></div><div class="fact"><dt>Since</dt><dd>{}</dd></div><div class="fact"><dt>Relays</dt><dd>{relays}</dd></div></dl>{rejected}</div>"#,
        copyable(&npub(&binding.issuer), &short(&npub(&binding.issuer))),
        copyable(&binding.holder, &short(&binding.holder)),
        ext_link(&btc_address_url(&binding.holder), "Address"),
        date(binding.issued),
    );

    if membership.roles.is_empty() {
        out.push_str(r#"<div class="card"><p class="sub">No roles have been defined yet.</p></div>"#);
    }
    for role in &membership.roles {
        out.push_str(&role_card(role, &inst_id, holds, disabled));
    }
    if holds {
        out.push_str(&format!(
            r#"<div class="card"><h2 class="card-title">New role</h2><label class="field"><span>Name</span><input id="r-name" type="text" maxlength="40" placeholder="e.g. Treasurer"{disabled}></label><label class="field"><span>Description <em>optional</em></span><input id="r-desc" type="text" maxlength="140" placeholder="What can this role do?"{disabled}></label><div class="actions"><button class="btn primary" data-act="define-role" data-inst="{inst_id}"{disabled}>Publish role</button></div><p class="explain">Signed by the bound Nostr key in your signer extension. Roles and members are public.</p></div>"#
        ));
    }
    out.push_str(&summary(membership));
    out
}

fn role_card(role: &Role, inst_id: &str, holds: bool, disabled: &str) -> String {
    let slug = esc(&role.slug);
    let mut members = String::new();
    for member in &role.members {
        let key = npub(&member.pubkey);
        let action = if !holds {
            String::new()
        } else if member.revoked {
            format!(
                r#"<button class="btn small" data-act="reinstate-role" data-inst="{inst_id}" data-slug="{slug}" data-member="{}"{disabled}>Reinstate</button>"#,
                esc(&member.pubkey)
            )
        } else {
            format!(
                r#"<button class="btn small" data-act="revoke-role" data-inst="{inst_id}" data-slug="{slug}" data-member="{}"{disabled}>Revoke</button>"#,
                esc(&member.pubkey)
            )
        };
        members.push_str(&format!(
            r#"<li class="member{}"><span class="member-key">{}</span><span class="muted">since {}</span>{}{action}</li>"#,
            if member.revoked { " is-revoked" } else { "" },
            copyable(&key, &short(&key)),
            date(member.awarded_at),
            if member.revoked { r#"<span class="badge badge-warn">Revoked</span>"# } else { "" },
        ));
    }
    if role.members.is_empty() {
        members.push_str(r#"<li class="member muted">Nobody holds this role yet.</li>"#);
    }
    let award = if holds {
        format!(
            r#"<div class="award"><input id="award-{slug}" type="text" placeholder="npub1… of the new member" aria-label="Member key for {}"{disabled}><button class="btn small" data-act="award-role" data-inst="{inst_id}" data-slug="{slug}"{disabled}>Award</button></div>"#,
            esc(&role.name)
        )
    } else {
        String::new()
    };
    format!(
        r#"<div class="card role"><h2 class="card-title">{}</h2>{}<ul class="members">{members}</ul>{award}</div>"#,
        esc(&role.name),
        if role.description.is_empty() { String::new() } else { format!(r#"<p class="sub">{}</p>"#, esc(&role.description)) },
    )
}

fn summary(membership: &Membership) -> String {
    let active: usize = membership.roles.iter().map(|r| r.members.iter().filter(|m| !m.revoked).count()).sum();
    format!(
        r#"<p class="fineprint">{} role{}, {} active membership{}. Every event shown was checked: its signature, its author, and the holder's signature behind that author.</p>"#,
        membership.roles.len(),
        if membership.roles.len() == 1 { "" } else { "s" },
        active,
        if active == 1 { "" } else { "s" },
    )
}

fn explainer() -> String {
    r#"<div class="card"><h2 class="card-title">How this is verified</h2><ol class="verify"><li><strong>Bitcoin says who holds the institution.</strong> The holder address comes from the inscription indexer.</li><li><strong>The holder vouches for a Nostr key.</strong> Their wallet signs a BIP-322 message naming the key and the inscription. A copied signature fails, because the message names one key.</li><li><strong>That key issues roles.</strong> Roles are NIP-58 badge definitions; members receive badge awards. Events from any other key are ignored.</li><li><strong>Revocation is a BINST convention.</strong> NIP-58 has none, so the same key publishes a replaceable revocation list.</li></ol><p class="explain">If the institution changes hands, the binding stops verifying until the new holder signs one. Relays can withhold events, so an empty answer is not proof that nothing was published.</p></div>"#.to_string()
}

// ── Transferable membership: Arkade tokens ───────────────────────

fn arkade_section(state: &AppState, tree: &Tree) -> String {
    let id = tree.institution.id.as_str();
    let inst = esc(id);
    let holds = state.holds(tree);
    let fallback = arkade::Panel::default();
    let panel = state.arkade.get(id).unwrap_or(&fallback);
    let roles: Vec<(String, String)> = match state.members.get(id) {
        Some(Load::Ready(view)) => view
            .membership
            .as_ref()
            .map(|m| m.roles.iter().map(|r| (r.slug.clone(), r.name.clone())).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let mut feedback = String::new();
    if let Some(busy) = &panel.busy {
        feedback.push_str(&format!(r#"<p class="progress" role="status"><i class="spinner"></i>{}</p>"#, esc(busy)));
    }
    if let Some(error) = &panel.error {
        feedback.push_str(&format!(r#"<p class="form-error" role="alert">{}</p>"#, esc(error)));
    }
    let body = match &panel.wallet {
        Load::Idle => format!(
            r#"<div class="actions"><button class="btn primary" data-act="arkade-open" data-inst="{inst}">Open token wallet</button></div><p class="explain">Creates a wallet in this browser (its key stays here) and loads the Arkade SDK, about 0.9 MB. Nothing is sent until you act.</p>"#
        ),
        Load::Loading => r#"<p class="progress" aria-busy="true"><i class="spinner"></i>Opening the wallet…</p>"#.to_string(),
        Load::Failed(error) => error_card(error, "arkade-open", &format!(r#"data-inst="{inst}""#)),
        Load::Ready(wallet) => arkade_wallet(wallet, &inst, holds, &roles, panel.busy.is_some()),
    };
    let default_issuer = match &panel.wallet {
        Load::Ready(wallet) => wallet.snapshot.ark.clone(),
        _ => String::new(),
    };
    format!(
        r#"<div class="card arkade"><h2 class="card-title">Transferable membership</h2><span class="badge badge-pending">{}</span><p class="sub">The badges above stay with the member. These Arkade tokens can be passed on: the issuer sends 1 unit to award a role, and the member can send it to someone else. Test coins on signet only.</p>{feedback}{body}</div>{}"#,
        esc(arkade::LABEL),
        arkade_check(panel, &default_issuer, &inst)
    )
}

fn units(n: u128) -> String {
    format!("{n} unit{}", if n == 1 { "" } else { "s" })
}

fn arkade_wallet(wallet: &arkade::Wallet, inst: &str, holds: bool, roles: &[(String, String)], busy: bool) -> String {
    let disabled = if busy { " disabled" } else { "" };
    let sats = &wallet.snapshot.sats;
    let waiting = if sats.boarding_confirmed + sats.boarding_unconfirmed > 0 {
        format!(
            " · {} sats at the funding address ({} confirmed)",
            sats.boarding_confirmed + sats.boarding_unconfirmed,
            sats.boarding_confirmed
        )
    } else {
        String::new()
    };
    let mut out = format!(
        r#"<dl class="facts"><div class="fact"><dt>Arkade address</dt><dd>{}</dd></div><div class="fact"><dt>Funding address</dt><dd>{}<span class="muted"> signet coins sent here need one confirmation, then Settle moves them into Ark</span></dd></div><div class="fact"><dt>Sats</dt><dd>{} available · {} settled · {} preconfirmed{waiting}</dd></div></dl><div class="actions"><button class="btn small" data-act="arkade-settle" data-inst="{inst}"{disabled}>Settle funds</button><button class="btn small" data-act="arkade-open" data-inst="{inst}"{disabled}>Reload</button><button class="btn small" data-act="arkade-backup" data-inst="{inst}">Download backup</button></div><p class="fineprint">The wallet key lives in this browser only. A backup file holds the recovery phrase; restoring from it is not built yet.</p>"#,
        copyable(&wallet.snapshot.ark, &short(&wallet.snapshot.ark)),
        copyable(&wallet.snapshot.boarding, &short(&wallet.snapshot.boarding)),
        sats.available,
        sats.settled,
        sats.preconfirmed,
    );

    // What this wallet holds. Tokens it issued are managed in the issuer section.
    let issued_here = |asset_id: &str| {
        wallet.registry.control.as_ref().is_some_and(|c| c.asset_id == asset_id) || wallet.registry.roles.values().any(|r| r.asset_id == asset_id)
    };
    out.push_str(r#"<h3 class="sub-title">Tokens in this wallet</h3>"#);
    if wallet.tokens.is_empty() {
        out.push_str(r#"<p class="sub">None yet. Give the Arkade address above to the issuer to be awarded a token.</p>"#);
    } else {
        out.push_str(r#"<ul class="members tokens">"#);
        for (i, token) in wallet.tokens.iter().enumerate() {
            let asset = esc(&token.asset_id);
            let role = token.info.as_ref().and_then(|info| info.meta("d")).map(|d| format!(r#"<span class="muted">{}</span>"#, esc(&clip(d, 48)))).unwrap_or_default();
            let action = if issued_here(&token.asset_id) {
                r#"<span class="muted">issued by this wallet</span>"#.to_string()
            } else {
                format!(
                    r#"<span class="pass"><input id="ark-to-{i}" type="text" placeholder="tark1… of the next member" aria-label="Arkade address to send {} to"{disabled}><input id="ark-amt-{i}" class="amt" type="text" inputmode="numeric" value="1" aria-label="Units to send"{disabled}><button class="btn small" data-act="arkade-send" data-inst="{inst}" data-asset="{asset}" data-idx="{i}"{disabled}>Pass on</button></span>"#,
                    esc(&token.name())
                )
            };
            out.push_str(&format!(
                r#"<li class="member token"><span class="token-name"><strong>{}</strong> {}</span><span class="muted">{} · {}</span>{role}{action}</li>"#,
                esc(&token.name()),
                esc(&units(token.amount)),
                copyable(&token.asset_id, &short(&token.asset_id)),
                token.info.as_ref().map(|i| format!("supply {}", esc(&i.supply))).unwrap_or_else(|| "asset details unavailable".to_string()),
            ));
        }
        out.push_str("</ul>");
    }

    if !holds {
        out.push_str(r#"<p class="explain">Only the wallet that holds the institution issues tokens. Anyone can hold one here and pass it on.</p>"#);
        return out;
    }

    // Issuer tools.
    out.push_str(r#"<h3 class="sub-title">Issue and award</h3>"#);
    match &wallet.registry.control {
        None => out.push_str(&format!(
            r#"<p class="sub">One control token (1 unit) comes first. The role tokens name it as their control asset.</p><div class="actions"><button class="btn primary" data-act="arkade-issue-control" data-inst="{inst}"{disabled}>Issue control token</button></div>"#
        )),
        Some(control) => out.push_str(&format!(
            r#"<p class="sub">Control token <strong>{}</strong> {}. It is a label: anyone can name it in their own asset, so what proves a token is yours is the issuance check below.</p>"#,
            esc(&control.ticker),
            copyable(&control.asset_id, &short(&control.asset_id))
        )),
    }
    if roles.is_empty() {
        out.push_str(r#"<p class="sub">Define roles above (they are NIP-58 badges); each gets its own token.</p>"#);
    }
    if wallet.registry.control.is_some() {
        for (slug, name) in roles {
            let slug_e = esc(slug);
            let ticker = arkade::ticker(slug);
            match wallet.registry.roles.get(slug) {
                None => out.push_str(&format!(
                    r#"<div class="role-issue"><strong>{}</strong> <span class="muted">{}</span><div class="award"><input id="ark-supply-{slug_e}" type="text" inputmode="numeric" value="100" aria-label="Supply of the {} token"{disabled}><button class="btn small" data-act="arkade-issue-role" data-inst="{inst}" data-slug="{slug_e}"{disabled}>Issue token</button></div></div>"#,
                    esc(name),
                    esc(&ticker),
                    esc(name)
                )),
                Some(issued) => out.push_str(&format!(
                    r#"<div class="role-issue"><strong>{}</strong> <span class="muted">{} · {} · {} held here</span><div class="award"><input id="ark-award-{slug_e}" type="text" placeholder="tark1… of the new member" aria-label="Arkade address of the member to award {}"{disabled}><button class="btn small" data-act="arkade-award" data-inst="{inst}" data-slug="{slug_e}" data-asset="{}"{disabled}>Award 1 unit</button></div></div>"#,
                    esc(name),
                    esc(&issued.ticker),
                    copyable(&issued.asset_id, &short(&issued.asset_id)),
                    esc(&units(wallet.units_of(&issued.asset_id))),
                    esc(name),
                    esc(&issued.asset_id),
                )),
            }
        }
    }
    if !wallet.registry.awards.is_empty() {
        out.push_str(r#"<ul class="members">"#);
        for award in wallet.registry.awards.iter().rev().take(10) {
            out.push_str(&format!(
                r#"<li class="member"><span class="member-key">{}</span><span class="muted">{} · {}</span></li>"#,
                copyable(&award.address, &short(&award.address)),
                esc(&arkade::ticker(&award.slug)),
                date(award.at),
            ));
        }
        out.push_str("</ul>");
    }
    out
}

fn verdict_badge(verdict: &arkade::Verdict) -> String {
    match verdict {
        arkade::Verdict::Issuer => r#"<span class="badge badge-live">✓ paid for by this issuer</span>"#.to_string(),
        arkade::Verdict::Other(owners) => format!(
            r#"<span class="badge badge-warn">✗ paid for by someone else ({})</span>"#,
            esc(&short(owners.first().map(String::as_str).unwrap_or("?")))
        ),
        arkade::Verdict::Unknown(why) => format!(r#"<span class="badge badge-pending">? not checked: {}</span>"#, esc(why)),
    }
}

/// Reads that need no key and no wallet: anyone can look at an address, or
/// check who issued a token.
fn arkade_check(panel: &arkade::Panel, issuer: &str, inst: &str) -> String {
    let disabled = if panel.reading { " disabled" } else { "" };
    let lookup = match &panel.lookup {
        None => String::new(),
        Some(Err(why)) => format!(r#"<p class="form-error" role="alert">{}</p>"#, esc(why)),
        Some(Ok(found)) => {
            let mut rows = String::new();
            for token in &found.tokens {
                rows.push_str(&format!(
                    r#"<li class="member"><strong>{}</strong> {} <span class="muted">{}</span></li>"#,
                    esc(&token.name()),
                    esc(&units(token.amount)),
                    copyable(&token.asset_id, &short(&token.asset_id))
                ));
            }
            if rows.is_empty() {
                rows.push_str(r#"<li class="member muted">No tokens.</li>"#);
            }
            format!(
                r#"<p class="sub">{} holds {} sats in {} live coin{}.</p><ul class="members">{rows}</ul>"#,
                esc(&short(&found.address)),
                found.sats,
                found.coins,
                if found.coins == 1 { "" } else { "s" }
            )
        }
    };
    let verification = match &panel.verification {
        None => String::new(),
        Some(Err(why)) => format!(r#"<p class="form-error" role="alert">{}</p>"#, esc(why)),
        Some(Ok(v)) => {
            let name = v.info.as_ref().and_then(|i| i.ticker()).unwrap_or("This token");
            let control = match &v.control {
                Some((id, verdict)) => format!(
                    r#"<p class="sub">It names control asset {} {} A control asset is only a label.</p>"#,
                    copyable(id, &short(id)),
                    verdict_badge(verdict)
                ),
                None => String::new(),
            };
            format!(
                r#"<p class="sub"><strong>{}</strong> {}</p>{control}"#,
                esc(name),
                verdict_badge(&v.verdict)
            )
        }
    };
    let busy = if panel.reading { r#"<p class="progress" role="status"><i class="spinner"></i>Asking the Arkade operator…</p>"# } else { "" };
    format!(
        r#"<div class="card"><h2 class="card-title">Check a token or an address</h2><p class="sub">Anyone can read what an Arkade address holds: the operator's indexer answers without a key. An npub does not give the address, so the member has to share it.</p>{busy}<div class="award"><input id="ark-check-addr" type="text" placeholder="tark1… address" aria-label="Arkade address to look up"><button class="btn small" data-act="arkade-check" data-inst="{inst}"{disabled}>Look up</button></div>{lookup}<p class="sub">Who issued a token? The issuer is whoever paid for its issuing transaction, so check the asset against the issuer's address.</p><label class="field"><span>Asset id</span><input id="ark-verify-asset" type="text" placeholder="68 hex characters"></label><label class="field"><span>Issuer's Arkade address</span><input id="ark-verify-issuer" type="text" value="{}" placeholder="tark1… of the institution's issuer"></label><div class="actions"><button class="btn small" data-act="arkade-verify" data-inst="{inst}"{disabled}>Check issuer</button></div>{verification}</div>"#,
        esc(issuer)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Institution, Source, Stage, UserError};
    use crate::nostr::{Binding, Member};
    use crate::state::BtcSession;

    const ID: &str = "8c511a203232ace2bf5c643a29b329720da1d840a01a94b0dc7cc3ae65c6145di0";
    const ISSUER: &str = "79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";
    const MEMBER: &str = "c6047f9441ed7d6d3045406e95c07cd85c778e4b8cef3ca7abac09b95c709ee5";

    fn state(view: Option<MembersView>) -> AppState {
        let mut s = AppState::new(ID);
        s.trees.insert(
            ID.into(),
            Load::Ready(Tree {
                institution: Institution {
                    id: ID.into(), name: "Acme".into(), description: String::new(), website: String::new(),
                    admin: String::new(), holder: "tb1pholder".into(), pending: false, height: 0,
                },
                definitions: vec![],
                definitions_stage: Stage::Ready,
                source: Source::Live,
                notes: vec![],
            }),
        );
        if let Some(view) = view {
            s.members.insert(ID.into(), Load::Ready(view));
        }
        s
    }

    fn bound() -> MembersView {
        MembersView {
            membership: Some(Membership {
                binding: Binding { issuer: ISSUER.into(), holder: "tb1pholder".into(), issued: 1_794_000_000 },
                roles: vec![Role {
                    slug: "board".into(),
                    name: "Board <b>".into(),
                    description: String::new(),
                    members: vec![
                        Member { pubkey: MEMBER.into(), awarded_at: 1_794_000_100, revoked: false },
                        Member { pubkey: ISSUER.into(), awarded_at: 1_794_000_200, revoked: true },
                    ],
                }],
            }),
            rejected: vec!["the binding was signed by tb1pold, which does not hold the institution now".into()],
            asked: 3,
            answered: 2,
        }
    }

    #[test]
    fn asking_the_relays_shows_progress() {
        assert!(page(&state(None), ID).contains("Asking the Nostr relays"));
    }

    #[test]
    fn an_unbound_institution_offers_binding_only_to_its_holder() {
        let view = MembersView { membership: None, rejected: vec![], asked: 3, answered: 3 };
        let mut s = state(Some(view));
        let html = page(&s, ID);
        assert!(html.contains("No Nostr key is bound"));
        assert!(html.contains("3 of 3 relays answered"));
        assert!(!html.contains(r#"data-act="bind-nostr""#));
        s.btc = Some(BtcSession { address: "tb1pother".into(), ..BtcSession::default() });
        assert!(page(&s, ID).contains("Only the holder"));
        s.btc = Some(BtcSession { address: "tb1pholder".into(), ..BtcSession::default() });
        assert!(page(&s, ID).contains(r#"data-act="bind-nostr""#));
    }

    #[test]
    fn roles_and_members_are_listed_with_their_state_and_escaped() {
        let html = page(&state(Some(bound())), ID);
        assert!(html.contains("Board &lt;b&gt;"));
        assert!(html.contains("npub1"));
        assert!(html.contains("Revoked"));
        assert!(html.contains("1 announcement was ignored"));
        assert!(html.contains("1 role, 1 active membership."));
        // A visitor sees no management controls.
        assert!(!html.contains(r#"data-act="award-role""#) && !html.contains(r#"data-act="revoke-role""#));
    }

    #[test]
    fn the_holder_gets_award_revoke_and_new_role_controls() {
        let mut s = state(Some(bound()));
        s.btc = Some(BtcSession { address: "tb1pholder".into(), ..BtcSession::default() });
        let html = page(&s, ID);
        assert!(html.contains(r#"data-act="award-role""#));
        assert!(html.contains(r#"data-act="revoke-role""#));
        assert!(html.contains(r#"data-act="reinstate-role""#));
        assert!(html.contains(r#"data-act="define-role""#));
        s.members_busy = Some("Publishing…".into());
        let html = page(&s, ID);
        assert!(html.contains(r#"data-act="define-role" data-inst="8c511a203232ace2bf5c643a29b329720da1d840a01a94b0dc7cc3ae65c6145di0" disabled"#));
        assert!(html.contains("spinner"));
    }

    #[test]
    fn errors_are_shown_in_place() {
        let mut s = state(Some(bound()));
        s.members_error = Some("Member key: that npub is not valid.".into());
        assert!(page(&s, ID).contains(r#"role="alert">Member key"#));
    }

    // ── Arkade tokens ──

    const ASSET: &str = "d0cc8b20e70cf1cd28152f5e88c1d3b76461b02dc4189c8c3530de5a6f6f3d740000";
    const CONTROL: &str = "78b7b7e90f59db3ffe0c603218147d2ffc92f48e2eb4a714941c807e151decf00000";
    const ADDRESS: &str = "tark1qz9l2ctqalrkjyftxcw7gytm83cm3r9pdudmna4v0gncry56h30x4z40f9kycyzzc55v9zja6g45xvmasyzealh03ayqekxfg073pjg7xjv6p9";

    fn token(asset: &str, amount: u128, ticker: &str) -> arkade::Token {
        arkade::Token {
            asset_id: asset.into(),
            amount,
            info: Some(arkade::AssetInfo {
                asset_id: asset.into(),
                supply: "10".into(),
                control: None,
                meta: vec![("ticker".into(), ticker.into()), ("d".into(), format!("binst:{ID}:role:board"))],
            }),
        }
    }

    fn open_wallet(tokens: Vec<arkade::Token>, registry: arkade::Registry, available: u64) -> arkade::Panel {
        arkade::Panel {
            wallet: Load::Ready(arkade::Wallet {
                snapshot: arkade::Snapshot {
                    ark: ADDRESS.into(),
                    boarding: "tb1pwvultt3uatc2qk0jzs62jmzzujv6p4mxxhad042qh4srwwnt5j5smh9lw6".into(),
                    sats: arkade::Sats { available, boarding_confirmed: 10_000, ..arkade::Sats::default() },
                    assets: vec![],
                },
                tokens,
                registry,
            }),
            ..arkade::Panel::default()
        }
    }

    fn issued(asset: &str, ticker: &str) -> arkade::Issued {
        arkade::Issued { asset_id: asset.into(), ticker: ticker.into(), d: String::new() }
    }

    #[test]
    fn the_token_section_offers_to_open_a_wallet_and_labels_its_network() {
        let html = page(&state(Some(bound())), ID);
        assert!(html.contains("Transferable membership"));
        assert!(html.contains("Signet · Arkade (Ark Labs, beta) · keys in this browser"));
        assert!(html.contains(r#"data-act="arkade-open""#));
        // Reading needs no wallet: the check card is there before anything is opened.
        // The buttons must carry data-inst, or the result is dispatched to the wrong
        // panel key ("") and never shown.
        assert!(html.contains(&format!(r#"data-act="arkade-check" data-inst="{ID}""#)));
        assert!(html.contains(&format!(r#"data-act="arkade-verify" data-inst="{ID}""#)));
        assert!(!html.contains("arkade-issue-control"));
    }

    #[test]
    fn a_member_sees_their_tokens_and_can_pass_one_on_but_not_issue() {
        let mut s = state(Some(bound()));
        s.arkade.insert(ID.into(), open_wallet(vec![token(ASSET, 1, "BINST-<b>board")], arkade::Registry::default(), 0));
        let html = page(&s, ID);
        assert!(html.contains("BINST-&lt;b&gt;board"), "ticker is escaped");
        assert!(html.contains("1 unit") && html.contains(r#"data-act="arkade-send""#) && html.contains(r#"id="ark-to-0""#));
        assert!(html.contains("Only the wallet that holds the institution issues tokens"));
        assert!(!html.contains("arkade-issue-control") && !html.contains("arkade-award"));
        // The wallet's own address is the issuer address the check form starts with.
        assert!(html.contains(&format!(r#"id="ark-verify-issuer" type="text" value="{ADDRESS}""#)));
    }

    #[test]
    fn the_holder_issues_the_control_token_then_one_token_per_role_then_awards() {
        let mut s = state(Some(bound()));
        s.btc = Some(BtcSession { address: "tb1pholder".into(), ..BtcSession::default() });

        s.arkade.insert(ID.into(), open_wallet(vec![], arkade::Registry::default(), 9_000));
        let html = page(&s, ID);
        assert!(html.contains(r#"data-act="arkade-issue-control""#));
        assert!(!html.contains("arkade-issue-role"), "roles wait for the control token");

        let control = arkade::Registry { control: Some(issued(CONTROL, "BINST-control")), ..arkade::Registry::default() };
        s.arkade.insert(ID.into(), open_wallet(vec![token(CONTROL, 1, "BINST-control")], control.clone(), 9_000));
        let html = page(&s, ID);
        assert!(html.contains(r#"data-act="arkade-issue-role""#) && html.contains(r#"data-slug="board""#) && html.contains("BINST-board"));
        assert!(html.contains("issued by this wallet"), "no pass-on form for the control token");

        let mut registry = control;
        registry.roles.insert("board".into(), issued(ASSET, "BINST-board"));
        registry.awards.push(arkade::Award { slug: "board".into(), address: ADDRESS.into(), txid: "ab".into(), at: 1_794_000_000 });
        s.arkade.insert(ID.into(), open_wallet(vec![token(ASSET, 9, "BINST-board")], registry, 9_000));
        let html = page(&s, ID);
        assert!(html.contains(r#"data-act="arkade-award""#) && html.contains(&format!(r#"data-asset="{ASSET}""#)));
        assert!(html.contains("9 units held here"));
        assert!(html.contains("2026-11-"), "the awards log shows a date");
    }

    #[test]
    fn a_running_action_disables_the_buttons_and_shows_progress() {
        let mut s = state(Some(bound()));
        let mut panel = open_wallet(vec![], arkade::Registry::default(), 9_000);
        panel.busy = Some("Waiting for the next Ark round (about a minute)…".into());
        panel.error = Some("The <operator> did not answer.".into());
        s.arkade.insert(ID.into(), panel);
        let html = page(&s, ID);
        assert!(html.contains("Waiting for the next Ark round") && html.contains("spinner"));
        assert!(html.contains(r#"data-act="arkade-settle" data-inst="8c511a203232ace2bf5c643a29b329720da1d840a01a94b0dc7cc3ae65c6145di0" disabled"#));
        assert!(html.contains("The &lt;operator&gt; did not answer."));
    }

    #[test]
    fn a_failed_open_offers_a_retry_and_checks_show_their_verdicts() {
        let mut s = state(Some(bound()));
        let mut panel = arkade::Panel { wallet: Load::Failed(UserError::new("Opening the token wallet", "the SDK could not be loaded")), ..arkade::Panel::default() };
        panel.verification = Some(Ok(arkade::Verification {
            asset_id: ASSET.into(),
            issuer: ADDRESS.into(),
            info: Some(token(ASSET, 1, "BINST-board").info.unwrap()),
            verdict: arkade::Verdict::Issuer,
            control: Some((CONTROL.into(), arkade::Verdict::Other(vec!["51201bb1f2248c94b90681476b11885ba711e0145236fa9222bdbd61b943eecd2b32".into()]))),
        }));
        panel.lookup = Some(Ok(arkade::Lookup { address: ADDRESS.into(), sats: 330, coins: 1, tokens: vec![token(ASSET, 1, "BINST-board")] }));
        s.arkade.insert(ID.into(), panel);
        let html = page(&s, ID);
        assert!(html.contains("Opening the token wallet failed.") && html.contains("the SDK could not be loaded"));
        assert!(html.contains("✓ paid for by this issuer") && html.contains("✗ paid for by someone else"));
        assert!(html.contains("A control asset is only a label."));
        assert!(html.contains("holds 330 sats in 1 live coin."));
    }
}
