//! The mob loop of `tick_creature_entities` on several threads, with the result of one thread
//! (#14457): vanilla ticks the level's entities one after another, and here too each mob ticks
//! after every mob before it that it could have seen or touched.
//!
//! During the mob loop the level's blocks are read-only (a mob's block writes are events, applied
//! after the loop in order), players are read-only views, and a mob reaches the other mobs only
//! through the snapshot (`Seen`, read near itself or by id), its pushes, and the brain events that
//! write another mob by id. So the mobs split into islands: a mob's reach for the tick (how far it
//! can move, how far it reads others, who it is linked to by id) meets only mobs of its own island.
//! Each group of islands runs its mobs' turns in list order on its own thread
//! ([`super::mob_group::Group`]); the results merge back in list order.
//!
//! The one stream every mob may draw from is the level random: each group draws from a lane of an
//! [`OrderedDraws`], so a mob's first draw waits until every mob before it in the list has had its
//! turn, and the draws come out in the serial order (horizon-core `random/ordered.rs`). A lookup by
//! id of a mob in another group (a remembered mob far away) reads it as the serial loop would show
//! it: as it was before the tick when it comes later in the list, else once its turn is over.
//!
//! `HORIZON_PARALLEL_TICK=1` turns it on (off by default). In `verify`, one group runs on copies
//! as the reference for partitioning and merging.
//! The loop stays serial under `HORIZON_TEST_SEEDS`, with few ticking mobs,
//! when one island holds most of them, and while a native mod may hook a
//! mob's turn, as the build finds it (`horizon_mod_api_gen::mob_turn`), whenever a turn would
//! call back into the game ([`HostSerial`]), on a tick a lingering cloud doses mobs between their
//! turns (`potions/cloud_tick.rs`), while a fox may stop for a meal, which the game serves
//! between two turns, and on a tick a ravager roars, which flings mobs past any planned reach.
//! Everything else a mob can reach in its turn is in its reach: a pet's teleport to its owner, a
//! teleporting meal, a changed speed, a wither's head targets and a warden's suspects; a raid's
//! raiders share an island. How each bound is derived: `docs/mob-islands.md`.
//!
//! Whether a mob is loaded and ticking is decided at its turn, as the serial loop decides it, so
//! every mob is given a ticking mob's reach: one moved before its turn may tick where it was resting.
use super::mob_group::{Group, Shared, Start, Turns};
use super::*;
use horizon_client::{
    fast_hash::{FxHashMap, FxHashSet},
    join_seq::JoinList,
    mobs::{ForeignSeen, WhoLookup, leash, seen_grid::SeenGrid},
};
use horizon_core::{
    geometry::{Aabb, Axis},
    random::{LevelRandom, OrderedDraws},
};
use std::{
    cell::Cell,
    sync::{Arc, OnceLock},
};

/// Fewer ticking mobs than this tick serially: the plan would cost more than it saves.
const MIN_TICKING: usize = 256;
/// The plan's cell size, in blocks.
const CELL: f64 = 16.0;
/// The size of the cells the plan finds a column's boxes by ([`Cells`]), in blocks. Any size finds
/// every box that meets the one asked about, and each is then tested: a column's read, some 90
/// blocks wide, spans three or four of these a side where it would span six or seven of `CELL`,
/// and a column's bodies seldom span more than two.
const INDEX_CELL: f64 = 32.0;
/// Cell visits one plan may spend before the tick runs serially instead.
const PLAN_BUDGET: usize = 2_000_000;
/// The least a mob reads around itself: the widest fixed query box of the mob code (`others_near`
/// with 32 blocks), over any smaller follow range.
const MIN_SENSE: f64 = 32.0;
/// How far a reader of the village data (`village_sections`, `others_tickets`) can depend on a
/// villager's points of interest: `sections_to_village` looks up to seven sections away, plus the
/// candidate positions it tests (`land_random_pos` within 15 blocks).
const VILLAGE_SENSE: f64 = 7.0 * 16.0 + 32.0;
/// How far a villager can claim a new point of interest in one tick (the acquisition range,
/// `pois_in_range` radius 48): the points it may claim are the POI blocks within it, enumerated
/// from the world (`pois_in_block_box`), not the whole box around it, so a villager with no POI
/// block in range claims nothing and joins no reader. A reach too wide to enumerate (a
/// teleporting meal's fall) keeps the whole box instead.
const POI_CLAIM: f64 = 48.0;
/// Margin added to every reach.
const SLACK: f64 = 2.0;

#[cfg(test)]
thread_local! {
    /// A test's lanes, over the parallel tick's switch.
    static LANES: Cell<Option<usize>> = const { Cell::new(None) };
    /// The groups the last grouped loop ran in.
    static RAN: Cell<usize> = const { Cell::new(0) };
    static VERIFY: Cell<bool> = const { Cell::new(false) };
    static CHECK: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    static FAIL_THREADS: std::cell::RefCell<Option<FailThreads>> = const { std::cell::RefCell::new(None) };
    static FAIL_TURN: Cell<Option<usize>> = const { Cell::new(None) };
}

#[cfg(test)]
pub(super) type PassCapture = [(&'static str, String); 6];

#[cfg(test)]
thread_local! {
    static PASS_CAPTURES: std::cell::RefCell<Option<Vec<PassCapture>>> = const {
        std::cell::RefCell::new(None)
    };
}

#[cfg(test)]
pub(super) fn capture_pass(output: impl FnOnce() -> PassCapture) {
    PASS_CAPTURES.with(|captures| {
        if let Some(passes) = captures.borrow_mut().as_mut() {
            passes.push(output());
        }
    });
}

#[cfg(test)]
struct CapturePasses;

#[cfg(test)]
impl CapturePasses {
    fn begin() -> Self {
        PASS_CAPTURES.with(|captures| *captures.borrow_mut() = Some(Vec::new()));
        Self
    }

    fn finish(self) -> Vec<PassCapture> {
        PASS_CAPTURES.with(|captures| captures.borrow_mut().take().unwrap())
    }
}

#[cfg(test)]
impl Drop for CapturePasses {
    fn drop(&mut self) {
        PASS_CAPTURES.with(|captures| *captures.borrow_mut() = None);
    }
}

#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum FailAt {
    Spawn,
    Setup,
    Turn,
}

#[cfg(test)]
#[derive(Clone)]
struct FailThreads {
    at: FailAt,
    started: Arc<std::sync::Barrier>,
}

#[cfg(test)]
pub(super) fn inject_turn_failure(at: usize) {
    if FAIL_TURN.with(Cell::get) == Some(at) {
        panic!("injected mob turn failure");
    }
}

fn verifying() -> bool {
    #[cfg(test)]
    if VERIFY.with(Cell::get) {
        return true;
    }
    horizon_client::parallel::parallel_tick() == 2
}

/// Waiting lanes each need a runnable thread, not just a configured worker slot. Failure to
/// discover the hardware leaves the loop serial; the shared preparation pool is unaffected.
fn capped_lanes(requested: usize, hardware: Option<usize>) -> usize {
    requested.clamp(1, 8).min(hardware.unwrap_or(1).max(1))
}

/// Whether more than one lane is available to the grouped loop. `verify` uses one group as its
/// runtime reference. The `grouped_as_serial` tests exercise the game's borrowed loop.
pub(super) fn may_group() -> bool {
    lanes() > 1
}

/// Whether the serial loop's turns follow the islands' rules too, so that the path a tick takes
/// never shows: whenever the islands may run at all, and in a test that sets its lanes, the runs
/// on one lane included. Otherwise the serial loop is upstream's, and vanilla's.
pub(super) fn rules_apply() -> bool {
    #[cfg(test)]
    if LANES.with(Cell::get).is_some() {
        return true;
    }
    horizon_client::parallel::may_depart_from_vanilla()
}

/// The threads the loop may run on, capped at the machine's available parallelism and at the
/// tick's helpers ([`on_helpers`]).
fn lanes() -> usize {
    #[cfg(test)]
    if let Some(lanes) = LANES.with(Cell::get) {
        return on_helpers(capped_lanes(lanes, hardware()));
    }
    if !horizon_client::parallel::may_depart_from_vanilla() {
        return 1;
    }
    on_helpers(capped_lanes(horizon_client::parallel::lanes(), hardware()))
}

/// The machine's available parallelism, asked once: the standard library reads the cgroup's
/// quota files on every call, and the loop asks on every tick. It is the count fixed before
/// `HORIZON_TICK_CPU` pins this thread to one CPU (`horizon_threads::machine_threads`), where
/// `available_parallelism` would answer one.
fn hardware() -> Option<usize> {
    static HARDWARE: OnceLock<Option<usize>> = OnceLock::new();
    *HARDWARE.get_or_init(|| Some(horizon_threads::machine_threads()))
}

/// At most as many lanes as the tick's helpers and this thread: each lane runs on a thread of its
/// own while the others run (`parallel::helper_scope`).
fn on_helpers(lanes: usize) -> usize {
    if lanes < 2 {
        return lanes;
    }
    lanes.min(horizon_client::parallel::helpers() + 1)
}

/// Staged code can run in a turn independently of runtime subscriptions.
fn mods_hook_turns() -> bool {
    option_env!("HORIZON_MOB_TURN") == Some("hooked")
}

const MOB_TURN_HOOKS: &[mod_api::HookId] = include!(concat!(env!("OUT_DIR"), "/mob_turn_hooks.rs"));

/// Both global subscribers and scoped parts can run in a turn.
pub(super) fn listens_to_mob_turn() -> bool {
    !mod_api::__private::mods().is_empty()
        && MOB_TURN_HOOKS.iter().copied().any(|hook| {
            mod_api::__private::listened(hook) || mod_api::__private::has_part_hook(hook)
        })
}

/// The mobs of each group, by their place in the list, ascending.
pub(super) struct Plan {
    groups: Vec<Vec<usize>>,
}

impl Plan {
    /// The plan in at most `lanes` groups: the groups past them join the first ones in turn. A
    /// union of islands still holds every mob its mobs can reach, so the turns give the same
    /// result, on fewer threads.
    fn fit(mut self, lanes: usize) -> Self {
        let lanes = lanes.max(1);
        if self.groups.len() > lanes {
            for (k, extra) in self.groups.split_off(lanes).into_iter().enumerate() {
                self.groups[k % lanes].extend(extra);
            }
            for members in &mut self.groups {
                members.sort_unstable();
            }
        }
        self
    }
}

/// A test of a block column, made for one group's thread.
pub(super) type Columns = Box<dyn Fn(i32, i32) -> bool + Send>;

/// What the islands need from the game besides the loop's own state.
pub(super) struct Islands<'t> {
    /// The host's own player's UUID, when one is in the level (`Game::who_by_uuid`).
    pub uuid: Option<[i32; 4]>,
    /// A new entity-ticking test for a group's thread (`Game::entity_ticking_area`).
    pub ticking: &'t dyn Fn() -> Columns,
    /// A new test of the level's tick list for a group's thread (`Game::entity_tick_list_area`).
    pub listed: &'t dyn Fn() -> Columns,
    /// What keeps the tick serial on the game's side.
    pub host: HostSerial,
}

