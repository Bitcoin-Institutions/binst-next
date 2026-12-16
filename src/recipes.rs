//! Standardized payment-step recipes.
//!
//! A *recipe* is a reusable, institution-agnostic preset over one step catalog
//! type. When a holder defines a process, they can drop in "pay with a Lightning
//! Address", "pay with Cashu ecash" or "pay through a Fedimint federation"
//! instead of hand-wiring the type, role, params and evidence each time.
//!
//! The recipes live in `assets/step-recipes.v1.json` (embedded here). They name
//! catalog type IDs (`ln.lnurl-pay@1`, …) as strings. This crate was cut from
//! `main`, which does not yet carry the step catalog (`steps.rs`), so until that
//! lands this module keeps its own [`KNOWN_TYPES`] list to catch a typo'd ID and
//! the define form does not offer recipes yet. Both are wired once the catalog
//! merges — see `plan.md`. Gated `#[allow(dead_code)]` meanwhile, exactly as
//! `steps.rs`/`evidence.rs` were before they were wired into the UI.
#![allow(dead_code)]

use serde::Deserialize;

use crate::model::Step;

/// Every step catalog type ID, carried here only to cross-check recipes while
/// `steps.rs` is not on this branch. Keep in sync with `steps-catalog.v1.json`
/// until the catalog merges and this defers to it.
pub const KNOWN_TYPES: &[&str] = &[
    "ln.bolt11-pay@1",
    "ln.bolt12-pay@1",
    "ln.keysend@1",
    "ln.lnurl-pay@1",
    "ln.lnurl-withdraw@1",
    "ln.hold-invoice@1",
    "ln.preimage-reveal@1",
    "ln.lnurl-auth@1",
    "cashu.mint@1",
    "cashu.melt@1",
    "cashu.send@1",
    "cashu.receive@1",
    "cashu.p2pk-lock@1",
    "cashu.htlc-lock@1",
    "fedimint.join@1",
    "fedimint.ecash-pay@1",
    "fedimint.ln-pay@1",
    "fedimint.peg-in@1",
    "fedimint.peg-out@1",
    "btc.pay@1",
    "btc.psbt-cosign@1",
    "btc.bip322-sign@1",
    "btc.timelock@1",
    "btc.height-reached@1",
    "btc.vault-spend@1",
    "nostr.event-sign@1",
    "nostr.label@1",
    "nostr.threshold-sign@1",
    "nostr.poll@1",
    "nostr.poll-tally@1",
    "nostr.zap@1",
    "nostr.nwc-pay@1",
    "nostr.nip05@1",
    "nostr.badge-award@1",
    "nostr.member-list@1",
    "nostr.nutzap@1",
];

