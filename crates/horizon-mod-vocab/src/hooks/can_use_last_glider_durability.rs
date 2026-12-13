//! The last-point glider eligibility hook (see `hooks/mod.rs`).

pub trait Hooks {
    /// May `stack` glide in `slot` with exactly one durability point left? The game asks only
    /// after the effective glider and equippable slot match. `usable` starts false. Set it true
    /// to allow flight and ordinary server wear at that point. The query runs on both sides
    /// during movement and replay, so answer quickly from the stack and slot.
    #[hook(
        side = "both",
        contract = "listen",
        scope = "item",
        key = "stack",
        target = "horizon_client_lib::item_sync::native_can_use_last_glider_durability"
    )]
    fn can_use_last_glider_durability();
}
