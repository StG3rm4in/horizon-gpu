use super::*;
use mod_api::ModBlockEntity;

/// The hook points. Each does nothing in Horizon.
impl Game<'_> {
    /// The texture names of the block model of the mod block entity at `pos` that draw with
    /// other sprites (Mantle's `RetexturedModel`): a `TextureOverride` per name pushed into
    /// `textures`. Asked on the client's main thread when the block entity first loads and again
    /// whenever its data changes (`native_retexture`). Client-side.
    pub(in crate::game) fn native_block_entity_retexture(
        &self,
        pos: [i32; 3],
        block: &str,
        state: BlockStateId,
        entity: &ModBlockEntity,
        textures: &mut Vec<mod_api::TextureOverride>,
    ) {
        self.fire_block_entity_retexture(pos, block, state, entity, textures);
    }
}
