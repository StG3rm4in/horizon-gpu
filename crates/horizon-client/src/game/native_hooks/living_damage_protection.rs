use super::*;

impl HitLevel<'_> {
    /// The protection enchantment step of `getDamageAfterMagicAbsorb` on entity `entity` of type
    /// `kind`, hit by `source` (named as `native_living_incoming_damage` names it):
    /// `damage_before` entered the step, `vanilla_points` is the protection enchantments' raw
    /// total (none when vanilla skips the step), and finite `protection_points` replace the step
    /// with `damage_before * (1 - points / 25)`, the points kept within -25 and 25. The level is
    /// the hit's: its blocks, random and own attachments.
    pub(in crate::game) fn native_living_damage_protection(
        &mut self,
        entity: i32,
        kind: &str,
        source: &HurtSource<'_>,
        damage_before: f32,
        vanilla_points: Option<f32>,
        protection_points: &mut Option<f32>,
    ) {
        self.fire_living_damage_protection(
            entity,
            kind,
            source,
            damage_before,
            vanilla_points,
            protection_points,
        );
    }
}
