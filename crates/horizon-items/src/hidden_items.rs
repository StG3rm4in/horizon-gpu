//! Hidden-item lists (`data/<namespace>/hidden_items/<path>.json`): the items
//! the creative tabs and a recipe viewer's item panel leave out while the
//! list's `neoforge:conditions` hold. A mod that ships a fallback for an item
//! another mod may already provide (a salt in `#c:dusts/salt`) hides its own
//! copy when the tag holds another: `{"items": ["nutrition:salt"],
//! "neoforge:conditions": [{"type": "neoforge:not", "value": {"type":
//! "horizon:tag_empty", "tag": "c:dusts/salt", "except": ["nutrition:salt"]}}]}`.
//! The items stay registered: stacks already made keep working. Only the
//! built-in conditions apply; a mod's registered ones are unknown here.
use crate::items::Items;
use horizon_world::{
    conditions::{ItemFacts, LoadConditions},
    damage_source::resource_files,
    loot::PackOverlay,
};
use serde_json::Value;
use std::{collections::HashSet, path::Path};

/// The folder of `data/<namespace>/` the lists are in.
pub const FOLDER: &str = "hidden_items";

/// The hidden-item lists of one root and its packs, as read; which items they
/// hide depends on the items and item tags they are asked against.
#[derive(Clone, Debug, Default)]
pub struct HiddenLists {
    /// The root's enabled server mods, for `neoforge:mod_loaded`.
    conditions: LoadConditions,
    /// Each list's id and file, a pack's over the root's of the same id.
    lists: Vec<(String, Value)>,
}

impl HiddenLists {
    /// The lists of `root` (vanilla and the content mods) and of the world's
    /// packs in `overlay`. A file that isn't JSON is left out with a warning.
    pub fn load(root: &Path, overlay: &PackOverlay) -> Self {
        let mut files = std::collections::BTreeMap::new();
        let found = resource_files(root, FOLDER).unwrap_or_default();
        let packs = overlay
            .kind(FOLDER)
            .map(|(id, versions)| (id.to_owned(), PackOverlay::top(versions).to_vec()));
        for (id, bytes) in found.into_iter().chain(packs) {
            match serde_json::from_slice::<Value>(&bytes) {
                Ok(file) => {
                    files.insert(id, file);
                }
                Err(error) => log::warn!("Horizon: hidden items {id} not loaded: {error}"),
            }
        }
        let conditions = match horizon_mod_package::enabled::EnabledMods::read(root) {
            Ok(enabled) => LoadConditions::new(enabled.server_ids()),
            Err(_) => LoadConditions::vanilla(),
        };
        Self {
            conditions,
            lists: files.into_iter().collect(),
        }
    }

    /// The lists for tests: each list's id and file, with `mods` enabled.
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_tests<'a>(
        mods: impl IntoIterator<Item = &'a str>,
        lists: Vec<(String, Value)>,
    ) -> Self {
        Self {
            conditions: LoadConditions::new(mods),
            lists,
        }
    }

    /// The items hidden now: those of every list whose conditions hold
    /// against `facts`, each with vanilla's default namespace.
    pub fn hidden(&self, facts: &dyn ItemFacts) -> HashSet<String> {
        let mut hidden = HashSet::new();
        let conditions = &self.conditions;
        for (id, file) in &self.lists {
            if !conditions.allows_id_with_items(file, FOLDER, id, Some(facts)) {
                continue;
            }
            for item in file["items"].as_array().into_iter().flatten() {
                let Some(item) = item.as_str() else {
                    log::warn!("Horizon: hidden items {id}: {item} is not an item id");
                    continue;
                };
                hidden.insert(if item.contains(':') {
                    item.to_owned()
                } else {
                    format!("minecraft:{item}")
                });
            }
        }
        hidden
    }
}

/// The table's items and its item tags (on a client, the ones its server
/// sent), which a hidden-item list's conditions read.
impl ItemFacts for Items {
    fn item_exists(&self, id: &str) -> Option<bool> {
        Some(self.items.contains_key(id))
    }

    fn item_tag_empty(&self, tag: &str) -> Option<bool> {
        self.item_tag_empty_except(tag, &[])
    }

