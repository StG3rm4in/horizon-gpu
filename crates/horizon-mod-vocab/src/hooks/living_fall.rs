//! The `living_fall` hook: declarations the mod API generator reads (see `hooks/mod.rs`).
// catalog-order: 0346

pub trait Hooks {
    /// A living entity is about to handle a fall (`LivingFallEvent`). Mods may
    /// change the distance and damage multiplier, or cancel fall handling. It is given the loop `context` of the side that ticks the entity (its registries, settings and mod list); it fires inside the tick's own landing, before its damage and block effects, so it takes no `Host`. `motion` is the moving body as the landing found it, before the landing's own velocity writes (`LivingMotionState`: velocity, contacts, crouch, fall distance, gravity, step height, client-moved flag and attribute values through `attribute_value`). `new_velocity` starts as `None`. A finite answer is the velocity the body keeps after the landing, also when the fall is canceled: a body its own side simulates (a mob, a client's or the host's own player) takes it once its tick's travel has written its own velocity, so the next tick moves by it; the server's copy of a player its client moves (`motion.client_moved`) takes it at once and its client is sent it as a motion packet. On the server an upward answer also lifts the body off the ground, and a mob's next update goes out at once. A replayed tick does not fire it. Contract version `3`: `motion` and `new_velocity` are new fields.
    #[hook(
        side = "both",
        contract = "cancel",
        out = "cancel",
        context = "loop",
        neoforge = "LivingFallEvent",
        version = 3,
        target = "horizon_client_lib::landing::native_living_fall"
    )]
    fn living_fall(
        entity: u32,
        kind: &str,
        motion: &mod_api::LivingMotionState,
        distance: &mut f64,
        multiplier: &mut f32,
        cancel: &mut bool,
        new_velocity: &mut Option<[f64; 3]>,
    );
}