/// What on the game's side keeps a tick serial: the borrowed loop (`borrowed_tick.rs`) calls back
/// into the game for it, in a turn or between two, which no group can do.
#[derive(Default)]
pub(super) struct HostSerial {
    /// A listener can run in a turn, or the mobs' world calls into the game: its mod hooks
    /// and goal host, the asked events, the `MobDespawn` and `LivingChangeTarget` listeners, the
    /// entity section observers.
    pub hooks: bool,
    /// A mob rides below a vehicle that left the level, a vehicle was removed under its riders,
    /// or entities wait off the level: the borrowed loop settles them through the game.
    pub off_level: bool,
    /// Pushes kept from an aborted pass, which its mobs take at their turns.
    pub pending_pushes: bool,
    /// A fox may stop for a meal (`fox::may_reach_meal`): its turn pauses for the game to serve
    /// it (`TickProgress::Consumption`).
    pub meal: bool,
    /// A lingering cloud that joined before a mob doses mobs this tick: its dose, between two
    /// turns, reaches every mob in its box, whatever their island (`CloudDoses::between_turns`).
    pub cloud_doses: bool,
}

impl Islands<'_> {
    /// Whether the tick runs serially for a reason found without the plan, counted under its
    /// verdict: the caller asks before it builds what the plan reads.
    pub(super) fn serial_now(&self, mobs: &[Mob]) -> bool {
        match self.early(mobs) {
            Some(verdict) => {
                verdict.record(&Census::default());
                true
            }
            None => false,
        }
    }

    fn early(&self, mobs: &[Mob]) -> Option<Verdict> {
        if lanes() < 2 {
            return Some(Verdict::OneLane);
        }
        if mods_hook_turns() {
            return Some(Verdict::ModsHookTurns);
        }
        if mobs.len() < MIN_TICKING {
            return Some(Verdict::FewMobs);
        }
        if horizon_client::random_source::repeating_per_thread() {
            return Some(Verdict::RepeatingSeeds);
        }
        if self.host.hooks {
            return Some(Verdict::HostHooks);
        }
        if self.host.off_level {
            return Some(Verdict::OffLevel);
        }
        if self.host.pending_pushes {
            return Some(Verdict::PendingPushes);
        }
        // A content mod's effect ticks through the native mods (`ModEffectTicks`), which run
        // only on the server thread.
        if !mod_api::__private::mods().is_empty()
            && mobs.iter().any(|m| {
                m.extra
                    .effects
                    .iter()
                    .any(|e| horizon_client_core::potions::is_mod_effect(e.id))
            })
        {
            return Some(Verdict::ModEffect);
        }
        if self.host.meal {
            return Some(Verdict::Meal);
        }
        if self.host.cloud_doses {
            return Some(Verdict::CloudDoses);
        }
        // A roar flings the mobs around it by `4 / d` blocks a tick, and those whose turns come
        // after it move by that at once: no reach planned from their velocity holds it.
        if mobs
            .iter()
            .any(horizon_client::mobs::ravager::roars_this_tick)
        {
            return Some(Verdict::Roar);
        }
        None
    }

    /// The groups this tick's mobs run in; None when the loop runs serially.
    pub(super) fn plan(
        &self,
        mobs: &[Mob],
        snapshot: &[Seen],
        turns: &Turns,
        start: &Start,
    ) -> Option<Plan> {
        if self.serial_now(mobs) {
            return None;
        }
        let lanes = lanes();
        // Where an owner stands: the players a pet can see this tick.
        let players: Vec<([i32; 4], Vec3)> = start
            .player
            .iter()
            .chain(start.guests.iter().map(|g| &g.1))
            .map(|p| (p.uuid, p.position))
            .collect();
        horizon_client::spans::time("islands_plan", || {
            let reaches = horizon_client::spans::time("islands_plan_reach", || {
                reaches_why(mobs, snapshot, turns, &players)
            });
            let list = match reaches {
                Ok(list) => list,
                Err(bad) => {
                    bad.verdict.record(&Census::default());
                    bad.log();
                    return None;
                }
            };
            let mut census = Census::default();
            let plan = islands_why(&list, lanes, &mut census);
            match plan {
                Ok(plan) => {
                    Verdict::Grouped.record(&census);
                    Some(plan)
                }
                Err(verdict) => {
                    verdict.record(&census);
                    None
                }
            }
        })
    }

    /// The loop's turns in the plan's groups, each on its own thread, put back together as the
    /// serial loop's one group would have left them. The groups take the mobs out of `mobs` and
    /// put them all back into it in the list's order, as far as their turns got, also when a
    /// turn panics (before the panic goes on); the group returned holds the rest, without mobs.
    pub(super) fn run(
        &self,
        plan: Plan,
        mobs: &mut Vec<Mob>,
        snapshot: Vec<Seen>,
        mut start: Start,
        turns: &mut Turns,
        shared: &Shared,
    ) -> Group {
        use horizon_client::random_source;
        // `verify`: allocate seeds only in the serial copy, replay them in the grouped copy.
        // Neither the global counter nor the client threads' clock/seed policy is changed.
        let serial = verifying().then(|| {
            let mut serial = Group::new(mobs.clone(), snapshot.clone(), start.clone());
            let (_, seeds) = random_source::record_seeds(|| serial.run(turns, shared, None));
            turns.cached_difficulty = None;
            (serial, seeds)
        });
        let setup = horizon_client::spans::guard("islands_setup");
        // Each lane runs on a thread of its own while the others run.
        let plan = plan.fit(horizon_client::parallel::helpers() + 1);
        let n = mobs.len();
        let lanes = plan.groups.len();
        let draws = OrderedDraws::new(&start.random, lanes);
        // The whole list's grid, as each group's must answer.
        let whole = SeenGrid::bounds_of(snapshot.iter().map(|s| s.bounds));
        // Each group takes its mobs out of the list in one pass, and they go back at the end, into
        // the list's own buffer.
        let mut lane_of = vec![usize::MAX; n];
        for (lane, members) in plan.groups.iter().enumerate() {
            for &k in members {
                assert_eq!(lane_of[k], usize::MAX, "a mob is in one group");
                lane_of[k] = lane;
            }
        }
        assert!(lane_of.iter().all(|&l| l < lanes), "every mob has a group");
        // Straight into each group's own list, the one its turns run on.
        let mut taken: Vec<JoinList<Mob>> = plan
            .groups
            .iter()
            .map(|members| JoinList::with_capacity(members.len()))
            .collect();
        for (m, &lane) in mobs.drain(..).zip(&lane_of) {
            taken[lane].push(m);
        }
        let mut groups: Vec<Group> = plan
            .groups
            .into_iter()
            .zip(taken)
            .enumerate()
            .map(|(lane, (members, group_mobs))| {
                // Its snapshot entries, their indexes, its bindings and its death marks are made
                // on its own lane, before its turns (`Group::prepare`).
                let group_start = Start {
                    events: Vec::new(),
                    random: LevelRandom::for_level(draws.lane(lane)),
                    guests: start.guests.clone(),
                    player: start.player.clone(),
                    bindings: FxHashMap::default(),
                    died: FxHashSet::default(),
                    ticked: FxHashSet::default(),
                };
                let mut group = Group::of_list(group_mobs, Vec::new(), group_start);
                group.global = members;
                group
            })
            .collect();
        #[cfg(test)]
        RAN.with(|r| r.set(lanes));
        let mut board = Board::new(snapshot, &groups, Arc::clone(&draws));
        drop(setup);
        let lanes_span = horizon_client::spans::guard("islands_lanes");
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let board = &board;
            let prepare = |g: &mut Group| {
                g.prepare(&board.frozen, whole, &start.bindings, &start.died);
            };
            self.run_threads(
                &mut groups,
                board,
                &prepare,
                turns,
                shared,
                serial.as_ref().map(|s| &s.1),
            )
        }));
        drop(lanes_span);
        if let Err(payload) = ran {
            in_list_order(groups, n, mobs);
            std::panic::resume_unwind(payload);
        }
        let _merge = horizon_client::spans::guard("islands_merge");
        // Each mob's entries, in list order: the turns' ranges in its group.
        let mut place = vec![(0u32, 0u32); n];
        for (gi, g) in groups.iter().enumerate() {
            for (li, &k) in g.global.iter().enumerate() {
                place[k] = (gi as u32, li as u32);
            }
        }
        let mut keep = Vec::with_capacity(n);
        let (mut dead, mut corpses, mut gone, mut guest_events) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        // Moved, not copied: a group's turns come in list order, so its entries are taken in the
        // order they were made.
        let mut entries: Vec<_> = groups
            .iter_mut()
            .map(|g| {
                (
                    std::mem::take(&mut g.events).into_iter(),
                    std::mem::take(&mut g.dead).into_iter(),
                    std::mem::take(&mut g.corpses).into_iter(),
                    std::mem::take(&mut g.gone).into_iter(),
                    std::mem::take(&mut g.guest_events).into_iter(),
                )
            })
            .collect();
        for &(gi, li) in &place {
            let (g, li) = (&groups[gi as usize], li as usize);
            keep.push(g.keep[li]);
            let from = if li == 0 { [0; 5] } else { g.ends[li - 1] };
            let to = g.ends[li];
            let (e, len) = (&mut entries[gi as usize], |k: usize| to[k] - from[k]);
            start.events.extend(e.0.by_ref().take(len(0)));
            dead.extend(e.1.by_ref().take(len(1)));
            corpses.extend(e.2.by_ref().take(len(2)));
            gone.extend(e.3.by_ref().take(len(3)));
            guest_events.extend(e.4.by_ref().take(len(4)));
        }
        let mut pushes = horizon_client::mobs::PendingPushes::default();
        let mut credit_expired = Vec::new();
        for g in &mut groups {
            credit_expired.append(&mut g.credit_expired);
            // Each member's binding and death mark as its group left them.
            for m in g.mobs.iter() {
                match g.bindings.get(&m.id) {
                    Some(&conn) => start.bindings.insert(m.id, conn),
                    None => start.bindings.remove(&m.id),
                };
                if g.died.contains(&m.id) {
                    start.died.insert(m.id);
                } else {
                    start.died.remove(&m.id);
                }
            }
            start.ticked.extend(g.ticked.iter().copied());
            pushes.append(std::mem::take(&mut g.pushes));
            // A later turn can also update an earlier member's snapshot (brain events), so
            // merge the final group entries rather than only its turn-time publications.
            for (&at, seen) in g.global.iter().zip(std::mem::take(&mut g.snapshot)) {
                board.frozen[at] = seen;
            }
        }
        let Board { frozen, .. } = board;
        // The mobs stay in the rows, which the caller puts back into its pass: moved into a list
        // of the result's own, they would only be moved out of it again.
        in_list_order(groups, n, mobs);
        let mut merged = Group::new(
            Vec::new(),
            Vec::new(),
            Start {
                random: LevelRandom::for_level(draws.finish()),
                ..start
            },
        );
        (merged.keep, merged.pushes, merged.snapshot) = (keep, pushes, frozen);
        (merged.dead, merged.corpses, merged.gone) = (dead, corpses, gone);
        merged.guest_events = guest_events;
        merged.credit_expired = credit_expired;
        if let Some((serial, seeds)) = serial {
            let diff = difference(&serial, &merged, mobs.as_slice())
                .or_else(|| (!seeds.complete()).then(|| "new RNG allocation counts differ".into()));
            report_check(diff, lanes);
        }
        merged
    }

    /// Run `groups` at once, the first on this thread and each other on a helper of the tick's
    /// pool (`parallel::helper_scope`: no thread starts), each with this thread's level,
    /// `tnt_explodes` rule and tick profiler sampling. Their world is `turns.base` without its
    /// hooks into the game, which can't leave this thread: native mod effects (no mob carries a
    /// content mod's effect while mods are loaded) and the UUID lookup ([`LoopLookup`], the same
    /// answers). The helpers' sampled costs join this thread's sums. A lane waits for the lanes
    /// before it, so each needs a thread while the others run: a plan never has more groups than
    /// the pool has helpers, plus this thread ([`Plan::fit`]). Each lane first makes its group's
    /// part of the snapshot (`prepare`), and drops what only the turns read after them.
    fn run_threads(
        &self,
        groups: &mut [Group],
        board: &Board,
        prepare: &(dyn Fn(&mut Group) + Sync),
        turns: &Turns,
        shared: &Shared,
        seeds: Option<&Arc<horizon_client::random_source::SeedReplay>>,
    ) {
        let inherited = horizon_client::random_source::seed_replay();
        let seeds = seeds.or(inherited.as_ref());
        let level = horizon_client::block_contact::current_level();
        let tnt = horizon_client::mobs::sulfur_cube::tnt_explodes();
        let rebuild = super::prep::hookless(turns.base);
        let (nearest, single_player) = (turns.nearest, turns.single_player);
        let (difficulty, moon, lazy) = (turns.difficulty, turns.moon, turns.lazy);
        let lookup = LoopLookup(self.uuid);
        let canceled = turns.canceled;
        let sampling = super::super::tick_profile::sampling();
        let run = |g: &mut Group, (ticking, listed): (Columns, Columns)| {
            prepare(g);
            let foreign = Foreign {
                board,
                reader: Cell::new(0),
            };
            let mut base = rebuild();
            base.who_lookup = Some(&lookup);
            base.foreign = Some(&foreign);
            let mut turns = Turns {
                base: &base,
                ticking: &*ticking,
                listed: &*listed,
                lazy,
                nearest,
                single_player,
                canceled: &|id| canceled(id),
                difficulty,
                moon,
                cached_difficulty: None,
                cached_moon: Vec::new(),
            };
            if let Some(seeds) = seeds {
                horizon_client::random_source::replay_seeds(Arc::clone(seeds), || {
                    g.run(&mut turns, shared, Some(&foreign));
                });
            } else {
                g.run(&mut turns, shared, Some(&foreign));
            }
            g.release();
        };
        let areas: Vec<_> = groups
            .iter()
            .map(|_| ((self.ticking)(), (self.listed)()))
            .collect();
        let mut parts = groups.iter_mut().zip(areas);
        let (first, first_areas) = parts.next().expect("a plan has groups");
        // The helpers' sampled costs, added to this thread's once every lane is done.
        let helped = std::sync::Mutex::new(Vec::new());
        #[cfg(test)]
        let failure = FAIL_THREADS.with(|f| f.borrow().clone());
        horizon_client::parallel::helper_scope(|s| {
            // Guards for every lane not yet handed to a helper live inside the scope's callback:
            // a panic before a lane is handed drops its guard, so the lanes already running stop
            // waiting for it before the scope waits for them.
            let first_done = first.random.lane_done();
            let pending: Vec<_> = parts
                .map(|(g, areas)| {
                    let done = g.random.lane_done();
                    (g, areas, done)
                })
                .collect();
            for (g, areas, done) in pending {
                let (run, helped) = (&run, &helped);
                #[cfg(test)]
                let failure = failure.clone();
                #[cfg(test)]
                if let Some(failure) = &failure
                    && failure.at == FailAt::Spawn
                    && g.global[0] == 2
                {
                    // The first helper has reached its RNG request while the server lane and
                    // this later lane have not started: fail before this lane is handed out.
                    failure.started.wait();
                    panic!("injected failure before a lane is handed to a helper");
                }
                s.spawn(move |_| {
                    let _done = done;
                    // The pool's threads outlive a test's injected failure.
                    #[cfg(test)]
                    let _clear = ClearFailTurn;
                    #[cfg(test)]
                    if let Some(failure) = &failure
                        && g.global[0] == 1
                    {
                        match failure.at {
                            FailAt::Setup => panic!("injected worker setup failure"),
                            FailAt::Turn => FAIL_TURN.with(|f| f.set(Some(1))),
                            FailAt::Spawn => {
                                use horizon_core::random::RandomSource;
                                g.random.begin_item(1);
                                failure.started.wait();
                                g.random.next_long();
                                g.random.end_item();
                            }
                        }
                    }
                    let _lent = OnHelper::take(tnt, sampling);
                    horizon_client::block_contact::in_level(level, || run(g, areas));
                    let costs = super::super::tick_profile::end_helper();
                    helped
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push(costs);
                });
            }
            run(first, first_areas);
            drop(first_done);
        });
        let helped = helped
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for costs in helped {
            super::super::tick_profile::merge(costs);
        }
    }
}

