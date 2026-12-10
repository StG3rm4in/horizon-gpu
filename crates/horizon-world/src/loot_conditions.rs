use super::*;
/// A kind's overlay files over what the resource root provided: the top
/// pack's file for each id replaces the rest (`SimpleJsonResourceReloadListener`
/// sees one resource per id).
pub(super) fn overlay_map(overlay: &PackOverlay, kind: &str, out: &mut HashMap<String, Value>) {
    overlay_map_with_items(overlay, kind, None, out);
}

/// [`overlay_map`] for the recipes, which the recipe load decides with its
/// item facts: a file whose conditions read item tags
/// ([`crate::conditions::TAG_EMPTY`]) is asked with `items`, that load's
/// facts, so this pass keeps what it keeps instead of failing the condition.
/// Every other file is asked exactly as before, without them.
pub(super) fn overlay_map_with_items(
    overlay: &PackOverlay,
    kind: &str,
    items: Option<&dyn crate::conditions::ItemFacts>,
    out: &mut HashMap<String, Value>,
) {
    for (id, files) in overlay.kind(kind) {
        let Ok(v) = serde_json::from_slice::<Value>(PackOverlay::top(files)) else {
            continue;
        };
        out.insert(id.to_owned(), v);
    }
    out.retain(|id, value| {
        let items = items.filter(|_| crate::conditions::reads_item_tags(value));
        overlay
            .conditions
            .allows_id_with_items(value, kind, id, items)
    });
}
