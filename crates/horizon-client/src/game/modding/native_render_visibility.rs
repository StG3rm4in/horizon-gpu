//! States a client mod hides from the mesher (`native_block_render_visibility`) or draws as
//! another (`native_block_render_disguise`): ore scanners, builder cutaways, cinematic shots,
//! Occultism's covered otherworld blocks. The answers are per state and resolved here, so
//! meshing reads tables and never a mod.

use super::{BlockStateId, Game};
use std::sync::Arc;

impl Game<'_> {
    /// Asks `native_block_render_visibility` and `native_block_render_disguise` again for every
    /// state, and the fluid-face parts for every state and fluid (`resolve_part_tables`), and,
    /// when the answers differ from those in use, remeshes every loaded section with them. Call
    /// it when your answer changes (a toggle key, a scan finishing) and once when the player
    /// joins, not every frame: a rebuild takes the workers a few seconds. With no part
    /// answering, nothing is asked and the mesher keeps its no-mod path. The parked levels take
    /// the new tables when they are entered (`swap_level`).
    pub(super) fn refresh_render_visibility(&mut self) {
        if self.resolve_render_tables() {
            let context = self.worker_context();
            self.streaming.reload_resources(&mut self.world, context);
        }
    }

    /// Resolves the tables `refresh_render_visibility` asks for into the workers' context
    /// (`self.pack.context`) without remeshing anything: whether they changed. A resource
    /// reload, whose new context starts without them, calls it before it remeshes.
    pub(super) fn resolve_render_tables(&mut self) -> bool {
        let len = self.pack.assets.registry.len();
        let asked = mod_api::__private::has_scoped_hook(mod_api::HookId::BlockRenderVisibility);
        let mut hidden: Arc<[bool]> = if asked {
            (0..len)
                .map(|state| {
                    let mut hidden = false;
                    self.native_block_render_visibility(BlockStateId(state as u32), &mut hidden);
                    hidden
                })
                .collect()
        } else {
            Arc::from([])
        };
        // A table that hides nothing is no table at all.
        if !hidden.contains(&true) {
            hidden = Arc::from([]);
        }
        let disguised = mod_api::__private::has_scoped_hook(mod_api::HookId::BlockRenderDisguise);
        let disguise = if disguised {
            disguise_table(len, &hidden, |state| {
                let mut shown = None;
                self.native_block_render_disguise(state, &mut shown);
                shown
            })
        } else {
            Arc::from([])
        };
        let part_tables = self.resolve_part_tables();
        if hidden == self.pack.context.hidden_states
            && disguise == self.pack.context.disguise_states
            && part_tables == *self.pack.context.part_tables
        {
            return false;
        }
        let old = &self.pack.context;
        self.pack.context = Arc::new(horizon_client::streaming::WorkerContext {
            assets: old.assets.clone(),
            render: old.render.clone(),
            tables: old.tables.clone(),
            biomes: old.biomes.clone(),
            light: old.light.clone(),
            hidden_states: hidden,
            disguise_states: disguise,
            part_tables: Arc::new(part_tables),
        });
        true
    }

    /// The state the terrain draws for `state`: the one a mod disguises it as
    /// (`native_block_render_disguise`), else `state` itself.
    pub(super) fn shown_state(&self, state: BlockStateId) -> BlockStateId {
        match self.pack.context.disguise_states.get(state.0 as usize) {
            Some(&shown) => BlockStateId(shown),
            None => state,
        }
    }
}

/// The disguise table of a registry of `len` states (`WorkerContext::disguise_states`): by
/// state id, the state `ask` answers it is drawn as, or the state itself. `ask` is asked once
/// for every state but air (id 0, which must stay air) and those `hidden` hides, answers
/// included; disguises never chain, as the mesher applies the table once. An answer outside the
/// registry is ignored. The table is empty when nothing is disguised, else exactly `len` long.
pub(super) fn disguise_table(
    len: usize,
    hidden: &[bool],
    mut ask: impl FnMut(BlockStateId) -> Option<BlockStateId>,
) -> Arc<[u32]> {
    let mut any = false;
    let table: Arc<[u32]> = (0..len)
        .map(|state| {
            let id = state as u32;
            if state == 0 || hidden.get(state).copied().unwrap_or(false) {
                return id;
            }
            match ask(BlockStateId(id)) {
                Some(BlockStateId(shown)) if (shown as usize) < len && shown != id => {
                    any = true;
                    shown
                }
                _ => id,
            }
        })
        .collect();
    if any { table } else { Arc::from([]) }
}
