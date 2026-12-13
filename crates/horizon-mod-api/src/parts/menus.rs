//! Concrete authoring extracted verbatim from the vocabulary layer.
use super::*;
#[cfg(test)]
#[path = "menus/book_tests.rs"]
mod book_tests;

impl MenusRegistrar for PartRegistrar {
    fn menu_recipe_book(
        &mut self,
        menu: &str,
        book: &crate::RecipeBookTypeKey,
        recipe_type: &str,
        layout: crate::RecipeBookLayout,
        screen: crate::Screen,
    ) -> Result<(), String> {
        let result: Result<(), String> = (|| {
            if mod_vocab::__private::parts_installation::parts_installed() {
                return Err("registry is frozen".into());
            }
            let menu_id =
                crate::Identifier::parse(menu).map_err(|e| format!("invalid menu: {e:?}"))?;
            if !menu.contains(':') || !owns_namespace(self.mod_id, menu_id.namespace()) {
                return Err(
                    "menu namespace must be explicit and owned by the registering mod".into(),
                );
            }
            if !self.recipe_book_types.contains_key(book.as_str()) {
                return Err(format!("unknown recipe book {}", book.as_str()));
            }
            if self.menu_recipe_books.contains_key(menu) {
                return Err("duplicate menu recipe book".into());
            }
            crate::Identifier::parse(recipe_type)
                .map_err(|e| format!("invalid recipe type: {e:?}"))?;
            if !recipe_type.contains(':') {
                return Err("explicit recipe type namespace required".into());
            }
            layout.validate(256)?;
            layout.validate_screen(&screen)?;
            if screen.recipe_book.as_ref() != Some(book) {
                return Err("screen book differs from menu book".into());
            }
            self.menu_recipe_books.insert(
                menu.into(),
                MenuBookDeclaration {
                    owner: self.mod_id,
                    book: book.clone(),
                    recipe_type: recipe_type.into(),
                    layout,
                    screen,
                },
            );
            Ok(())
        })();
        result.map_err(|reason| {
            let message = format!("mod {} menu {menu:?}: {reason}", self.mod_id);
            self.refused.push(message.clone());
            message
        })
    }
    fn attach_menu_part(&mut self, menu: &str, kind: &'static str, part: Arc<dyn MenuPart>) {
        self.attach(|p| &mut p.menus, kind, menu, part);
    }
    fn register_inventory_slot(
        &mut self,
        slot: crate::InventorySlot,
        source: Arc<dyn crate::InventorySlotSource>,
    ) -> Result<(), String> {
        let key = slot.key.clone();
        let result: Result<(), String> = (|| {
            let id =
                crate::Identifier::parse(&slot.key).map_err(|e| format!("invalid key: {e:?}"))?;
            if !slot.key.contains(':') || !owns_namespace(self.mod_id, id.namespace()) {
                return Err(
                    "the key's namespace must be explicit and owned by the registering mod".into(),
                );
            }
            if self
                .parts
                .inventory_slots
                .iter()
                .any(|other| other.slot().key == slot.key)
            {
                return Err("the key is registered twice".into());
            }
            if !(1..=99).contains(&slot.max_stack) {
                return Err(format!("stack size {} is outside 1 to 99", slot.max_stack));
            }
            if slot
                .accepts
                .as_deref()
                .is_some_and(|tag| tag.starts_with('#') || !namespaced(tag))
            {
                return Err("the tag is not a namespaced tag name (write it without #)".into());
            }
            let long = |id: &str| id.encode_utf16().count() > 256;
            if long(&slot.key) || slot.accepts.as_deref().is_some_and(long) {
                return Err("the key or the tag is longer than 256".into());
            }
            if self.parts.inventory_slots.len() >= crate::InventorySlot::MAX_SLOTS {
                return Err(format!(
                    "more than {} inventory slots in all",
                    crate::InventorySlot::MAX_SLOTS
                ));
            }
            self.parts.inventory_slots.push(InventorySlotPart::new(
                self.mod_id,
                self.mod_index,
                slot,
                source,
            ));
            Ok(())
        })();
        result.map_err(|reason| {
            let message = format!("mod {} inventory slot {key:?}: {reason}", self.mod_id);
            self.refused.push(message.clone());
            message
        })
    }
}

#[cfg(test)]
mod inventory_slot_tests {
    use super::*;

    fn nowhere() -> Arc<dyn crate::InventorySlotSource> {
        Arc::new(|_: u128| -> Option<crate::MenuSlotPlace> { None })
    }

    #[test]
    fn inventory_slots_are_checked_and_kept_in_registration_order() {
        let mut registrar = PartRegistrar::new("clothes");
        let head = crate::InventorySlot::new("clothes:head").with_tag("clothes:head");
        assert_eq!(
            registrar.register_inventory_slot(head.clone(), nowhere()),
            Ok(())
        );
        let feet = crate::InventorySlot::new("clothes:feet")
            .with_max_stack(2)
            .with_quick_move(false);
        assert_eq!(registrar.register_inventory_slot(feet, nowhere()), Ok(()));
        let refused = [
            head,
            crate::InventorySlot::new("other:head"),
            crate::InventorySlot::new("head"),
            crate::InventorySlot::new("clothes:big").with_max_stack(100),
            crate::InventorySlot::new("clothes:none").with_max_stack(0),
            crate::InventorySlot::new("clothes:hash").with_tag("#clothes:head"),
            crate::InventorySlot::new("clothes:bare").with_tag("head"),
        ];
        let count = refused.len();
        for slot in refused {
            let key = slot.key.clone();
            assert!(
                registrar.register_inventory_slot(slot, nowhere()).is_err(),
                "{key}"
            );
        }
        let keys: Vec<&str> = registrar
            .parts
            .inventory_slots
            .iter()
            .map(|part| part.slot().key.as_str())
            .collect();
        assert_eq!(keys, ["clothes:head", "clothes:feet"]);
        assert_eq!(registrar.refused.len(), count);
    }
}
