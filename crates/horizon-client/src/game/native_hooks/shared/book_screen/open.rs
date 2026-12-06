use super::*;

impl Game<'_> {
    /// Read the block's screen once for server-side slot visibility and equipment.
    pub(in crate::game) fn native_menu_layout(
        &self,
        pos: Pos,
        size: usize,
    ) -> (Vec<usize>, horizon_client::menu::EquipmentSlots) {
        let Some(menu) = self.mod_menu_at(pos) else {
            return Default::default();
        };
        let block = self
            .res
            .facts()
            .get(self.world.block(pos.0, pos.1, pos.2))
            .name
            .to_string();
        let mut screen = mod_api::RecipeBookLayout::registered_screen(menu);
        if screen.is_none() {
            self.native_screen(&block, &mut screen);
        }
        let Some(screen) = screen else {
            return Default::default();
        };
        let hidden = (0..size)
            .filter(|&i| screen.slots.get(i).is_none_or(Option::is_none))
            .collect();
        (
            hidden,
            horizon_client::menu::EquipmentSlots {
                armor: screen.armor_slots.is_some(),
                offhand: screen.offhand_slot.is_some(),
            },
        )
    }
    /// Resolve a mod block only if its container opens this exact menu type.
    /// A clicked target may be left over from a previous interaction.
    fn screen_block_for_menu(&self, target: Pos, menu: &str) -> Option<String> {
        let block = &self
            .res
            .facts()
            .get(self.world.block(target.0, target.1, target.2))
            .name;
        if block.starts_with("minecraft:") {
            return None;
        }
        let mut container = None;
        self.native_block_entity_container(block, &mut container);
        let opens = container.and_then(|c| mod_menu(c.menu.as_deref()?).map(|(id, _)| id));
        (opens == Some(menu)).then(|| block.to_string())
    }

    /// The client layout for a content menu that has no matching block
    /// container. Every declared slot needs a finite coordinate pair.
    /// The recipe-book layout's server placement is scoped to a block container.
    fn blockless_menu_screen(&self, menu: &str) -> Option<mod_api::Screen> {
        let menu_type = horizon_client::containers::mod_menu_type(menu)?;
        let mut screen = None;
        self.native_menu_screen(mod_api::__private::MenuScreenCall {
            menu,
            screen: &mut screen,
        });
        let screen = screen?;
        if screen.slots.len() != menu_type.slots
            || screen
                .slots
                .iter()
                .any(|slot| slot.is_none_or(|pos| pos.into_iter().any(|coord| !coord.is_finite())))
            || ![screen.width, screen.height]
                .into_iter()
                .all(|size| size.is_finite() && size > 0.0)
            || ![screen.inventory_x, screen.inventory_y]
                .into_iter()
                .all(f32::is_finite)
        {
            log::warn!(
                "Horizon: menu_screen for {menu} must have finite geometry and place all {} container slots",
                menu_type.slots
            );
            return None;
        }
        Some(screen)
    }

    /// Open the matching block's screen or the content menu type's layout.
    /// `extra` is what the server sent for this window first.
    pub(in crate::game) fn open_native_screen(
        &mut self,
        key: Pos,
        target: Option<Pos>,
        window: i32,
        menu: &str,
        extra: Option<horizon_protocol::menu_extra::Message>,
    ) {
        self.clear_mod_book_placement_screen();
        self.mod_screen = None;
        let block = target.and_then(|pos| self.screen_block_for_menu(pos, menu));
        let screen = match &block {
            Some(block) => {
                let mut screen = mod_api::RecipeBookLayout::registered_screen(menu);
                if screen.is_none() {
                    self.native_screen(block, &mut screen);
                }
                screen
            }
            None => self.blockless_menu_screen(menu),
        };
        if let Some(screen) = screen {
            let revision = next_native_layout_revision();
            self.mod_screen = Some(OpenNativeScreen {
                layout_revision: revision,
                placement_nonce: revision,
                key,
                window,
                block,
                screen,
                data: Vec::new(),
                extra,
            });
            self.begin_mod_book_placement();
            self.ensure_mod_book_catalog();
        }
    }
}
