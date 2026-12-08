//! The `entity_animation_triggered` hook: declarations the mod API generator reads (see
//! `hooks/mod.rs`).

pub trait Hooks {
    /// A server asked this client to play `animation` once on the entity with network id `entity`
    /// (`EntityRef::trigger_animation`): restart that animation in the entity's renderer state
    /// (`GeoAnimators::trigger`). Client-side; a listener must not panic. With no listener the
    /// message is decoded and dropped. Diverges from upstream: new hook, a Horizon addition with
    /// no NeoForge counterpart.
    #[notes = r#"## Server-triggered entity animations

A server mod plays a named animation once on an entity with `entity.trigger_animation(&id)`
(GeckoLib's `triggerAnim`), for instance a creature's attack. The server sends it on the engine
channel `horizon:entity_animation` to every player on a Horizon client that tracks the entity,
single player's own window included, and returns true; it returns false for a stale handle, an
entity outside the level in place, or an id over 256 bytes. Each such client fires
`entity_animation_triggered` once with the entity's network id and the animation's id, and a
client mod restarts that animation in the entity's renderer state.

Nothing is stored or replayed: a player who starts tracking the entity later, an entity summoned
in the same tick included, never hears it, so a looping or lasting pose belongs in synced entity
state, not in a trigger. Vanilla clients are sent nothing."#]
    #[hook(
        side = "client",
        contract = "listen",
        cancellable = false,
        neoforge = "none (GeckoLib's AnimatableManager.tryTriggerAnimation)"
    )]
    fn entity_animation_triggered();
}
