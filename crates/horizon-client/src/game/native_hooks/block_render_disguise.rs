use super::*;

/// The hook points. Each does nothing in Horizon.
impl Game<'_> {
    /// The state a mod draws `state` as (`shown` starts `None`, the real look); asked once for
    /// every state when a world is joined or opened, after a resource reload and on
    /// `refresh_render_visibility`. Client-side.
    pub(in crate::game) fn native_block_render_disguise(
        &self,
        state: BlockStateId,
        shown: &mut Option<BlockStateId>,
    ) {
        self.fire_block_render_disguise(state, shown);
    }
}
