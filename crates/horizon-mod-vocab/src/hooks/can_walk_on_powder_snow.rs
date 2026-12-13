//! The per-stack powder-snow walking hook (see `hooks/mod.rs`).

pub trait Hooks {
    /// May the living entity's feet `stack` support walking on powder snow? `can_walk` starts with
    /// the leather-boots answer and its item parts may change it. The walkable entity-type tag
    /// retains priority. Collision and climbing use the resolved answer. The query runs on both
    /// sides during movement and replay, so answer quickly from the stack alone.
    #[hook(
        side = "both",
        contract = "listen",
        scope = "item",
        key = "stack",
        neoforge = "IItemExtension.canWalkOnPowderedSnow",
        target = "horizon_client_lib::powder_snow::native_can_walk_on_powder_snow"
    )]
    fn can_walk_on_powder_snow();
}
