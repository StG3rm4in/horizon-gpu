//! Retextured mod block entities (`native_block_entity_retexture`, Mantle's `RetexturedModel`):
//! once a frame, each mod block entity whose data changed since it last answered says which
//! sprites some texture names of its block model draw, and the mesher draws them
//! (`horizon_client::retexture`). Nothing runs while no part has the hook.
use super::Game;
use horizon_client::{
    containers::BlockEntity, mesher::OPAQUE_LAYER, retexture::Swap, world::DirtySections,
};
use mod_api::{TextureOverride, TextureSource};
use std::borrow::Cow;

impl Game<'_> {
    /// Asks the mod block entities that changed since they last answered (or never did) for their
    /// retextured names, in position order, and forgets those gone. A section is meshed again
    /// only when the swaps of one of its blocks change.
    pub(super) fn refresh_retextures(&mut self) {
        // A game that meshes no sections (a server's, a headless one) draws no swaps.
        if !self.streaming.mesh
            || !mod_api::__private::has_part_hook(mod_api::HookId::BlockEntityRetexture)
        {
            return;
        }
        let world = &self.world;
        let mut answered = 0;
        let mut changed = Vec::new();
        for &pos in world.block_entities.mods() {
            // One taken out is asked once it is back.
            let Some(BlockEntity::Mod(entity)) = world.block_entities.get(&pos) else {
                continue;
            };
            let revision = entity.revision();
            let seen = world.retextures.revision(pos);
            answered += usize::from(seen.is_some());
            if seen != Some(revision) {
                changed.push((pos, revision));
            }
        }
        if answered < world.retextures.len() {
            self.forget_gone_retextures();
        }
        if changed.is_empty() {
            return;
        }
        changed.sort_unstable_by_key(|&(pos, _)| pos);
        let layout = self.world.layout();
        let mut answers = Vec::with_capacity(changed.len());
        let mut textures = Vec::new();
        for (pos, revision) in changed {
            let Some(BlockEntity::Mod(entity)) = self.world.block_entities.get(&pos) else {
                continue;
            };
            let Some(sy) = layout.section_index(pos.1) else {
                continue;
            };
            let state = self.world.block(pos.0, pos.1, pos.2);
            let block = &*self.res.facts().get(state).name;
            let at = [pos.0, pos.1, pos.2];
            textures.clear();
            self.api_block_entity_retexture(at, block, state, entity, &mut textures);
            let section = (pos.0 >> 4, sy as i32, pos.2 >> 4);
            answers.push((pos, section, revision, self.retexture_swaps(&textures)));
        }
        let world = &mut self.world;
        for (pos, section, revision, swaps) in answers {
            world
                .retextures
                .set(pos, section, revision, swaps, &mut world.dirty_sections);
        }
    }

    /// Forgets the swaps of the block entities no longer in the level as mod block entities
    /// (removed, replaced or unloaded). A loaded section that had some is meshed again; an
    /// unloaded one is meshed when it loads.
    fn forget_gone_retextures(&mut self) {
        let world = &mut self.world;
        let gone: Vec<_> = world
            .retextures
            .positions()
            .filter(|pos| !matches!(world.block_entities.get(pos), Some(BlockEntity::Mod(_))))
            .collect();
        for pos in gone {
            let mut unloaded = DirtySections::default();
            let dirty = if world.loaded(pos.0, pos.2) {
                &mut world.dirty_sections
            } else {
                &mut unloaded
            };
            world.retextures.remove(pos, dirty);
        }
    }

    /// The swaps of `textures`: each name of the block models (`StateModels::texture_name`) once,
    /// the first override of a name counting, with its sprite's layer. A name no model has, or a
    /// sprite the block atlas doesn't have, is left out: its faces keep their own sprites.
    fn retexture_swaps(&self, textures: &[TextureOverride]) -> Vec<Swap> {
        let catalog = &self.pack.render.model_catalog;
        let mut seen = Vec::new();
        let mut swaps = Vec::new();
        for texture in textures {
            let Some(name) = catalog.texture_name(texture.texture.trim_start_matches('#')) else {
                continue;
            };
            if seen.contains(&name) {
                continue;
            }
            seen.push(name);
            if let Some(layer) = self.retexture_layer(&texture.source) {
                swaps.push(Swap { name, layer });
            }
        }
        swaps
    }

    /// The block atlas layer of `source`'s sprite.
    fn retexture_layer(&self, source: &TextureSource) -> Option<u16> {
        let sprite = match source {
            TextureSource::Sprite { sprite } => Cow::Borrowed(sprite.as_str()),
            TextureSource::Block { block } => Cow::Owned(self.block_particle_sprite_of(block)?),
        };
        let layers = &self.pack.render.sprite_layers;
        let layer = layers
            .get(&*sprite)
            .or_else(|| layers.get(sprite.strip_prefix("minecraft:")?))?;
        u16::try_from(*layer).ok().filter(|&l| l < OPAQUE_LAYER)
    }

    /// The particle sprite of block `block`'s default state (Mantle's
    /// `ModelHelper.getParticleTexture`), by its block atlas name.
    pub(super) fn block_particle_sprite_of(&self, block: &str) -> Option<String> {
        let state = self.pack.assets.registry.default_state(block)?;
        Self::block_particle_sprite(&self.pack, state)
    }
}
