use super::*;

impl Game<'_> {
    /// A server asked this client to play `animation` once on the entity with network id
    /// `entity` (`horizon:entity_animation`, GeckoLib's `triggerAnim`). Client-side.
    pub(in crate::game) fn native_entity_animation_triggered(&self, entity: u32, animation: &str) {
        self.fire_entity_animation_triggered(entity, animation);
    }
}
