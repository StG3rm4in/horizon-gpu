//! The player's hands and what it wears: the stack in the acting hand (`getItemInHand`), the hand of
//! the item in use and running code with the other hand acting, `Inventory.add`, and the worn glider
//! and freeze-immune gear.
use super::*;

impl Game<'_> {
    /// The stack in the hand that acts (`getItemInHand(hand)`).
    pub(super) fn held(&self) -> Option<&ItemStack> {
        self.stack_in(self.held_slot())
    }

    pub(super) fn held_mut(&mut self) -> &mut Option<ItemStack> {
        self.stack_in_mut(self.held_slot())
    }

    /// The slot of the hand that acts: the selected one, or `OFFHAND_SLOT`.
    /// `LivingEntity.canGlide`: some worn piece, or a stack in a hand, glides
    /// there (`canGlideUsing` walks every `EquipmentSlot`: `gliding_slots`).
    pub(super) fn glider_worn(&self) -> bool {
        super::glide_wear::gliding_slots(
            self.res.items(),
            &self.armor,
            self.inventory[self.selected].as_ref(),
            self.offhand.as_ref(),
        )
        .next()
        .is_some()
    }

    /// `LivingEntity.updateFallFlying`: the glide's wear. `Util.getRandom`
    /// picks one of the gliders that will not break (from the entity's own
    /// random), and
    /// `ItemStack.hurtAndBreak` takes `points` of its durability (Unbreaking
    /// may save it). Callers skip creative.
    pub(super) fn wear_glider(&mut self, points: u32) {
        // Every 20th glide tick only, so collecting the candidates here is fine.
        let mut pieces: Vec<usize> = super::glide_wear::gliding_slots(
            self.res.items(),
            &self.armor,
            self.inventory[self.selected].as_ref(),
            self.offhand.as_ref(),
        )
        .collect();
        if pieces.is_empty() {
            return;
        }
        // `Util.getRandom(slotsWithGliders, this.random)` over `EquipmentSlot.VALUES` order:
        // mainhand, offhand, feet, legs, chest, head; the entity's own random, which never
        // touches the level's stream.
        pieces.sort_unstable_by_key(|&slot| [5, 4, 3, 2, 0, 1][slot]);
        let pick = random_source::entity().next_int_bound(pieces.len() as i32);
        let slot = pieces[pick.unwrap_or(0) as usize];
        let selected = self.selected;
        let stack = match slot {
            4 => self.inventory[selected].clone(),
            5 => self.offhand.clone(),
            i => self.armor[i].clone(),
        };
        // `ItemStack.hurtAndBreak` skips a stack that isn't `isDamageableItem` (no `damage`
        // component, say), though it may still glide.
        if let Some(stack) = stack
            && horizon_client::stations::is_damageable(self.res.items(), &stack)
        {
            let max = self.res.items().stack_max_damage(&stack);
            // The chosen piece was already accepted by can_glide_using. Only an
            // opted-in glider can reach this branch at its final point.
            if max.checked_sub(1) == Some(stack.damage) {
                use horizon_core::equipment_slot::EquipmentSlot as Slot;

                let (updated, broken) =
                    self.damage_stack(&stack, points.min(i32::MAX as u32) as i32, true);
                let target = match slot {
                    4 => &mut self.inventory[selected],
                    5 => &mut self.offhand,
                    i => &mut self.armor[i],
                };
                if target.as_ref() == Some(&stack) && updated.as_ref() != Some(&stack) {
                    *target = updated;
                    if let Some(broken) = broken {
                        let equipment = [
                            Slot::Head,
                            Slot::Chest,
                            Slot::Legs,
                            Slot::Feet,
                            Slot::MainHand,
                            Slot::OffHand,
                        ][slot];
                        self.player_equipment_broke(equipment, &broken);
                        if slot < 4 {
                            self.apply_equipment();
                        }
                    }
                }
                return;
            }
            let loss = self.wear(&stack, points);
            let target = match slot {
                4 => &mut self.inventory[self.selected],
                5 => &mut self.offhand,
                i => &mut self.armor[i],
            };
            if let Some(piece) = target.as_mut() {
                piece.damage += loss;
            }
        }
    }

    /// `LivingEntity.canFreeze`'s armor half: any worn piece in
    /// `freeze_immune_wearables`.
    pub(crate) fn wears_freeze_immune(&self) -> bool {
        let immune = self
            .res
            .items()
            .item_tags
            .get("minecraft:freeze_immune_wearables");
        self.armor
            .iter()
            .flatten()
            .any(|s| immune.is_some_and(|t| t.contains(&*s.item)))
    }

    pub(super) fn held_slot(&self) -> usize {
        match self.hand {
            Hand::Main => self.selected,
            Hand::Off => shield::OFFHAND_SLOT,
        }
    }

    /// `LivingEntity.getUsedItemHand`: the hand of the item in use.
    pub(super) fn used_hand(&self) -> Option<Hand> {
        item_use::hand_of(self.using)
    }

    /// Run `f` with `hand` acting (`held`, `consume_held`, `swing_arm`).
    pub(super) fn with_hand<T>(&mut self, hand: Hand, f: impl FnOnce(&mut Self) -> T) -> T {
        let prior = std::mem::replace(&mut self.hand, hand);
        let out = f(self);
        self.hand = prior;
        out
    }

    /// Inventory.add: returns the stack that did not fit.
    pub(super) fn add_stack_to_inventory(&mut self, stack: ItemStack) -> Option<ItemStack> {
        self.add_to_inventory(stack, false)
    }

    /// Inventory.add of a stack picked up from the ground (`ItemEntity.playerTouch`): as
    /// `add_stack_to_inventory`, except that a slot holding the item with other components is
    /// offered to `item_stack_merge` before an empty slot, on the authoritative side.
    pub(super) fn add_picked_up_to_inventory(&mut self, stack: ItemStack) -> Option<ItemStack> {
        self.add_to_inventory(stack, true)
    }

    /// Inventory.add, asking `item_stack_merge` when `join`: returns the stack that did not fit.
    fn add_to_inventory(&mut self, mut stack: ItemStack, join: bool) -> Option<ItemStack> {
        let tutorial_item = matches!(
            self.tutorial.step,
            tutorial::Step::FindTree | tutorial::Step::PunchTree | tutorial::Step::CraftPlanks
        )
        .then(|| stack.clone());
        let max = self
            .res
            .items()
            .get(&stack.item)
            .map_or(64, |i| i.max_stack);
        let before = stack.count;
        // `item_stack_merge` is asked on the authoritative side, a mod listening.
        let lots = join && self.tells_stack_merges();
        let items = world_items!(self);
        let left = inventory_add(
            &mut self.inventory,
            &mut self.offhand,
            self.selected,
            max,
            &mut stack,
            lots.then_some(items),
        );
        if stack.count < before {
            self.tutorial_get_item(tutorial_item.as_ref());
        }
        left.then_some(stack)
    }
}

/// The item of the stack in `selected` (`Player.tick`'s main-hand item), borrowed: a guest's
/// tick compares it with the last one and clones it only when it changed.
pub(super) fn held_attack_item(
    inventory: &[Option<ItemStack>],
    selected: usize,
) -> Option<&Arc<str>> {
    inventory.get(selected)?.as_ref().map(|s| &s.item)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(item: &str) -> ItemStack {
        ItemStack {
            item: item.into(),
            count: 1,
            damage: 0,
            extra: None,
        }
    }

    #[test]
    fn held_attack_item_matches_the_cloned_stack() {
        let mut inventory: Vec<Option<ItemStack>> = vec![None; 36];
        inventory[0] = Some(stack("minecraft:stone"));
        inventory[3] = Some(stack("minecraft:diamond_sword"));
        for selected in [0, 1, 3, 35, 36, 1000] {
            // The clone the tick used to make, as the reference.
            let cloned = inventory.get(selected).cloned().flatten().map(|s| s.item);
            assert_eq!(held_attack_item(&inventory, selected).cloned(), cloned);
        }
        assert_eq!(held_attack_item(&[], 0), None);
    }
}
