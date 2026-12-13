use super::*;

impl HitLevel<'_> {
    /// `LivingEntity.actuallyHurt` once the absorption hearts took `absorbed` of the hit on entity
    /// `entity` of type `kind` by `source`, and `health_damage` is left for the health: a finite
    /// `new_health_damage`, 0 for one below 0, is what the health loses instead. The level is the
    /// hit's: its blocks, random and own attachments.
    pub(in crate::game) fn native_living_damage_after_absorption(
        &mut self,
        entity: i32,
        kind: &str,
        source: &HurtSource<'_>,
        absorbed: f32,
        health_damage: f32,
        new_health_damage: &mut f32,
    ) {
        self.fire_living_damage_after_absorption(
            entity,
            kind,
            source,
            absorbed,
            health_damage,
            new_health_damage,
        );
    }
}