/// Every mob of `groups` back in its place in `list`, empty and `n` long once refilled, as its
/// group's turns left it: a group's mobs are in list order, so one pass over the list takes each
/// from its group.
fn in_list_order(groups: Vec<Group>, n: usize, list: &mut Vec<Mob>) {
    let mut lane_of = vec![usize::MAX; n];
    for (lane, g) in groups.iter().enumerate() {
        for &at in &g.global {
            lane_of[at] = lane;
        }
    }
    let mut mobs: Vec<_> = groups.into_iter().map(|g| g.mobs.into_iter()).collect();
    list.extend(lane_of.into_iter().map(|lane| {
        mobs.get_mut(lane)
            .and_then(Iterator::next)
            .expect("every mob comes back from its group")
    }));
}

/// What a helper of the tick's pool takes from the server thread for a group's turns: the
/// level's `tnt_explodes` rule and the profiler's sampling. When the group is done, also by a
/// panic, the helper's own rule comes back and its sampling and sampler context end: the pool's
/// threads go on to the tick's other phases.
struct OnHelper {
    tnt: bool,
}

impl OnHelper {
    fn take(tnt: bool, sampling: u8) -> Self {
        let own = horizon_client::mobs::sulfur_cube::tnt_explodes();
        horizon_client::mobs::sulfur_cube::set_tnt_explodes(tnt);
        super::super::tick_profile::begin_helper(sampling);
        Self { tnt: own }
    }
}

impl Drop for OnHelper {
    fn drop(&mut self) {
        if std::thread::panicking() {
            // The group's sampled costs go with its panic.
            let _ = super::super::tick_profile::end_helper();
        }
        horizon_threads::work::clear_work();
        horizon_client::mobs::sulfur_cube::set_tnt_explodes(self.tnt);
    }
}

/// Clears a helper's injected turn failure when its group is done.
#[cfg(test)]
struct ClearFailTurn;

#[cfg(test)]
impl Drop for ClearFailTurn {
    fn drop(&mut self) {
        FAIL_TURN.with(|f| f.set(None));
    }
}

