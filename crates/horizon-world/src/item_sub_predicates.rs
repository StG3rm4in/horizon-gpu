//! Shared matching for data-pack item sub-predicates outside the vanilla namespace.
use crate::loot::LootStack;
use serde_json::Value;
use std::{
    collections::HashSet,
    sync::{LazyLock, Mutex, OnceLock},
};

type Test = fn(&str, &Value, &LootStack) -> Option<bool>;
static LOOT_TEST: OnceLock<Test> = OnceLock::new();
static WARNED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

/// Install the game's evaluator for stacks held by the world loot engine.
pub fn install_loot_test(test: Test) {
    let _ = LOOT_TEST.set(test);
}

pub(crate) fn matches_loot(predicates: &Value, stack: &LootStack) -> bool {
    matches(predicates, |key, value| {
        (LOOT_TEST.get()?)(key, value, stack)
    })
}

/// Check each explicitly mod-namespaced key, leaving vanilla keys to the caller.
pub fn matches(predicates: &Value, mut test: impl FnMut(&str, &Value) -> Option<bool>) -> bool {
    let Some(predicates) = predicates.as_object() else {
        return true;
    };
    predicates.iter().all(|(key, value)| {
        if key.split_once(':').is_none_or(|(ns, _)| ns == "minecraft") {
            return true;
        }
        match test(key, value) {
            Some(matched) => matched,
            None => {
                let mut warned = WARNED.lock().unwrap_or_else(|error| error.into_inner());
                if !warned.contains(key) {
                    warned.insert(key.clone());
                    drop(warned);
                    log::warn!("Unclaimed item sub-predicate {key}");
                }
                false
            }
        }
    })
}
