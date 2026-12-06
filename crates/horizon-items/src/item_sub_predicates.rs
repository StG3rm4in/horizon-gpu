//! Item sub-predicate adapter for the engine's live stacks.
use crate::items::ItemStack;
use serde_json::Value;
use std::sync::OnceLock;

type Test = fn(&str, &Value, &ItemStack) -> Option<bool>;
static TEST: OnceLock<Test> = OnceLock::new();

/// Install the game's evaluator for engine item stacks.
pub fn install(test: Test) {
    let _ = TEST.set(test);
}

/// Match mod sub-predicates against the supplied stack, if projected by the caller.
pub fn matches(predicates: &Value, stack: Option<&ItemStack>) -> bool {
    horizon_world::item_sub_predicates::matches(predicates, |key, value| {
        (TEST.get()?)(key, value, stack?)
    })
}