/// What one mob can reach this tick, for the plan.
#[derive(Clone, Debug)]
struct Reach {
    /// Its feet's column.
    at: (f64, f64),
    /// Whether it ticks as the loop starts: its island's weight.
    ticking: bool,
    /// Its body, grown by the most it can move.
    body: Aabb,
    /// What its tick reads around itself.
    sense: Aabb,
    /// The villagers' points of interest its tick reads.
    village_reads: Option<Aabb>,
    /// A villager's claims, and the ones it may make this tick.
    claims: Option<Aabb>,
    id: u32,
    /// The mobs it can reach by id at any distance.
    links: Vec<u32>,
    /// Its raid: a raid's raiders order their hurts across the raid (`raider::next_hurt_seq`).
    raid: Option<i32>,
    /// Where a teleport can take it far from `body` (a pet to its owner, a leashed cat to its
    /// holder, a mob outside the world border to its edge), and what it reads there.
    away: Vec<Away>,
}

/// A mob's reach at a place it can teleport to, apart from where it stands: planned as one more
/// mob of its island standing there.
#[derive(Clone, Debug)]
struct Away {
    at: (f64, f64),
    body: Aabb,
    sense: Aabb,
    village_reads: Option<Aabb>,
}

/// The farthest a mob of `species` can be moved in one tick besides its motion: a teleport.
fn jump(species: Species) -> f64 {
    match species {
        // Enderman.teleport: up to 32 blocks on each axis.
        Species::Enderman => 33.0,
        // Shulker.teleportSomewhere: within 8.
        Species::Shulker => 9.0,
        _ => 0.0,
    }
}
/// [`jump`], once for each teleport the turn of `m` can hold: an enderman that is hurt in its turn
/// may go away twice in it (`enderman::most_teleports`), a calm one only once.
fn jumps(species: Species, m: &Mob, turns: &Turns) -> f64 {
    let times = if species == Species::Enderman {
        horizon_client::mobs::enderman::most_teleports(m, turns.base)
    } else {
        1
    };
    f64::from(times) * jump(species)
}
/// How far a cat's morning gift can land it from the block it hops around, on each horizontal axis
/// (`CatRelaxOnOwnerGoal.giveMorningGift`): 5 blocks from that block's corner. It hops around its
/// own block, or its lead holder's while leashed ([`holder_places`]), then drops to the ground.
const GIFT_HOP: f64 = 6.0;
/// Where the holder of `m`'s lead can stand when `m` has its turn: a mob may have had its own
/// first; players, boats and knots do not move during the loop.
fn holder_places(m: &Mob, mobs: &[Mob], turns: &Turns, owners: &[([i32; 4], Vec3)]) -> Vec<Aabb> {
    let around = |at: Vec3, by: f64| grow(Aabb::new(at, at), by);
    match m.extra.leash {
        None => Vec::new(),
        Some(leash::Holder::Player) => owners
            .iter()
            .filter(|p| m.extra.leash_player.is_none_or(|uuid| uuid == p.0))
            .map(|p| around(p.1, 0.0))
            .collect(),
        Some(leash::Holder::Mob(id)) => mobs
            .iter()
            .find(|o| o.id == id)
            .map(|o| {
                let motion = 2.0 * o.velocity.length_squared().sqrt()
                    + jumps(o.species(), o, turns)
                    + locomotion(o).unwrap_or(0.0)
                    + SLACK;
                around(o.position, motion)
            })
            .into_iter()
            .collect(),
        Some(holder) => leash::holder_state(turns.base, holder)
            .map(|h| around(h.position, SLACK))
            .into_iter()
            .collect(),
    }
}
/// Where a random teleport puts a mob whose landing would be in `body` but outside the world
/// border: its target is clamped into the border first (`living::random_teleport`), however far
/// that is. None while the border holds all of `body`.
fn clamped_to_border(body: Aabb, turns: &Turns) -> Option<Aabb> {
    let [x0, z0, x1, z1] = turns.base.border?.bounds(0.0);
    let (lo, hi) = (body.min_position(), body.max_position());
    if lo.x >= x0 && lo.z >= z0 && hi.x <= x1 && hi.z <= z1 {
        return None;
    }
    let clamp = |v: f64, low: f64, high: f64| v.min(high).max(low);
    Some(Aabb::new(
        Vec3::new(clamp(lo.x, x0, x1), lo.y, clamp(lo.z, z0, z1)),
        Vec3::new(clamp(hi.x, x0, x1), hi.y, clamp(hi.z, z0, z1)),
    ))
}
/// The widest `TeleportRandomly` diameter of the items `m` holds in either hand (a used item is
/// always one of them), whatever its species: a mob that finishes eating one (`Fox.aiStep` today)
/// lands within half of it on each axis, then drops to the ground. None when it holds none; a
/// diameter that isn't finite is returned as it is, and keeps the tick serial.
fn teleport_consumable(m: &Mob, items: &horizon_client::items::Items) -> Option<f64> {
    use horizon_items::equipment::{MAINHAND, OFFHAND};
    // A fox eats a stack, whose own `consumable` component may replace its item's.
    [MAINHAND, OFFHAND]
        .into_iter()
        .filter_map(|slot| m.extra.slot_stack(slot))
        .filter_map(|stack| stack.consumable(items.items.get(&stack.item)))
        .flat_map(|c| &c.effects)
        .filter_map(|e| match e {
            horizon_client::items::ConsumeEffect::TeleportRandomly(t) => {
                Some(f64::from(t.diameter).abs())
            }
            _ => None,
        })
        .reduce(|a, b| if a.is_nan() || a > b { a } else { b })
}
/// Mobs whose tick may read every villager's points of interest (`village_sections`,
/// `others_tickets`) on a tick where night goals give up if `bright`
/// (`undead::bright_for_night_goals` of the tick's world, the same for every turn): the villagers,
/// iron golems and foxes always; the zombies, husks and zombie villagers only when not `bright`,
/// as their one reader, `undead::MoveThroughVillage`, is a night goal whose `can_use` gives up
/// before it reads (and whose `can_continue`, `start` and `stop` never read). No goal of a drowned
/// or a zombified piglin reads them: their goal sets have no `MoveThroughVillage`. The audit is in
/// `docs/mob-islands.md`.
fn reads_villages(species: Species, bright: bool) -> bool {
    match species {
        Species::Villager | Species::IronGolem | Species::Fox => true,
        Species::Zombie | Species::ZombieVillager | Species::Husk => !bright,
        _ => false,
    }
}
fn grow(b: Aabb, by: f64) -> Aabb {
    b.inflate(Vec3::new(by, by, by))
}
fn point_box(p: [i32; 3]) -> Aabb {
    let v = Vec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
    Aabb::new(v, Vec3::new(v.x + 1.0, v.y + 1.0, v.z + 1.0))
}
fn union_box(a: Aabb, b: Aabb) -> Aabb {
    let axes = [Axis::X, Axis::Y, Axis::Z];
    let [x0, y0, z0] = axes.map(|axis| a.min(axis).min(b.min(axis)));
    let [x1, y1, z1] = axes.map(|axis| a.max(axis).max(b.max(axis)));
    Aabb::new(Vec3::new(x0, y0, z0), Vec3::new(x1, y1, z1))
}

/// The largest `speedModifier` a vanilla goal or behaviour hands the move control: a husk's spear
/// charge on a camel husk (`SpearUseGoal`, 4.0); the others are at most 3.0 (a goat's ram). The
/// audit is in `docs/mob-islands.md`.
const MAX_SPEED_MODIFIER: f64 = 4.0;

/// Whether `m` moves as its type does: its own and its effective movement speed, jump strength and
/// flying speed are its type's, and no effect changes them. The `2 * |v| + SLACK` reach is set for
/// those; [`locomotion`] bounds the others.
fn default_locomotion(m: &Mob) -> bool {
    use horizon_client::mobs::finalize::{Attr, value};
    m.attrs.speed == m.kind.speed
        && m.movement_speed() == m.kind.speed
        && m.attrs.jump_strength == m.kind.jump_strength
        && value(m, Attr::FlyingSpeed) == m.kind.flying_speed
        && !m.extra.effects.iter().any(|e| {
            matches!(
                e.id,
                "minecraft:speed"
                    | "minecraft:slowness"
                    | "minecraft:jump_boost"
                    | "minecraft:dolphins_grace"
            )
        })
}

