//! Match-time evaluation of item sub-predicates declared by data packs.

pub trait Hooks {
    /// Evaluate a mod's namespaced item sub-predicate against a concrete stack.
    /// Inspect the unmodified JSON value and the stack snapshot. Return Some(true)
    /// for a match, Some(false) for a refusal, or None for a key you do not own.
    /// The first answer in listener order wins. Runs during predicate matching,
    /// possibly under a server state lock. Answer deterministically from the inputs
    /// and immutable mod data. Do not acquire server state or perform I/O.
    #[hook(
        side = "both",
        contract = "replace",
        out = "answer",
        target = "mod_api::loot_callbacks::native_item_sub_predicate",
        neoforge = "ItemSubPredicate"
    )]
    fn item_sub_predicate();
}
