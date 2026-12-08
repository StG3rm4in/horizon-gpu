//! `block_render_disguise` resolved into the mesher's disguise table: the table's rules, a
//! client part's answer reaching the table and the breaking crumbs, and the table kept through a
//! resource reload, a world's opening and a level kept aside.
use super::{Dim, Game, native_render_visibility::disguise_table};
use horizon_world::registry::BlockStateId;
use mod_api::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The table of `len` states with `answers` as `(state, shown)`, and the states asked, in order.
fn resolve(len: usize, hidden: &[bool], answers: &[(u32, u32)]) -> (Vec<u32>, Vec<u32>) {
    let mut asked = Vec::new();
    let resolved = disguise_table(len, hidden, |state| {
        asked.push(state.0);
        answers
            .iter()
            .find(|(from, _)| *from == state.0)
            .map(|&(_, to)| BlockStateId(to))
    });
    (resolved.to_vec(), asked)
}

/// With no answer there is no table, and every state but air was asked once.
#[test]
fn nothing_disguised_is_no_table() {
    let (table, asked) = resolve(8, &[], &[]);
    assert!(table.is_empty());
    assert_eq!(asked, [1, 2, 3, 4, 5, 6, 7]);
}

/// One answer gives a table as long as the registry: that state shown as its answer, the
/// others as themselves.
#[test]
fn one_disguise_fills_a_table_as_long_as_the_registry() {
    let (table, _) = resolve(8, &[], &[(3, 5)]);
    assert_eq!(table, [0, 1, 2, 5, 4, 5, 6, 7]);
}

/// A hidden state is never asked and stays itself; the mesher hides it before the table.
#[test]
fn a_hidden_state_is_not_asked_and_stays_itself() {
    let hidden = [false, false, true, false];
    let (table, asked) = resolve(4, &hidden, &[(1, 3), (2, 3)]);
    assert_eq!(table, [0, 3, 2, 3]);
    assert_eq!(asked, [1, 3]);
}

/// 1 shown as 2 and 2 shown as 3: 1 still draws as 2, each state asked once.
#[test]
fn disguises_never_chain() {
    let (table, asked) = resolve(4, &[], &[(1, 2), (2, 3)]);
    assert_eq!(table, [0, 2, 3, 3]);
    assert_eq!(asked, [1, 2, 3]);
}

/// An answer outside the registry, or the state itself, disguises nothing; air is a state
/// like another as an answer (the block then draws nothing).
#[test]
fn an_answer_outside_the_registry_is_ignored() {
    let (ignored, _) = resolve(4, &[], &[(1, 4), (2, u32::MAX), (3, 3)]);
    assert!(ignored.is_empty());
    let (table, _) = resolve(4, &[], &[(1, 4), (2, 0)]);
    assert_eq!(table, [0, 1, 0, 3]);
}

/// Whatever the answers, the table is empty or exactly as long as the registry, so it never
/// holds an id past the registry or misses one in it.
#[test]
fn a_table_shorter_than_the_registry_cannot_be_built() {
    for len in 0..6 {
        for state in 0..6 {
            for shown in 0..8 {
                let (table, _) = resolve(len, &[], &[(state, shown)]);
                assert!(
                    table.is_empty() || table.len() == len,
                    "{len} {state} {shown}"
                );
                assert!(table.iter().all(|&id| (id as usize) < len));
            }
        }
    }
}

/// Draws every block it is attached to as andesite.
struct AsAndesite;
#[mod_api::horizon_part]
impl BlockPart for AsAndesite {
    fn block_render_disguise(
        &self,
        host: &dyn ClientHost,
        event: &mut BlockRenderDisguiseEvent<'_>,
    ) {
        *event.shown = host.block_state_id("minecraft:andesite");
    }
}
struct Hides;
#[mod_api::horizon_part]
impl BlockPart for Hides {
    fn block_render_visibility(&self, _: &dyn ClientHost, event: &mut BlockRenderVisibilityEvent) {
        event.hidden = true;
    }
}
/// Stone looks like andesite; dirt is hidden and disguised, and stays hidden.
struct Covered;
#[mod_api::__subscriptions]
impl Hooks for Covered {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        let stone = r.block_key("minecraft:stone");
        r.block_part(stone, AsAndesite);
        let dirt = r.block_key("minecraft:dirt");
        r.block_part(dirt, AsAndesite);
        r.block_part(dirt, Hides);
    }
}

