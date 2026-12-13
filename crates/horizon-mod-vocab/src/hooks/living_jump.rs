//! The `living_jump` hook: declarations the mod API generator reads (see `hooks/mod.rs`).
// catalog-order: 0348

pub trait Hooks {
    /// A living entity jumped (`LivingEvent.LivingJumpEvent`). It is given the loop `context` of the side that ticks the entity (its registries, settings and mod list); it fires inside the tick's own jump, after the velocity write, so it takes no `Host`. `motion` is the body as it jumped: the contacts its last move left (`on_ground`, `vertical_collision`, `vertical_collision_below`), gravity and attribute values, and the velocity the jump wrote. `new_velocity` starts as `None`; a finite answer replaces the jump's velocity at once. A replayed tick does not fire it. Contract version `3`: `motion` and `new_velocity` are new fields.
    #[hook(
        side = "both",
        contract = "listen",
        context = "loop",
        neoforge = "LivingEvent.LivingJumpEvent",
        version = 3,
        target = "horizon_client_lib::motion::native_living_jump"
    )]
    fn living_jump();
}
