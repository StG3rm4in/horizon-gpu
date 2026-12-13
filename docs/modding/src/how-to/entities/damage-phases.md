# Damage phases

A hit on a player, a mob or the ender dragon passes these server hooks in this order. Each fires
inside the hit, with the hit's level host (`LevelRandomHost`: its blocks, random and own
attachments), the hurt entity's id and type, and the hit's `HurtSource`.

1. `living_incoming_damage`: the hit as it came in. A listener may change the damage, add
   reduction modifiers or cancel the hit.
2. `living_shield_block`: what a raised blocking item stops.
3. The damage cooldown, then armor and Resistance, with their reduction modifiers.
4. `living_damage_protection`: the protection enchantment step.
5. `living_damage_pre`: the damage armor and magic left, before the absorption hearts.
6. The absorption hearts take their share.
7. `living_damage_after_absorption`: what the hearts left for the health.
8. `living_damage_post`: the hit's final values.

With no listener, neither of the two middle questions is built, and the hit runs as it did
before they existed.

## Protection points

`LivingDamageProtectionEvent` carries `damage_before`, the damage entering the step after armor,
Resistance and their reduction modifiers, and `vanilla_points`, the protection enchantments' raw
total before vanilla's cap of 20. `vanilla_points` is `None` when vanilla skips the step: a
source in `#minecraft:bypasses_effects` or `#minecraft:bypasses_enchantments`, or the ender
dragon, which has no such step. The question is asked for every `damage_before` above 0, a
skipped step included, so a mod can apply its own source rules.

Set `*event.protection_points = Some(points)` to replace the step. The game keeps the points
within -25 and 25 and applies `damage_before * (1 - points / 25)`: 25 points take the whole hit,
and points below 0 raise it. The container then records what the step took as its
`Reduction::Enchantments`, below 0 when it raised the damage, and the reduction modifiers
registered on that step no longer apply. No answer, or a value that is not finite, leaves
vanilla's step.

```rust,ignore
fn living_damage_protection(
    &self,
    _level: &mut dyn LevelRandomHost,
    event: &mut LivingDamageProtectionEvent<'_>,
) {
    // Let vanilla protection go above its cap of 20, up to 95 %.
    if let Some(vanilla) = event.vanilla_points.filter(|points| *points > 20.0) {
        *event.protection_points = Some(vanilla.min(23.75));
    }
}
```

`living_damage_pre` starts from the answer's result. The damage cooldown compares only the change
Pre makes, so a protection answer does not move it, and armor wears on the damage armor saw,
before the step.

## Health damage after absorption

`LivingDamageAfterAbsorptionEvent` carries `absorbed`, what the absorption hearts took, and
`health_damage`, what they left. `new_health_damage` starts equal to it. Change it and the health
loses that instead: the combat tracker records it, the `taken` statistic and a player's food
exhaustion follow it (only when it is not 0), a killing answer goes to the totem and death, and
`living_damage_post` reports it. A value below 0 counts as 0, and one that is not finite is
ignored.

The hearts already spent, their statistic, `living_damage_pre`'s values and the damage cooldown
stay as they were. The event fires for every hit that reaches the hearts, one they take whole
included (`health_damage` 0). The ender dragon has no hearts: `absorbed` is 0. A wolf whose armor
takes the hit, and armor stands, fire neither event.