/// The most `m`'s own locomotion can add to how far it moves in one turn, when it isn't its type's
/// ([`default_locomotion`]: 0). Derived in `docs/mob-islands.md`: every `moveRelative` adds at most
/// its speed argument to the velocity, which is the move control's `speed` (a goal's speed
/// modifier times the movement or flying speed attribute), the type's air speed or a constant of
/// at most 0.1; a jump sets the vertical velocity to the jump power; a ridden mob's jump or dash
/// adds its push. Each speed is taken unslowed and at its highest for the turn, since an effect
/// can end, or a witch drink Swiftness, before the mob moves. None when a value isn't finite.
fn locomotion(m: &Mob) -> Option<f64> {
    use horizon_client::mobs::finalize::{Attr, value};
    if default_locomotion(m) {
        return Some(0.0);
    }
    let effects = || m.extra.effects.iter().map(|e| (e.id, e.amplifier));
    // Speed: +20% a level (an amplifier below 0 slows, and is left out).
    let swift = effects()
        .filter(|e| e.0 == "minecraft:speed")
        .map(|e| (1.0 + 0.2 * f64::from(e.1.saturating_add(1))).max(1.0))
        .product::<f64>()
        * if m.species() == Species::Witch {
            1.2
        } else {
            1.0
        };
    // `Mob.movement_speed` without what only slows it (Slowness, a drinking witch, a cold
    // strider), with an enderman's anger and sprinting, which can start in the turn.
    let walk = (m.attrs.speed.abs().max(m.kind.speed.abs())
        + if m.species() == Species::Enderman {
            f64::from(0.15f32)
        } else {
            0.0
        })
        * m.speed_bonus().abs().max(1.0)
        * (1.0 + f64::from(0.3f32))
        * swift;
    let walk = walk.max(value(m, Attr::MovementSpeed).abs());
    let fly = value(m, Attr::FlyingSpeed)
        .abs()
        .max(m.kind.flying_speed.abs());
    let modifier = MAX_SPEED_MODIFIER
        .max(m.ai.mov.speed_modifier.abs())
        .max(m.ai.nav.speed_modifier.abs());
    // The move control's speed this turn, or the one it left last turn.
    let speed = (modifier * walk.max(fly)).max(f64::from(m.ai.speed).abs());
    // One `moveRelative` of travel, and one more of a jump (a rabbit's hop) or a swimmer's climb.
    let push = speed.max(f64::from(m.kind.air_speed).abs()).max(0.1);
    let boost = effects()
        .filter(|e| e.0 == "minecraft:jump_boost")
        .map(|e| 0.1 * f64::from(e.1.saturating_add(1)))
        .fold(0.0, f64::max);
    let jump = value(m, Attr::JumpStrength)
        .abs()
        .max(m.attrs.jump_strength.abs())
        .max(m.kind.jump_strength.abs())
        + boost;
    // A ridden camel's dash: 22.2222 times its movement speed along its look, and 1.4285 times
    // its jump power up (`Camel.executeRidersJump`).
    let dash = if matches!(m.species(), Species::Camel | Species::CamelHusk) {
        22.2222 * walk + 1.4285 * jump
    } else {
        0.0
    };
    // A ridden horse's jump pushes 0.4 forward, a sprinting jump 0.2.
    let reach = 2.0 * push + dash + 0.4 + 0.2 + jump;
    reach.is_finite().then_some(reach)
}

/// Where a teleport to its owner can put a pet (`tame::teleport_to_owner`): a block within 3 of the
/// owner's on each horizontal axis and 1 vertically, the pet's feet at its bottom centre. `owners`
/// are the players a pet can see this tick that the owner can be (`tame::owned_by`).
fn owner_destinations(m: &Mob, owners: &[([i32; 4], Vec3)]) -> Option<Aabb> {
    m.extra.owner?;
    let (half, height) = (f64::from(m.width()) / 2.0, f64::from(m.height()));
    owners
        .iter()
        .filter(|p| horizon_client::mobs::tame::owned_by(m.extra.owner, p.0))
        .map(|&(_, at)| {
            let (x, y, z) = (at.x.floor(), at.y.floor(), at.z.floor());
            Aabb::new(
                Vec3::new(x - 3.0 + 0.5 - half, y - 1.0, z - 3.0 + 0.5 - half),
                Vec3::new(x + 3.0 + 0.5 + half, y + 1.0 + height, z + 3.0 + 0.5 + half),
            )
        })
        .reduce(union_box)
}

/// The mob ids a warden's state keeps, whatever holds them: its anger's suspects, its brain's
/// memories (attack and roar targets, the nearest attackable, the mobs it sees, its look target),
/// the attackers its hurt noted and the vibration it waits on. It reads and angers them by id at
/// any distance. Read from the state's `Debug` form so that a field added later is covered too:
/// an id that isn't a mob of the list joins nothing.
fn warden_links(m: &Mob, links: &mut Vec<u32>) {
    let Some(state) = &m.extra.warden else {
        return;
    };
    let text = format!("{state:?}");
    let mut rest = text.as_str();
    while let Some(at) = rest.find("Mob(") {
        rest = &rest[at + 4..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if let Ok(id) = rest[..digits].parse() {
            links.push(id);
        }
    }
}

/// Each mob's reach; None when a value is not finite or the lists don't match. Changes to movement,
/// reads or cross-mob writes require a conservative reach and a behavioral regression; verify is
/// no safety net. `owners`: each player a mob can see this tick, by UUID, where it stands.
#[cfg(test)]
fn reaches(
    mobs: &[Mob],
    snapshot: &[Seen],
    turns: &Turns,
    owners: &[([i32; 4], Vec3)],
) -> Option<Vec<Reach>> {
    reaches_why(mobs, snapshot, turns, owners).ok()
}

/// The mob whose reach has no finite bound, and which bound: one such mob keeps every mob of the
/// level serial, so a capture names it (the `mob_islands.ticks` verdict, and a log line).
struct Unbounded {
    verdict: Verdict,
    /// The mob's id, species and where it is, or nothing for the lists' lengths.
    mob: Option<(u32, String, Vec3, Vec3)>,
}

impl Unbounded {
    fn of(verdict: Verdict, m: &Mob, id: u32) -> Self {
        Self {
            verdict,
            mob: Some((id, format!("{:?}", m.species()), m.position, m.velocity)),
        }
    }

    /// Logs the mob, at most once a minute.
    fn log(&self) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static LAST: AtomicU64 = AtomicU64::new(0);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let last = LAST.load(Ordering::Relaxed);
        if now < last.saturating_add(60)
            || LAST
                .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
                .is_err()
        {
            return;
        }
        match &self.mob {
            Some((id, species, at, v)) => log::warn!(
                "mob islands: mob {id} ({species}) at ({:.1}, {:.1}, {:.1}) with velocity \
                 ({:.3}, {:.3}, {:.3}) keeps every mob of the level serial: {}",
                at.x,
                at.y,
                at.z,
                v.x,
                v.y,
                v.z,
                self.verdict.label()
            ),
            None => log::warn!(
                "mob islands: the mobs and their snapshot differ in length, so the tick runs serially"
            ),
        }
    }
}

/// [`reaches`], with the mob and the bound that kept it from being one.
fn reaches_why(
    mobs: &[Mob],
    snapshot: &[Seen],
    turns: &Turns,
    owners: &[([i32; 4], Vec3)],
) -> std::result::Result<Vec<Reach>, Unbounded> {
    if mobs.len() != snapshot.len() {
        return Err(Unbounded {
            verdict: Verdict::UnboundedLists,
            mob: None,
        });
    }
    let bright = horizon_client::mobs::undead::bright_for_night_goals(turns.base);
    let mut out = Vec::with_capacity(mobs.len());
    let mut villagers: Vec<usize> = Vec::new();
    for (m, s) in mobs.iter().zip(snapshot) {
        if !(m.position.x.is_finite() && m.position.y.is_finite() && m.position.z.is_finite())
            || !(m.velocity.x.is_finite() && m.velocity.y.is_finite() && m.velocity.z.is_finite())
        {
            return Err(Unbounded::of(Verdict::UnboundedState, m, s.id));
        }
        let (bx, bz) = (m.position.x.floor() as i32, m.position.z.floor() as i32);
        let v = m.velocity;
        // A meal that teleports: half its diameter on each axis (and the block it rounds to).
        let meal = match turns
            .base
            .items
            .and_then(|items| teleport_consumable(m, items))
        {
            Some(d) if !d.is_finite() => {
                return Err(Unbounded::of(Verdict::UnboundedMeal, m, s.id));
            }
            Some(d) => Some(d / 2.0 + 1.0),
            None => None,
        };
        // A tame cat may leave its owner's bed in this turn, and a gift with it.
        let gift = s.species == Species::Cat && m.extra.tame;
        let motion = 2.0 * (v.x * v.x + v.y * v.y + v.z * v.z).sqrt()
            + jumps(s.species, m, turns)
            + meal.unwrap_or(0.0)
            + if gift { GIFT_HOP } else { 0.0 }
            + locomotion(m).ok_or_else(|| Unbounded::of(Verdict::UnboundedLocomotion, m, s.id))?
            + SLACK;
        let mut body = grow(s.bounds, motion);
        // Endermen, teleporting meals and cats with a gift search down to the world's bottom.
        let drops = meal.is_some() || gift || s.species == Species::Enderman;
        let to_floor = |b: Aabb| {
            let floor = f64::from(i32::MIN);
            union_box(
                b,
                Aabb::new(
                    Vec3::new(b.min(Axis::X), floor, b.min(Axis::Z)),
                    Vec3::new(b.max(Axis::X), floor + 1.0, b.max(Axis::Z)),
                ),
            )
        };
        if drops {
            body = to_floor(body);
        }
        let sense_range = m.attrs.follow_range.max(MIN_SENSE) + SLACK;
        // The other places a teleport can put it: a pet's near its owner, a cat's gift near its
        // lead holder, and the edge of the world border for one that lands outside of it.
        let mut places: Vec<Aabb> = owner_destinations(m, owners).into_iter().collect();
        if gift && m.extra.leash.is_some() {
            let hop = GIFT_HOP + f64::from(m.width());
            let held = holder_places(m, mobs, turns, owners);
            places.extend(held.into_iter().map(|at| to_floor(grow(at, hop))));
        }
        if drops {
            let outside: Vec<Aabb> = std::iter::once(body)
                .chain(places.iter().copied())
                .filter_map(|b| clamped_to_border(b, turns))
                .map(|b| grow(b, f64::from(m.width())))
                .collect();
            places.extend(outside);
        }
        // It moves on from there in the same turn.
        let away = places
            .into_iter()
            .map(|place| {
                let body = grow(place, motion);
                let centre = |axis| (body.min(axis) + body.max(axis)) / 2.0;
                Away {
                    at: (centre(Axis::X), centre(Axis::Z)),
                    body,
                    sense: grow(body, sense_range),
                    village_reads: reads_villages(s.species, bright)
                        .then(|| grow(body, VILLAGE_SENSE)),
                }
            })
            .collect();
        // The points of interest it already holds; the ones it may claim this tick are
        // added below, once per column of villagers.
        let claims = if s.species == Species::Villager {
            [s.job, s.bed, s.potential_job, s.meeting]
                .into_iter()
                .flatten()
                .fold(None, |b: Option<Aabb>, p| {
                    Some(b.map_or_else(|| point_box(p), |b| union_box(b, point_box(p))))
                })
        } else {
            None
        };
        if s.species == Species::Villager {
            villagers.push(out.len());
        }
        let mut links: Vec<u32> = [
            match s.target {
                Some(Who::Mob(id)) => Some(id),
                _ => None,
            },
            match s.hurt_by {
                Some((Who::Mob(id), _)) => Some(id),
                _ => None,
            },
            match s.leash {
                Some(leash::Holder::Mob(id)) => Some(id),
                _ => None,
            },
            s.vehicle,
            m.mount,
            m.extra.rider,
            (s.caravan > 0).then(|| s.caravan - 1),
            s.school.0,
            // Its turn asks whether the last mob it hurt still lives (`LivingEntity.baseTick`).
            m.last_hurt_mob.map(|(id, _)| id),
        ]
        .into_iter()
        .flatten()
        .collect();
        match s.species {
            // A vex's owner, an evoker's or illusioner's vex.
            Species::Vex | Species::Evoker | Species::Illusioner if m.extra.counter2 > 0 => {
                links.push(m.extra.counter2 as u32);
            }
            // The side heads' targets, found by id in the level's mobs (`wither::target_pos`).
            // A new one is picked within 20 blocks, inside its reads.
            Species::Wither => links.extend(
                m.extra.ints[..2]
                    .iter()
                    .filter(|&&id| id > 0)
                    .map(|&id| id as u32),
            ),
            Species::Warden => warden_links(m, &mut links),
            _ => {}
        }
        out.push(Reach {
            at: (m.position.x, m.position.z),
            ticking: turns.base.world.loaded(bx, bz) && (turns.ticking)(bx, bz),
            body,
            sense: grow(body, sense_range),
            village_reads: reads_villages(s.species, bright).then(|| grow(body, VILLAGE_SENSE)),
            claims,
            id: s.id,
            links,
            raid: horizon_client::mobs::raider::state(m).and_then(|r| r.raid_id),
            away,
        });
    }
    // The points of interest a villager may claim this tick: the POI blocks within the
    // acquisition range of its column's bodies (`pois_in_range` finds candidates only
    // among the world's POI blocks). Enumerated once per column, as the planner groups
    // them; a column whose box is too wide to enumerate (a teleporting meal's body
    // reaches the world's floor) keeps the whole acquisition box instead.
    let mut claim_columns: FxHashMap<(i32, i32), Vec<usize>> = FxHashMap::default();
    for &i in &villagers {
        let at = out[i].at;
        let key = ((at.0 / CELL).floor() as i32, (at.1 / CELL).floor() as i32);
        claim_columns.entry(key).or_default().push(i);
    }
    for members in claim_columns.into_values() {
        let body = members
            .iter()
            .map(|&i| out[i].body)
            .reduce(union_box)
            .expect("a column has a villager");
        let near = grow(body, POI_CLAIM + SLACK);
        let chunks =
            |axis: Axis| (near.max(axis) / CELL).floor() - (near.min(axis) / CELL).floor() + 1.0;
        let add = if chunks(Axis::X) * chunks(Axis::Z) > 24.0 * 24.0 || chunks(Axis::Y) > 48.0 {
            Some(grow(body, POI_CLAIM))
        } else {
            let lo = [
                near.min(Axis::X).floor() as i32,
                near.min(Axis::Y).floor() as i32,
                near.min(Axis::Z).floor() as i32,
            ];
            let hi = [
                near.max(Axis::X).floor() as i32,
                near.max(Axis::Y).floor() as i32,
                near.max(Axis::Z).floor() as i32,
            ];
            horizon_client::mobs::villager_brain::pois_in_block_box(turns.base, lo, hi)
                .iter()
                .fold(None, |b: Option<Aabb>, &p| {
                    Some(b.map_or_else(|| point_box(p), |b| union_box(b, point_box(p))))
                })
        };
        if let Some(add) = add {
            for &i in &members {
                out[i].claims = Some(match out[i].claims {
                    Some(c) => union_box(c, add),
                    None => add,
                });
            }
        }
    }
    Ok(out)
}