/// Without a mod nothing is asked and the table stays empty; with a client part, the table
/// in the workers' context holds its disguise after `refresh_render_visibility`, a hidden
/// state stays hidden, and a broken stone crumbles into andesite crumbs.
#[test]
#[ignore = "daily"]
fn a_client_parts_disguise_reaches_the_mesher_table_and_the_crumbs() {
    use crate::game::native_entity_refs::tests::with_client_game;
    let none: Mods = Vec::<ModEntry>::new().into();
    mod_platform::testing::with_mods(none, || {
        with_client_game(|game| {
            let registry = game.pack.assets.registry;
            let stone = registry.default_state("minecraft:stone").unwrap();
            game.refresh_render_visibility();
            assert!(game.pack.context.disguise_states.is_empty());
            assert_eq!(game.shown_state(stone), stone);
        });
    });
    let mods: Mods = vec![ModEntry::new("covered", Box::new(Covered))].into();
    mod_platform::testing::with_mods(mods.clone(), || {
        mod_platform::__private::part_tests::install_parts_fixture(&mods).unwrap();
        with_client_game(|game| {
            let registry = game.pack.assets.registry;
            let stone = registry.default_state("minecraft:stone").unwrap();
            let andesite = registry.default_state("minecraft:andesite").unwrap();
            let dirt = registry.default_state("minecraft:dirt").unwrap();
            game.refresh_render_visibility();
            let context = &game.pack.context;
            assert_eq!(context.disguise_states.len(), registry.len());
            assert_eq!(context.disguise_states[stone.0 as usize], andesite.0);
            assert!(context.hidden_states[dirt.0 as usize]);
            assert_eq!(context.disguise_states[dirt.0 as usize], dirt.0);
            assert_eq!(game.shown_state(stone), andesite);
            assert_eq!(game.shown_state(andesite), andesite);
            let pos = [0, 64, 0];
            let crumbs = game.particle_sprite(stone, pos).map(|(sprite, _)| sprite);
            assert!(crumbs.is_some());
            assert_eq!(crumbs, Game::block_particle_sprite(&game.pack, andesite));
            assert_ne!(crumbs, Game::block_particle_sprite(&game.pack, stone));
        });
    });
}

/// F3+T: the resources staged again from the same root and applied.
fn reload_resources(game: &mut Game<'_>) {
    let listeners = game.register_client_reload_listeners();
    let staged = super::packs::stage_pack(
        &game.options.resources,
        &[],
        &[],
        &game.mods,
        listeners,
        &[],
        &[],
        &game.pack.assets,
        &game.res,
        &game.pack.context,
        false,
        false,
        &super::Progress::new(),
    )
    .unwrap();
    game.apply_staged_pack(staged).unwrap();
}

/// A resource reload builds a new context, which starts without the client parts' tables: they
/// are asked again before the one remesh, so the disguise and the hidden state survive it, and
/// the level meshes with the new context.
#[test]
#[ignore = "daily"]
fn the_disguise_and_the_hidden_state_survive_a_resource_reload() {
    use crate::game::native_entity_refs::tests::with_client_game;
    let mods: Mods = vec![ModEntry::new("covered", Box::new(Covered))].into();
    mod_platform::testing::with_mods(mods.clone(), || {
        mod_platform::__private::part_tests::install_parts_fixture(&mods).unwrap();
        with_client_game(|game| {
            let registry = game.pack.assets.registry;
            let stone = registry.default_state("minecraft:stone").unwrap();
            let andesite = registry.default_state("minecraft:andesite").unwrap();
            let dirt = registry.default_state("minecraft:dirt").unwrap();
            game.refresh_render_visibility();
            let before = game.pack.context.clone();
            reload_resources(game);
            let context = game.pack.context.clone();
            assert!(!Arc::ptr_eq(&context, &before), "a new context");
            assert_eq!(*context.disguise_states, *before.disguise_states);
            assert_eq!(*context.hidden_states, *before.hidden_states);
            assert_eq!(context.disguise_states[stone.0 as usize], andesite.0);
            assert!(context.hidden_states[dirt.0 as usize]);
            assert_eq!(game.shown_state(stone), andesite);
            assert!(game.streaming.meshes_with(&game.worker_context()));
        });
    });
}

