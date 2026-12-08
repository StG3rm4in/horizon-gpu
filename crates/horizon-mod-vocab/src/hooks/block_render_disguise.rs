//! The `block_render_disguise` hooks and helpers: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// Draws a block state as another: set `event.shown` and the terrain mesh, the block particles (crumbs, step and landing dust) and the in-block screen overlay of every block in that state use `shown`'s model (Occultism's covered otherworld blocks look like andesite). Light, block entities, collision, the cracks, the outline, pick block, far terrain and the server keep the real state, and so do the terrain and the particles near the local player while a mod reveals it (`ClientHost::set_disguise_reveal`). Resolved at mesh time, never per frame: asked once for every state when the client joins or opens a world, after a resource reload and each time a mod calls `ClientHost::refresh_render_visibility`. Air and the states `block_render_visibility` hides are never asked and stay as they are, and a block shown as a hidden state draws as air. Every other state is asked once, answers included, and the table is applied in one pass, so disguises never chain (1 shown as 2 and 2 shown as 3 draws 1 as 2); a `shown` outside the block state registry is ignored. The faces next to a disguised block are lit by its real state's light: an opaque state shown as a transparent one leaves its neighbours' faces toward it dark, while an opaque state shown as another opaque one (Occultism's case) looks exactly like it. With no mod answering, the mesher pays nothing.
    #[notes = r##"### Disguised blocks and a reveal: Occultism's pattern

Occultism hides its otherworld blocks until the player sees with the third eye. In Horizon the disguise is per state
and the reveal is per player. A client part answers `block_render_disguise` for the covered states (`shown` is the
look, andesite for an otherworld ore), once per state, so the mesher reads a table and never the mod. While the effect
lasts, the mod calls `ClientHost::set_disguise_reveal(Some(DisguiseReveal::new(10)))`: every block within 10 blocks
of the local player on each axis (a cube, Occultism's `MAX_THIRD_EYE_DISTANCE`) meshes and crumbles as its real state.
The engine follows the player, remeshing only the sections near the old and new areas, at most once every 10 ticks;
calling it again with the same radius changes nothing, so the mod may call it every tick. When the effect ends, it
calls `set_disguise_reveal(None)`. The reveal ends by itself when the player changes level. The screen overlay of the
third eye is the mod's own drawing."##]
    #[hook(
        side = "client",
        contract = "collect",
        out = "shown",
        scope = "block",
        key = "state",
        neoforge = "none (Occultism swaps a client-only block state)"
    )]
    fn block_render_disguise();
}