/// Union-find over the mobs' places.
struct Sets {
    parent: Vec<u32>,
}
impl Sets {
    fn find(&mut self, mut i: u32) -> u32 {
        while self.parent[i as usize] != i {
            let up = self.parent[self.parent[i as usize] as usize];
            self.parent[i as usize] = up;
            i = up;
        }
        i
    }
    fn join(&mut self, a: u32, b: u32) {
        let (a, b) = (self.find(a), self.find(b));
        // The smaller root wins, so islands keep a stable name.
        let (lo, hi) = (a.min(b), a.max(b));
        self.parent[hi as usize] = lo;
    }
}

/// The cells of `size` blocks a box covers, as (x0, z0, x1, z1).
fn cells(b: Aabb, size: f64) -> Option<(i32, i32, i32, i32)> {
    let (x0, x1, z0, z1) = (
        b.min(Axis::X),
        b.max(Axis::X),
        b.min(Axis::Z),
        b.max(Axis::Z),
    );
    if !(x0.is_finite() && x1.is_finite() && z0.is_finite() && z1.is_finite()) {
        return None;
    }
    let c = |v: f64| (v / size).floor() as i32;
    Some((c(x0), c(z0), c(x1), c(z1)))
}

/// Boxes by the cells of `size` blocks they cover, each visit paid from a budget.
struct Cells {
    map: FxHashMap<(i32, i32), Vec<u32>>,
    size: f64,
}
impl Cells {
    /// No boxes yet, in cells of `size` blocks, with room for `capacity` cells (the map is only
    /// looked up, never walked).
    fn new(size: f64, capacity: usize) -> Self {
        Self {
            map: FxHashMap::with_capacity_and_hasher(capacity, Default::default()),
            size,
        }
    }
    /// How many cells of `size` blocks `b` covers; None when that is no count.
    fn count(b: Aabb, size: f64) -> Option<usize> {
        let (x0, z0, x1, z1) = cells(b, size)?;
        let n =
            (i64::from(x1) - i64::from(x0) + 1).checked_mul(i64::from(z1) - i64::from(z0) + 1)?;
        usize::try_from(n).ok()
    }
    fn visit(b: Aabb, size: f64, budget: &mut usize, mut f: impl FnMut((i32, i32))) -> Option<()> {
        let (x0, z0, x1, z1) = cells(b, size)?;
        *budget = budget.checked_sub(Self::count(b, size)?)?;
        for x in x0..=x1 {
            for z in z0..=z1 {
                f((x, z));
            }
        }
        Some(())
    }
    fn insert(&mut self, i: u32, b: Aabb, budget: &mut usize) -> Option<()> {
        let (map, size) = (&mut self.map, self.size);
        Self::visit(b, size, budget, |cell| map.entry(cell).or_default().push(i))
    }
    fn query(&self, b: Aabb, budget: &mut usize, mut f: impl FnMut(u32)) -> Option<()> {
        let mut found = 0usize;
        Self::visit(b, self.size, budget, |cell| {
            if let Some(list) = self.map.get(&cell) {
                found += list.len();
                list.iter().copied().for_each(&mut f);
            }
        })?;
        *budget = budget.checked_sub(found)?;
        Some(())
    }
}

/// The islands of `reaches`, packed into at most `lanes` groups; None when the loop should run
/// serially: too few ticking mobs, a plan past its budget, one island holding most of the ticking
/// mobs, or only one group.
#[cfg(test)]
fn islands(reaches: &[Reach], lanes: usize) -> Option<Plan> {
    islands_why(reaches, lanes, &mut Census::default()).ok()
}

/// Why a tick's mobs run in groups or serially, as the `mob_islands.ticks` counter's `verdict`
/// label: one count per tick, so a capture shows which rule keeps a server's mob loop on one
/// thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    /// The mobs ran in groups.
    Grouped,
    /// One lane (a machine or `HORIZON_WORKER_THREADS` with fewer than two threads).
    OneLane,
    /// A native mod can run code in a mob's turn (`HORIZON_MOB_TURN`).
    ModsHookTurns,
    /// Fewer than `MIN_TICKING` mobs in the loop.
    FewMobs,
    /// `HORIZON_TEST_SEEDS`.
    RepeatingSeeds,
    /// A mob carries a content mod's effect while mods are loaded.
    ModEffect,
    /// The mob and snapshot lists differ in length.
    UnboundedLists,
    /// A mob's position or velocity is not finite: that one mob keeps every mob serial.
    UnboundedState,
    /// A teleporting meal's diameter is not finite.
    UnboundedMeal,
    /// A mob's locomotion bound is not finite (`locomotion`).
    UnboundedLocomotion,
    /// Fewer than `MIN_TICKING` of the mobs tick.
    FewTicking,
    /// The plan used up its cell visits.
    OverBudget,
    /// One island holds more than three quarters of the ticking mobs.
    OneIsland,
    /// The islands fit in one group.
    OneGroup,
    /// A turn would call back into the game (`HostSerial::hooks`).
    HostHooks,
    /// A rider's vehicle left the level (`HostSerial::off_level`).
    OffLevel,
    /// Pushes kept from an aborted pass (`HostSerial::pending_pushes`).
    PendingPushes,
    /// A fox may stop for a meal (`HostSerial::meal`).
    Meal,
    /// A lingering cloud doses mobs between their turns (`HostSerial::cloud_doses`).
    CloudDoses,
    /// A ravager roars in its turn (`ravager::roars_this_tick`).
    Roar,
}

