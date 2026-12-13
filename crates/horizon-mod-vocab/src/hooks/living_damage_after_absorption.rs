//! The `living_damage_after_absorption` hooks and helpers: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// `LivingEntity.actuallyHurt` once the absorption hearts have taken their share of what
    /// `living_damage_pre` left, before the health: entity `entity` of type `kind`
    /// (`minecraft:player`, `minecraft:zombie`), hit by `source` (named as
    /// `native_living_incoming_damage` names it). `absorbed` is what the hearts took, after their
    /// reduction modifiers, and their statistic is already counted; `health_damage` is what they
    /// left. `new_health_damage` starts equal to it: a finite answer, 0 for one below 0, is what
    /// the health loses, what the combat tracker records, what the `taken` statistic and a
    /// player's food exhaustion follow (only when it is not 0, as vanilla's), what a totem and
    /// death see and what `living_damage_post` reports. An answer that is not finite is ignored.
    /// The hearts spent, `living_damage_pre`'s values and the damage cooldown (which compares
    /// Pre's own change) stay as they were. It fires for every hit that reaches the hearts, one
    /// they take whole included (`health_damage` 0). The ender dragon has no hearts: `absorbed`
    /// is 0. A wolf whose armor takes the hit and armor stands do not fire it. NeoForge's
    /// `LivingDamageEvent.Pre` comes before the hearts; this is the moment of Forge 1.20's
    /// `LivingDamageEvent`, where Tinkers' Construct's `ToolEvents.livingDamage` runs
    /// MODIFY_DAMAGE. The level is the hit's: its blocks, random and own attachments.
    #[hook(
        side = "server",
        contract = "listen",
        host = "level",
        target = "horizon_client::game::native_hooks::living_damage_after_absorption::HitLevel<'_>::native_living_damage_after_absorption"
    )]
    fn living_damage_after_absorption();
}