/// A scanner's toggle: stone draws as andesite while it is on.
static SCANNING: AtomicBool = AtomicBool::new(false);
struct WhileScanning;
#[mod_api::horizon_part]
impl BlockPart for WhileScanning {
    fn block_render_disguise(
        &self,
        host: &dyn ClientHost,
        event: &mut BlockRenderDisguiseEvent<'_>,
    ) {
        if SCANNING.load(Ordering::Relaxed) {
            *event.shown = host.block_state_id("minecraft:andesite");
        }
    }
}
struct Scanner;
#[mod_api::__subscriptions]
impl Hooks for Scanner {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        let stone = r.block_key("minecraft:stone");
        r.block_part(stone, WhileScanning);
    }
}

/// Whether the Nether, kept aside, meshes with the tables in use.
fn parked_nether_is_current(game: &Game<'_>) -> bool {
    let nether = game.levels.parked.get(&Dim::Nether).unwrap();
    nether.streaming.meshes_with(&game.worker_context())
}

/// Opening a local world asks the client parts as a server's Login does, so its terrain meshes
/// disguised from the start. A level kept aside while nothing changes meshes with the current
/// tables; one kept aside while the toggle changes them takes the new ones once entered again.
#[test]
#[ignore = "daily"]
fn a_local_world_resolves_the_disguise_and_a_parked_level_takes_new_tables() {
    use crate::game::native_entity_refs::tests::with_game;
    let mods: Mods = vec![ModEntry::new("scanner", Box::new(Scanner))].into();
    mod_platform::testing::with_mods(mods.clone(), || {
        mod_platform::__private::part_tests::install_parts_fixture(&mods).unwrap();
        with_game(|game| {
            SCANNING.store(true, Ordering::Relaxed);
            assert!(game.pack.context.disguise_states.is_empty());
            let scratch = tempfile::tempdir().unwrap();
            let rules = Arc::new(horizon_client::gamerules::RuleRegistry::vanilla());
            let create = horizon_client::title::WorldOptions::default();
            let mut request = crate::game::world_loading::WorldRequest::new(
                "scanned",
                Some("scanned"),
                Some(1),
                true,
                Some(&create),
                rules,
            )
            .unwrap();
            request.save_root = scratch.path().to_owned();
            let loader = crate::game::world_loading::WorldLoader::start(
                request,
                game.res.clone(),
                game.pack.clone(),
                game.options.clone(),
                game.settings.clone(),
                Arc::new(horizon_world::datafix::progress::UpgradeProgress::new()),
            )
            .unwrap();
            let prepared = game.prepare_early_game_rules(loader).unwrap();
            game.finish_open_world(prepared).unwrap();
            let registry = game.pack.assets.registry;
            let stone = registry.default_state("minecraft:stone").unwrap();
            let andesite = registry.default_state("minecraft:andesite").unwrap();
            assert_eq!(game.shown_state(stone), andesite, "resolved at the open");
            assert!(game.streaming.meshes_with(&game.worker_context()));
            game.enter_level(Dim::Nether).unwrap();
            game.enter_level(Dim::Overworld).unwrap();
            let current = parked_nether_is_current(game);
            assert!(current, "nothing changed while it was away");
            SCANNING.store(false, Ordering::Relaxed);
            game.refresh_render_visibility();
            assert_eq!(game.shown_state(stone), stone);
            assert!(game.streaming.meshes_with(&game.worker_context()));
            let current = parked_nether_is_current(game);
            assert!(!current, "kept aside with the old table");
            game.enter_level(Dim::Nether).unwrap();
            assert!(game.streaming.meshes_with(&game.worker_context()));
        });
    });
}