impl Verdict {
    fn label(self) -> &'static str {
        match self {
            Verdict::Grouped => "grouped",
            Verdict::OneLane => "one_lane",
            Verdict::ModsHookTurns => "mods_hook_turns",
            Verdict::FewMobs => "few_mobs",
            Verdict::RepeatingSeeds => "repeating_seeds",
            Verdict::ModEffect => "mod_effect",
            Verdict::UnboundedLists => "unbounded_lists",
            Verdict::UnboundedState => "unbounded_state",
            Verdict::UnboundedMeal => "unbounded_meal",
            Verdict::UnboundedLocomotion => "unbounded_locomotion",
            Verdict::FewTicking => "few_ticking",
            Verdict::OverBudget => "over_budget",
            Verdict::OneIsland => "one_island",
            Verdict::OneGroup => "one_group",
            Verdict::HostHooks => "host_hooks",
            Verdict::OffLevel => "off_level",
            Verdict::PendingPushes => "pending_pushes",
            Verdict::Meal => "meal",
            Verdict::CloudDoses => "cloud_doses",
            Verdict::Roar => "roar",
        }
    }

    /// Counts the tick under its verdict, and sets the gauges of what the plan found when it got
    /// that far. Outside of `verify`, nothing is read while the profiler is off.
    fn record(self, census: &Census) {
        if verifying() {
            static LOOPS: std::sync::Mutex<Tally> = std::sync::Mutex::new(Tally::new());
            let line = LOOPS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .add(self);
            if let Some(line) = line {
                log::info!("{line}");
            }
        }
        if !horizon_client::spans::enabled() {
            return;
        }
        horizon_perf_format::counter("mob_islands.ticks", &[("verdict", self.label())]).add(1);
        if census.ticking > 0 {
            for (name, value) in [
                ("mob_islands.ticking", census.ticking),
                ("mob_islands.islands", census.islands),
                ("mob_islands.largest_island", census.largest),
            ] {
                horizon_perf_format::gauge(name, &[]).set(value as f64);
            }
        }
    }
}

/// `HORIZON_PARALLEL_TICK=verify`: the mob loops so far, by verdict. A run that found no difference
/// shows something only of the ticks that ran in groups: this says how many they were, and what
/// kept the others serial (`tools/tick_digest.py groups` reads the last line).
struct Tally(std::collections::BTreeMap<&'static str, u64>);

impl Tally {
    const fn new() -> Self {
        Self(std::collections::BTreeMap::new())
    }

    /// Counts a loop; the line to log after the first one and every hundredth.
    fn add(&mut self, verdict: Verdict) -> Option<String> {
        *self.0.entry(verdict.label()).or_default() += 1;
        let loops: u64 = self.0.values().sum();
        (loops == 1 || loops.is_multiple_of(100)).then(|| {
            let by: Vec<String> = self.0.iter().map(|(v, n)| format!("{v}={n}")).collect();
            format!("mob islands: {loops} loops by verdict: {}", by.join(" "))
        })
    }
}

/// What a plan found among a tick's mobs: how many tick, how many islands they form, and how many
/// the largest holds. Zero until the plan got that far.
#[derive(Default)]
struct Census {
    ticking: usize,
    islands: usize,
    largest: usize,
}

/// [`islands`], with the reason a tick runs serially.
fn islands_why(
    reaches: &[Reach],
    lanes: usize,
    census: &mut Census,
) -> std::result::Result<Plan, Verdict> {
    islands_in_cells(reaches, lanes, census, INDEX_CELL)
}

const MIN_PARALLEL_COLUMNS: usize = 256;

#[derive(Clone, Copy)]
struct Column {
    first: u32,
    body: Aabb,
    sense: Aabb,
    claims: Option<Aabb>,
    village_reads: Option<Aabb>,
}

fn scan_columns(
    columns: &[Column],
    bodies: &Cells,
    claims: &Cells,
    claiming: &[u32],
    range: std::ops::Range<usize>,
    budget: &mut usize,
    mut join: impl FnMut(u32, u32),
) -> std::result::Result<(), Verdict> {
    // The column whose read last met each column: one whose bodies span several of the cells a
    // read looks up is tested once, as a second test would find the same.
    let mut met = vec![u32::MAX; columns.len()];
    for c in range {
        let col = &columns[c];
        let c = c as u32;
        bodies
            .query(col.sense, budget, |j| {
                if std::mem::replace(&mut met[j as usize], c) == c {
                    return;
                }
                let other = &columns[j as usize];
                if other.body.intersects(col.sense) {
                    join(col.first, other.first);
                }
            })
            .ok_or(Verdict::OverBudget)?;
        if let Some(reads) = col.village_reads {
            let mut meet = |j: u32| {
                let other = &columns[j as usize];
                if other.claims.is_some_and(|b| b.intersects(reads)) {
                    join(col.first, other.first);
                }
            };
            // A village read covers some hundred cells, and a level has few claiming columns:
            // testing each of them finds the same ones for less.
            if claiming.len() < Cells::count(reads, claims.size).ok_or(Verdict::OverBudget)? {
                *budget = budget
                    .checked_sub(claiming.len())
                    .ok_or(Verdict::OverBudget)?;
                claiming.iter().copied().for_each(&mut meet);
            } else {
                claims
                    .query(reads, budget, &mut meet)
                    .ok_or(Verdict::OverBudget)?;
            }
        }
    }
    Ok(())
}

fn connect_columns(
    columns: &[Column],
    bodies: &Cells,
    claims: &Cells,
    claiming: &[u32],
    sets: &mut Sets,
    budget: &mut usize,
    workers: usize,
    min_range: usize,
) -> std::result::Result<(), Verdict> {
    if workers < 2 {
        return scan_columns(
            columns,
            bodies,
            claims,
            claiming,
            0..columns.len(),
            budget,
            |a, b| {
                sets.join(a, b);
            },
        );
    }

    let size = columns.len().div_ceil(workers).max(min_range);
    let ranges: Vec<_> = (0..columns.len())
        .step_by(size)
        .map(|lo| lo..(lo + size).min(columns.len()))
        .collect();
    let cap = *budget;
    let parts = horizon_client::parallel::par_map_on(&ranges, 2, workers, |ranges, out| {
        for range in ranges {
            let mut left = cap;
            let mut edges = Vec::new();
            let result = scan_columns(
                columns,
                bodies,
                claims,
                claiming,
                range.clone(),
                &mut left,
                |a, b| {
                    if a != b {
                        edges.push((a, b));
                    }
                },
            );
            out.push(result.map(|()| (cap - left, edges)));
        }
    });
    // All charges are nonnegative. A range fits the serial prefix exactly
    // when its total fits the remaining budget at the start of that range.
    for part in parts {
        let (spent, edges) = part?;
        *budget = budget.checked_sub(spent).ok_or(Verdict::OverBudget)?;
        for (a, b) in edges {
            sets.join(a, b);
        }
    }
    Ok(())
}

/// [`islands_why`], finding the boxes a column reads by cells of `index_cell` blocks: the size
/// changes how many cells a query looks up and how many boxes it then tests, not which boxes meet,
/// so the plan is the same at any size (only the budget a query spends differs).
fn islands_in_cells(
    reaches: &[Reach],
    lanes: usize,
    census: &mut Census,
    index_cell: f64,
) -> std::result::Result<Plan, Verdict> {
    let ticking = reaches.iter().filter(|r| r.ticking).count();
    census.ticking = ticking;
    if lanes < 2 {
        return Err(Verdict::OneLane);
    }
    if ticking < MIN_TICKING {
        return Err(Verdict::FewTicking);
    }
    let n = reaches.len();
    let mut budget = PLAN_BUDGET;
    let mut sets = Sets {
        parent: (0..n as u32).collect(),
    };
    // Joining two mobs that can't reach each other only costs parallelism, never the result, so
    // the plan works in columns of CELL blocks: every mob of a column is one island, and a column
    // joins every column its mobs' reaches meet. A column holds the box around its mobs' bodies,
    // around their reads, around its villagers' points of interest and around the village reads of
    // the mobs that make them.
    let widen = |a: Option<Aabb>, b: Option<Aabb>| match (a, b) {
        (Some(a), Some(b)) => Some(union_box(a, b)),
        (a, b) => a.or(b),
    };
    // Sized for the mobs from the start: these maps are only looked up, never walked.
    let mut columns: Vec<Column> = Vec::with_capacity(n);
    let mut column_of: FxHashMap<(i32, i32), u32> =
        FxHashMap::with_capacity_and_hasher(n, Default::default());
    let mut index: FxHashMap<u32, u32> = FxHashMap::with_capacity_and_hasher(n, Default::default());
    for (i, r) in reaches.iter().enumerate() {
        index.entry(r.id).or_insert(i as u32);
        // Where it stands, then where a teleport can take it, each in its own column.
        let away = r
            .away
            .iter()
            .map(|a| (a.at, a.body, a.sense, None, a.village_reads));
        let parts = std::iter::once((r.at, r.body, r.sense, r.claims, r.village_reads));
        for (at, body, sense, claims, village_reads) in parts.chain(away) {
            let key = ((at.0 / CELL).floor() as i32, (at.1 / CELL).floor() as i32);
            let next = columns.len() as u32;
            let c = *column_of.entry(key).or_insert(next);
            if c == next {
                columns.push(Column {
                    first: i as u32,
                    body,
                    sense,
                    claims,
                    village_reads,
                });
                continue;
            }
            sets.join(columns[c as usize].first, i as u32);
            let col = &mut columns[c as usize];
            col.body = union_box(col.body, body);
            col.sense = union_box(col.sense, sense);
            col.claims = widen(col.claims, claims);
            col.village_reads = widen(col.village_reads, village_reads);
        }
    }
    // Columns by the cells their boxes cover, and the columns that claim.
    let mut bodies = Cells::new(index_cell, columns.len());
    let mut claims = Cells::new(index_cell, 0);
    let mut claiming = Vec::new();
    for (c, col) in columns.iter().enumerate() {
        bodies
            .insert(c as u32, col.body, &mut budget)
            .ok_or(Verdict::OverBudget)?;
        if let Some(b) = col.claims {
            claims
                .insert(c as u32, b, &mut budget)
                .ok_or(Verdict::OverBudget)?;
            claiming.push(c as u32);
        }
    }
    horizon_client::spans::time("islands_plan_spatial", || {
        let workers = if columns.len() >= MIN_PARALLEL_COLUMNS && !listens_to_mob_turn() {
            on_helpers(lanes)
        } else {
            1
        };
        connect_columns(
            &columns,
            &bodies,
            &claims,
            &claiming,
            &mut sets,
            &mut budget,
            workers,
            1,
        )
    })?;
    let mut raids = FxHashMap::<i32, u32>::default();
    for (i, r) in reaches.iter().enumerate() {
        for id in &r.links {
            if let Some(&j) = index.get(id) {
                sets.join(i as u32, j);
            }
        }
        if let Some(raid) = r.raid {
            let first = *raids.entry(raid).or_insert(i as u32);
            sets.join(first, i as u32);
        }
    }
    // Islands, in the order of their first mob; their ticking mobs are their weight.
    let mut islands: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut slot = FxHashMap::<u32, usize>::default();
    for (i, r) in reaches.iter().enumerate() {
        let root = sets.find(i as u32);
        let k = *slot.entry(root).or_insert_with(|| {
            islands.push((0, Vec::new()));
            islands.len() - 1
        });
        islands[k].1.push(i);
        islands[k].0 += usize::from(r.ticking);
    }
    let largest = islands.iter().map(|i| i.0).max().unwrap_or(0);
    (census.islands, census.largest) = (islands.len(), largest);
    if largest * 4 > ticking * 3 {
        return Err(Verdict::OneIsland);
    }
    // Heaviest first (stable: ties keep the list's order), each to the lightest group.
    islands.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut groups: Vec<(usize, Vec<usize>)> = vec![(0, Vec::new()); lanes];
    for (weight, members) in islands {
        let g = groups
            .iter_mut()
            .min_by_key(|g| g.0)
            .ok_or(Verdict::OneGroup)?;
        g.0 += weight;
        g.1.extend(members);
    }
    let mut groups: Vec<Vec<usize>> = groups
        .into_iter()
        .filter(|g| !g.1.is_empty())
        .map(|g| g.1)
        .collect();
    for g in &mut groups {
        g.sort_unstable();
    }
    if groups.len() > 1 {
        Ok(Plan { groups })
    } else {
        Err(Verdict::OneGroup)
    }
}

/// Every mob's snapshot entry across the groups, for a lookup by id of a mob in another group:
/// the serial loop shows a mob after its turn to the mobs after it, and as it was before the tick
/// to the mobs before it.
struct Board {
    /// The snapshot as the tick started.
    frozen: Vec<Seen>,
    /// Each mob's entry once its turn is over.
    published: Vec<OnceLock<Seen>>,
    /// The first slot of each id, as the serial snapshot's index.
    index: FxHashMap<u32, u32>,
    /// Each mob's group.
    lane_of: Vec<u32>,
    lanes: usize,
    draws: Arc<OrderedDraws>,
}
impl Board {
    fn new(frozen: Vec<Seen>, groups: &[Group], draws: Arc<OrderedDraws>) -> Self {
        // Only looked up: sized for every entry from the start.
        let mut index = FxHashMap::with_capacity_and_hasher(frozen.len(), Default::default());
        for (i, s) in frozen.iter().enumerate() {
            index.entry(s.id).or_insert(i as u32);
        }
        let mut lane_of = vec![0; frozen.len()];
        for (lane, g) in groups.iter().enumerate() {
            for &k in &g.global {
                lane_of[k] = lane as u32;
            }
        }
        Self {
            published: (0..frozen.len()).map(|_| OnceLock::new()).collect(),
            frozen,
            index,
            lane_of,
            lanes: groups.len(),
            draws,
        }
    }
}

/// A group's view of the [`Board`] at the turn of mob `reader` (its place in the list).
pub(super) struct Foreign<'b> {
    board: &'b Board,
    pub reader: Cell<usize>,
}
impl Foreign<'_> {
    /// A turn's new RNGs, including projectile RNGs and long-jump angle shuffles, follow list
    /// order too. Waiting here uses the same dependency direction as the level stream.
    pub(super) fn in_seed_order<R>(&self, at: usize, f: impl FnOnce() -> R) -> R {
        horizon_client::random_source::in_seed_order(
            Arc::clone(&self.board.draws),
            self.board.lane_of[at] as usize,
            at,
            self.board.lanes,
            f,
        )
    }

    /// Mob `at`'s entry as its turn left it.
    pub(super) fn publish(&self, at: usize, seen: &Seen) {
        let _ = self.board.published[at].set(seen.clone());
    }
}
impl ForeignSeen for Foreign<'_> {
    fn seen(&self, id: u32) -> Option<&Seen> {
        let board = self.board;
        let j = *board.index.get(&id)? as usize;
        let s = if j > self.reader.get() {
            &board.frozen[j]
        } else {
            board.draws.wait_past(board.lane_of[j] as usize, j);
            board.published[j].get()?
        };
        (s.id == id).then_some(s)
    }
}

