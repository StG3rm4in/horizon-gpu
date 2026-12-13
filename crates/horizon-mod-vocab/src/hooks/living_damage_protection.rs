//! The `living_damage_protection` hooks and helpers: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The protection enchantment step of `LivingEntity.getDamageAfterMagicAbsorb` on entity
    /// `entity` of type `kind` (`minecraft:player`, `minecraft:zombie`), hit by `source` (named
    /// as `native_living_incoming_damage` names it). `damage_before` is the damage entering the
    /// step, after armor, Resistance and their reduction modifiers; `vanilla_points` is the
    /// protection enchantments' raw total (`EnchantmentHelper.getDamageProtection`), before
    /// vanilla's cap of 20, and none when vanilla skips the step (`#bypasses_effects`,
    /// `#bypasses_enchantments`, or the ender dragon, which has no such step). It is asked for
    /// every `damage_before` above 0, a skipped step included, so a mod can apply its own source
    /// rules. `protection_points` starts as none: a finite answer replaces the step, its
    /// `Enchantments` reduction modifiers included, with `damage_before * (1 - points / 25)`,
    /// the points kept within -25 and 25, and the container records what the step took as its
    /// enchantment reduction, below 0 when the answer raised the damage. No answer, or one that
    /// is not finite, leaves vanilla's step. It fires before `living_damage_pre`, which starts
    /// from the result; the damage cooldown still compares Pre's own change, and armor wears
    /// where vanilla wears it. A mob's witch resistance comes after it. A wolf whose armor takes
    /// the hit and armor stands do not fire it. No NeoForge event has this moment: it serves
    /// what Tinkers' Construct's `ToolEvents.livingHurt` does through
    /// `ArmorUtil.getDamageForEvent`. The level is the hit's: its blocks, random and own
    /// attachments.
    #[hook(
        side = "server",
        contract = "listen",
        host = "level",
        target = "horizon_client::game::native_hooks::living_damage_protection::HitLevel<'_>::native_living_damage_protection"
    )]
    fn living_damage_protection();
}