const RECIPES_JSON: &str = include_str!("../assets/step-recipes.v1.json");

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct RecipeParam {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub required: bool,
    /// Set in the template (true) vs. filled per instance (false).
    #[serde(default)]
    pub fixed: bool,
    #[serde(default)]
    pub hint: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Recipe {
    pub slug: String,
    pub title: String,
    pub rail: String,
    pub step_type: String,
    #[serde(default)]
    pub action_type: String,
    #[serde(default)]
    pub payer_role: String,
    #[serde(default)]
    pub payee: String,
    #[serde(default)]
    pub params: Vec<RecipeParam>,
    #[serde(default)]
    pub evidence: Vec<String>,
    #[serde(default)]
    pub verify: String,
    #[serde(default)]
    pub trust: String,
    #[serde(default)]
    pub networks: Vec<String>,
    #[serde(default)]
    pub notes: String,
}

impl Recipe {
    /// The params a holder must fill when adding this recipe to a process (the
    /// ones not already fixed in the template).
    pub fn per_instance_params(&self) -> impl Iterator<Item = &RecipeParam> {
        self.params.iter().filter(|p| !p.fixed)
    }

    /// Turn the recipe into a process step, the way the define form builds one:
    /// the catalog type goes in `kind` (so the instance and R7's stepsHash commit
    /// to it via `Step::l2_action`), `action` holds the v0 action type, and the
    /// payer role is carried in `role`. `name` is the holder's label for the step.
    pub fn to_step(&self, name: &str) -> Step {
        let mut step = Step::plain(name, self.action_type.clone());
        step.kind = self.step_type.clone();
        step.role = self.payer_role.clone();
        step
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct RecipeBook {
    #[serde(default)]
    pub catalog: String,
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub recipes: Vec<Recipe>,
}

/// Parse a recipe book and reject anything malformed: a recipe is only usable if
/// its step type is a real catalog type and its required params name a kind.
pub fn parse(json: &str) -> Result<RecipeBook, String> {
    let book: RecipeBook = serde_json::from_str(json).map_err(|e| format!("unreadable recipe book: {e}"))?;
    let mut seen = std::collections::BTreeSet::new();
    for recipe in &book.recipes {
        if !seen.insert(recipe.slug.clone()) {
            return Err(format!("duplicate recipe slug: {}", recipe.slug));
        }
        if !KNOWN_TYPES.contains(&recipe.step_type.as_str()) {
            return Err(format!("recipe {} names an unknown step type {}", recipe.slug, recipe.step_type));
        }
        for param in &recipe.params {
            if param.name.is_empty() || param.kind.is_empty() {
                return Err(format!("recipe {} has a param with no name or kind", recipe.slug));
            }
        }
    }
    Ok(book)
}

/// The built-in recipe book (`assets/step-recipes.v1.json`). Panics only if that
/// embedded asset is malformed, which a test catches at build time.
pub fn book() -> RecipeBook {
    parse(RECIPES_JSON).expect("the embedded step-recipes.v1.json is valid")
}

/// Look a recipe up by slug.
pub fn get(slug: &str) -> Option<Recipe> {
    book().recipes.into_iter().find(|r| r.slug == slug)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_book_parses_and_holds_the_three_rails() {
        let book = book();
        assert_eq!(book.catalog, "binst-steps@1");
        assert_eq!(book.version, 1);
        let slugs: Vec<&str> = book.recipes.iter().map(|r| r.slug.as_str()).collect();
        assert_eq!(slugs, vec!["pay-dues-wos", "pay-dues-cashu", "pay-dues-fedimint"]);
        // One recipe per named rail.
        let rails: std::collections::BTreeSet<&str> = book.recipes.iter().map(|r| r.rail.as_str()).collect();
        assert!(rails.contains("lightning") && rails.contains("cashu") && rails.contains("fedimint"));
    }

    #[test]
    fn each_recipe_targets_the_expected_catalog_type() {
        assert_eq!(get("pay-dues-wos").unwrap().step_type, "ln.lnurl-pay@1");
        // Cashu is carried as a nutzap (Cashu over Nostr); the alternative is cashu.send@1.
        assert_eq!(get("pay-dues-cashu").unwrap().step_type, "nostr.nutzap@1");
        assert!(get("pay-dues-fedimint").unwrap().step_type.starts_with("fedimint."));
        assert_eq!(get("nope"), None);
    }

    #[test]
    fn every_recipe_names_a_real_catalog_type() {
        for recipe in book().recipes {
            assert!(
                KNOWN_TYPES.contains(&recipe.step_type.as_str()),
                "{} names an unknown type {}",
                recipe.slug,
                recipe.step_type
            );
        }
    }

    #[test]
    fn a_recipe_becomes_a_step_whose_l2_action_is_the_catalog_id() {
        let wos = get("pay-dues-wos").unwrap();
        let step = wos.to_step("Pay December dues");
        assert_eq!(step.name, "Pay December dues");
        // The catalog id lives in `kind` and is what L2 commits to; `action` is
        // the v0 action type, and the payer role is carried through.
        assert_eq!(step.kind, "ln.lnurl-pay@1");
        assert_eq!(step.l2_action(), "ln.lnurl-pay@1");
        assert_eq!(step.action, "payment");
        assert_eq!(step.role, "member");
    }

    #[test]
    fn fixed_params_are_hidden_from_the_per_instance_form() {
        let wos = get("pay-dues-wos").unwrap();
        // amount_msat and lightning_address are fixed in the template.
        assert_eq!(wos.per_instance_params().count(), 0);
        // Fedimint leaves the federation id per instance (each member's federation).
        let fed = get("pay-dues-fedimint").unwrap();
        let per: Vec<&str> = fed.per_instance_params().map(|p| p.name.as_str()).collect();
        assert_eq!(per, vec!["federation_id"]);
    }

    #[test]
    fn parse_rejects_an_unknown_type_a_dup_slug_and_a_nameless_param() {
        assert!(parse(r#"{"recipes":[{"slug":"x","title":"","rail":"","step_type":"ln.nope@1"}]}"#)
            .unwrap_err()
            .contains("unknown step type"));
        assert!(parse(
            r#"{"recipes":[{"slug":"x","title":"","rail":"","step_type":"ln.lnurl-pay@1"},{"slug":"x","title":"","rail":"","step_type":"cashu.send@1"}]}"#
        )
        .unwrap_err()
        .contains("duplicate recipe slug"));
        assert!(parse(
            r#"{"recipes":[{"slug":"x","title":"","rail":"","step_type":"ln.lnurl-pay@1","params":[{"name":"","kind":"msat"}]}]}"#
        )
        .unwrap_err()
        .contains("no name or kind"));
        assert!(parse("not json").is_err());
    }
}