    /// Only members this table has count, as `tag_empty` counts only the
    /// optional entries whose item is there.
    fn item_tag_empty_except(&self, tag: &str, except: &[&str]) -> Option<bool> {
        let Some(members) = self.item_tags.get(tag) else {
            return Some(true);
        };
        for id in members {
            if !except.contains(&id.as_str()) && self.items.contains_key(id.as_str()) {
                return Some(false);
            }
        }
        Some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// `#c:dusts/salt` holding these salts.
    struct Salts(&'static [&'static str]);
    impl ItemFacts for Salts {
        fn item_exists(&self, id: &str) -> Option<bool> {
            Some(self.0.contains(&id))
        }
        fn item_tag_empty(&self, tag: &str) -> Option<bool> {
            self.item_tag_empty_except(tag, &[])
        }
        fn item_tag_empty_except(&self, tag: &str, except: &[&str]) -> Option<bool> {
            let members: &[&str] = if tag == "c:dusts/salt" { self.0 } else { &[] };
            Some(members.iter().all(|id| except.contains(id)))
        }
    }

    fn salt_list() -> (String, Value) {
        let list = json!({"items": ["nutrition:salt"], "neoforge:conditions": [
            {"type": "neoforge:not", "value": {"type": "horizon:tag_empty",
                "tag": "c:dusts/salt", "except": ["nutrition:salt"]}}]});
        ("nutrition:salt".to_owned(), list)
    }

    /// Nutrition's salt is hidden while another salt is in the tag, and shown
    /// again once it is the only one.
    #[test]
    fn a_list_hides_its_items_while_its_conditions_hold() {
        let lists = HiddenLists::for_tests(["nutrition", "magic"], vec![salt_list()]);
        let hidden = lists.hidden(&Salts(&["nutrition:salt", "magic:salt"]));
        assert_eq!(hidden, HashSet::from(["nutrition:salt".to_owned()]));
        assert!(lists.hidden(&Salts(&["nutrition:salt"])).is_empty());
        assert!(lists.hidden(&Salts(&[])).is_empty());
    }

    /// `mod_loaded` reads the root's mods; bare ids are vanilla's; a list
    /// without conditions always hides; a mod's own condition is unknown here.
    #[test]
    fn lists_take_the_built_in_conditions() {
        let with_magic = json!({"items": ["nutrition:salt", "sugar"], "neoforge:conditions": [
            {"type": "neoforge:mod_loaded", "modid": "magic"}]});
        let always = json!({"items": ["nutrition:old_salt"]});
        let registered = json!({"items": ["nutrition:pepper"],
            "neoforge:conditions": [{"type": "nutrition:flag"}]});
        let lists = vec![
            ("nutrition:magic".to_owned(), with_magic),
            ("nutrition:always".to_owned(), always),
            ("nutrition:registered".to_owned(), registered),
        ];
        let expected =
            |ids: &[&str]| -> HashSet<String> { ids.iter().map(|id| (*id).to_owned()).collect() };
        let magic = HiddenLists::for_tests(["magic"], lists.clone());
        let all = ["nutrition:salt", "minecraft:sugar", "nutrition:old_salt"];
        assert_eq!(magic.hidden(&Salts(&[])), expected(&all));
        let without = HiddenLists::for_tests([], lists);
        assert_eq!(
            without.hidden(&Salts(&[])),
            expected(&["nutrition:old_salt"])
        );
    }

    /// An item table answers with its own items: a tag entry for an item it
    /// doesn't have, or one `except` names, doesn't count.
    #[test]
    fn an_item_table_counts_the_members_it_has() {
        let tag = HashSet::from(["nutrition:salt".to_owned(), "magic:salt".to_owned()]);
        let mut items = Items::for_tests([("c:dusts/salt".to_owned(), tag)].into());
        let lists = HiddenLists::for_tests([], vec![salt_list()]);
        let except = ["nutrition:salt"];
        // Only nutrition's salt is in the table: Magic's entry doesn't count.
        items
            .items
            .insert("nutrition:salt".into(), Default::default());
        assert_eq!(
            items.item_tag_empty_except("c:dusts/salt", &except),
            Some(true)
        );
        assert_eq!(items.item_tag_empty("c:dusts/salt"), Some(false));
        assert!(lists.hidden(&items).is_empty());
        // Magic's salt is there too.
        items.items.insert("magic:salt".into(), Default::default());
        assert_eq!(
            items.item_tag_empty_except("c:dusts/salt", &except),
            Some(false)
        );
        assert_eq!(
            lists.hidden(&items),
            HashSet::from(["nutrition:salt".to_owned()])
        );
        // A tag nobody defines is empty.
        assert_eq!(items.item_tag_empty("c:dusts/sugar"), Some(true));
    }
}