/// `Game::who_by_uuid` while the mob loop runs: the game's mob list is taken for the loop, so only
/// the host's own player answers.
struct LoopLookup(Option<[i32; 4]>);
impl WhoLookup for LoopLookup {
    fn who_by_uuid(&self, uuid: [i32; 4]) -> Option<Who> {
        (self.0 == Some(uuid)).then_some(Who::Player)
    }
}

/// `m` without the numbers it takes from a process-wide counter, which the copies and the groups
/// both take from: only their order among the mobs that compare them counts, and those share a
/// group (`section_seq`: the mobs of one section, `aquatic.rs`; a raider's `hurt_seq`: its raid,
/// `raids.rs`).
pub(super) fn without_counters(m: &Mob) -> Mob {
    let mut m = m.clone();
    m.extra.section_seq = 0;
    if let Some(r) = m.extra.raider.as_deref_mut() {
        r.hurt_seq = 0;
    }
    m
}

/// The first difference between the serial loop's result and the groups', whose mobs are
/// `grouped_mobs`, if any.
fn difference(serial: &Group, grouped: &Group, grouped_mobs: &[Mob]) -> Option<String> {
    if serial.mobs.len() != grouped_mobs.len() {
        return Some(format!(
            "{} mobs serially, {} in groups",
            serial.mobs.len(),
            grouped_mobs.len()
        ));
    }
    let plain = |m: &Mob| format!("{:?}", without_counters(m));
    for (ma, mb) in serial.mobs.iter().zip(grouped_mobs) {
        let (a, b) = (plain(ma), plain(mb));
        if a != b {
            let at = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
            let (from, to) = (at.saturating_sub(120), |s: &str| (at + 120).min(s.len()));
            return Some(format!(
                "mob {} ({}) at {:?} differs: serial ...{}... grouped ...{}...",
                ma.id,
                ma.kind.id,
                ma.position,
                a.get(from..to(&a)).unwrap_or_default(),
                b.get(from..to(&b)).unwrap_or_default(),
            ));
        }
    }
    let debug = |g: &Group| {
        format!(
            "{:?} {:?} {:?} {:?} {:?}",
            g.events, g.dead, g.corpses, g.gone, g.guest_events,
        )
    };
    let pushed = |g: &Group, mobs: &[Mob]| {
        let mut pushes = g.pushes.clone();
        mobs.iter()
            .zip(&g.keep)
            .filter(|(_, keep)| **keep)
            .map(|(m, _)| {
                let mut m = m.clone();
                horizon_client::mobs::apply_mob_pushes(&mut m, &mut pushes);
                plain(&m)
            })
            .collect::<Vec<_>>()
    };
    let snapshot = |g: &Group| {
        g.snapshot
            .iter()
            .map(|seen| {
                let mut seen = seen.clone();
                // The same process-wide section ordering token excluded from Mob above.
                seen.section.1 = 0;
                format!("{seen:?}")
            })
            .collect::<Vec<_>>()
    };
    let stream = |g: &Group| {
        use horizon_core::random::RandomSource;
        let mut random = g.random.clone();
        (
            random.state(),
            random.next_gaussian().to_bits(),
            random.next_long(),
        )
    };
    // The game forgets these at the join, in no order.
    let credits = |g: &Group| {
        let mut ids = g.credit_expired.clone();
        ids.sort_unstable();
        ids
    };
    [
        (serial.keep != grouped.keep, "the kept mobs"),
        (
            debug(serial) != debug(grouped),
            "the events, deaths or targets",
        ),
        (stream(serial) != stream(grouped), "the level random"),
        (
            serial.died != grouped.died || serial.bindings != grouped.bindings,
            "the death marks or player bindings",
        ),
        (serial.ticked != grouped.ticked, "the ticked mobs"),
        (credits(serial) != credits(grouped), "the kill credits"),
        (
            snapshot(serial) != snapshot(grouped),
            "the snapshot entries",
        ),
        (
            pushed(serial, &serial.mobs) != pushed(grouped, grouped_mobs),
            "the pending pushes' results",
        ),
    ]
    .into_iter()
    .find(|d| d.0)
    .map(|d| format!("{} differ", d.1))
}

/// `HORIZON_PARALLEL_TICK=verify`: log differences from a single group and report the count.
fn report_check(difference: Option<String>, groups: usize) {
    #[cfg(test)]
    CHECK.with(|c| {
        let (checked, differed) = c.get();
        c.set((checked + 1, differed + usize::from(difference.is_some())));
    });
    use std::sync::atomic::{AtomicU64, Ordering};
    static CHECKED: AtomicU64 = AtomicU64::new(0);
    static DIFFERED: AtomicU64 = AtomicU64::new(0);
    if let Some(diff) = difference {
        DIFFERED.fetch_add(1, Ordering::Relaxed);
        log::error!("mob islands: a tick in {groups} groups differs from the serial loop: {diff}");
    }
    let n = CHECKED.fetch_add(1, Ordering::Relaxed) + 1;
    if n == 1 || n.is_multiple_of(100) {
        log::info!(
            "mob islands: {n} grouped ticks checked against the serial loop, {} differed",
            DIFFERED.load(Ordering::Relaxed)
        );
    }
}

#[cfg(test)]
#[path = "mob_islands/tests.rs"]
mod tests;
