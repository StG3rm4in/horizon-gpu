use super::*;

struct TurnSubscriptions(&'static [Option<mod_api::HookId>]);

impl mod_api::Hooks for TurnSubscriptions {
    fn subscribed(&self) -> &'static [Option<mod_api::HookId>] {
        self.0
    }
}

#[test]
fn mob_turn_gate_uses_loaded_subscriptions() {
    use mod_api::HookId;

    let cases: &[(&[Option<HookId>], bool)] = &[
        (&[], false),
        (&[Some(HookId::ServerTick)], false),
        (&[Some(HookId::LivingHeal)], true),
        (&[Some(HookId::LivingJump)], true),
        (&[Some(HookId::LivingDamagePost)], true),
        (&[Some(HookId::EntityInvulnerabilityCheck)], true),
        (&[Some(HookId::LivingShieldBlock)], true),
        (&[Some(HookId::LivingUseTotem)], true),
        (&[Some(HookId::LivingHealCause)], true),
        (&[Some(HookId::FarmlandTrample)], true),
        (&[Some(HookId::LivingDeathProtection)], true),
        (&[Some(HookId::EntityMove)], true),
        (&[Some(HookId::SoundTypeV2)], true),
        (&[Some(HookId::BounceRestitution)], true),
        (&[Some(HookId::MobEffectExpired)], true),
    ];
    for &(subscriptions, expected) in cases {
        let entry =
            mod_api::ModEntry::new("turn-probe", Box::new(TurnSubscriptions(subscriptions)));
        mod_platform::testing::with_mods(vec![entry].into(), || {
            assert_eq!(listens_to_mob_turn(), expected);
        });
    }
    assert!(
        MOB_TURN_HOOKS
            .iter()
            .any(|id| matches!(id, HookId::EntityInside))
    );
}

/// Every hook a turn's own code asks keeps the tick serial: the damage hooks, the block contacts,
/// the restitution, the move gate, the block sounds. A hook added to one of them has to be named
/// in `MOB_TURN` (`horizon-mod-api-gen/src/staged.rs`) too.
#[test]
fn mob_turn_hooks_cover_dispatch_sites() {
    fn body<'a>(source: &'a str, start: &str) -> &'a str {
        let (_, rest) = source
            .split_once(start)
            .unwrap_or_else(|| panic!("no {start}"));
        rest.split_once("\n}").unwrap().0
    }
    fn hooks(source: &str) -> impl Iterator<Item = &str> {
        source.split("HookId::").skip(1).map(|rest| {
            rest.split(|c: char| !c.is_ascii_alphanumeric())
                .next()
                .unwrap()
        })
    }
    /// The hooks that `source` fires through their `native_` function, by the name of their id.
    fn fired(source: &str) -> impl Iterator<Item = String> {
        source.split(".native_").skip(1).map(|rest| {
            let name = rest.split('(').next().unwrap();
            name.split('_')
                .map(|word| word[..1].to_ascii_uppercase() + &word[1..])
                .collect()
        })
    }
    let shared = include_str!("../../native_hooks/shared.rs");
    let mut asked = std::collections::BTreeSet::new();
    let table = body(shared, "const DAMAGE_HOOKS: DamageHooks = DamageHooks {");
    for entry in table.split("Some(").skip(1) {
        let name = entry.split(')').next().unwrap();
        // `accepted` keeps the source of a hit for the death hooks, which run after the turn.
        if name == "living_death::capture_hit" {
            continue;
        }
        let source = body(shared, &format!("fn {name}("));
        let mut asks = hooks(source).map(str::to_owned).collect::<Vec<_>>();
        if asks.is_empty() {
            asks.extend(fired(source));
        }
        assert!(!asks.is_empty(), "{name} names no hook");
        asked.extend(asks);
    }
    let mut extend = |hooks: Vec<&str>| asked.extend(hooks.into_iter().map(str::to_owned));
    let contacts = hooks(body(shared, "const BLOCK_CONTACT_HOOKS:"));
    // Only a minecart passes over a rail.
    extend(contacts.filter(|hook| *hook != "MinecartPass").collect());
    extend(hooks(include_str!("../../native_hooks/bounce_restitution.rs")).collect());
    let gate = body(
        include_str!("../../../move_gate.rs"),
        "pub fn arm_with<'k>(",
    );
    extend(hooks(gate).collect());
    extend(hooks(include_str!("../../modding/native_block_sounds.rs")).collect());
    // `MOB_TURN_QUEUED`: told after the loop, so the turn does not wait on it.
    assert!(asked.remove("LivingDamagePost"));
    for hook in [
        "LivingDeathProtection",
        "LivingShieldBlock",
        "EntityMove",
        "SoundTypeV2",
    ] {
        assert!(
            asked.contains(hook),
            "{hook} is not found where it is asked"
        );
    }
    let gated = include_str!(concat!(env!("OUT_DIR"), "/mob_turn_hooks.rs"));
    let missing: Vec<_> = asked
        .into_iter()
        .filter(|hook| !gated.contains(&format!("HookId::{hook},")))
        .collect();
    assert!(missing.is_empty(), "not in MOB_TURN: {missing:?}");
}

/// `tools/tick_digest.py groups` reads this line (tests/test_tick_digest_groups.py holds a copy).
#[test]
fn a_verify_run_tells_its_loops_by_verdict() {
    let mut tally = Tally::new();
    assert_eq!(
        tally.add(Verdict::FewMobs).as_deref(),
        Some("mob islands: 1 loops by verdict: few_mobs=1")
    );
    for _ in 0..98 {
        assert_eq!(tally.add(Verdict::Grouped), None);
    }
    assert_eq!(
        tally.add(Verdict::Roar).as_deref(),
        Some("mob islands: 100 loops by verdict: few_mobs=1 grouped=98 roar=1")
    );
}

#[test]
fn requested_workers_never_exceed_available_hardware() {
    assert_eq!(capped_lanes(64, Some(3)), 3);
    assert_eq!(capped_lanes(64, Some(1)), 1);
    assert_eq!(capped_lanes(64, None), 1);
    assert_eq!(capped_lanes(2, Some(64)), 2);
    assert_eq!(capped_lanes(0, Some(64)), 1);
    assert_eq!(capped_lanes(64, Some(64)), 8);
}

#[test]
#[ignore = "needs the upstream-parallel-mobs feature and prepared resources"]
fn startup_and_turn_failures_release_lanes_and_preserve_payload() {
    let (sent, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for (at, expected) in [
            (
                FailAt::Spawn,
                "injected failure before a lane is handed to a helper",
            ),
            (FailAt::Setup, "injected worker setup failure"),
            (FailAt::Turn, "injected mob turn failure"),
        ] {
            let mut resources = None;
            let mut game = super::super::super::native_machines::tests::server_game(&mut resources);
            for x in [0.5, 1.5, 2.5] {
                game.spawn_mob("minecraft:cow", [x, 65.0, 0.5], true, SpawnSite::Plain)
                    .unwrap();
            }
            let mobs: Vec<Mob> = std::mem::take(&mut game.mobs).to_vec();
            let snapshot = mobs.iter().map(|m| m.seen(None, game.items())).collect();
            let base = game.mob_world_base(&[]);
            let players = super::super::super::natural_spawning::NearestPlayers::new(&[]);
            let nearest = super::super::prep::MobsNearest::new(
                &players,
                &super::super::prep::positions(&mobs),
                false,
            );
            let mut turns = Turns {
                base: &base,
                ticking: &|_, _| true,
                listed: &|_, _| true,
                lazy: &|_| false,
                nearest: &nearest,
                single_player: Some(None),
                canceled: &|_| false,
                difficulty: &|_, _| {
                    horizon_client::mobs::spawning::LocalDifficulty::new(2, 0, 0, 0.0)
                },
                moon: &|_| None,
                cached_difficulty: None,
                cached_moon: Vec::new(),
            };
            let start = Start {
                events: Vec::new(),
                random: LevelRandom::for_level(horizon_core::random::LegacyRandom::new(7)),
                guests: Vec::new(),
                player: None,
                bindings: Default::default(),
                died: Default::default(),
                ticked: Default::default(),
            };
            let shared = Shared {
                uuid: None,
                level_id: "minecraft:overworld",
                path_changes: &[],
                guest_ids: &[],
                guest_identities: &[],
                credits: &[],
                hurt_targets: &Default::default(),
                items: game.items(),
                registry: game.pack.assets.registry,
                block_registries: &game.pack.block_registries,
                damage_hooks: &game.damage_hooks,
            };
            FAIL_THREADS.with(|f| {
                *f.borrow_mut() = Some(FailThreads {
                    at,
                    started: Arc::new(std::sync::Barrier::new(2)),
                });
            });
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                Islands {
                    uuid: None,
                    ticking: &|| Box::new(|_, _| true),
                    listed: &|| Box::new(|_, _| true),
                    host: HostSerial::default(),
                }
                .run(
                    Plan {
                        groups: vec![vec![0], vec![1], vec![2]],
                    },
                    &mut mobs.clone(),
                    snapshot,
                    start,
                    &mut turns,
                    &shared,
                );
            }));
            FAIL_THREADS.with(|f| *f.borrow_mut() = None);
            let payload = caught.expect_err("injected failure reaches the server caller");
            let text = payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str));
            assert_eq!(
                text,
                Some(expected),
                "the original panic payload reaches the caller"
            );
        }
        sent.send(()).unwrap();
    });
    finished
        .recv_timeout(std::time::Duration::from_secs(120))
        .expect("started workers finish after spawn/setup failure, with no stranded lane");
}

#[test]
#[ignore = "needs the upstream-parallel-mobs feature and prepared resources"]
fn verification_detects_snapshot_and_gaussian_only_differences() {
    use horizon_core::random::RandomSource;
    let mut resources = None;
    let mut game = super::super::super::native_machines::tests::server_game(&mut resources);
    game.spawn_mob("minecraft:cow", [0.5, 65.0, 0.5], true, SpawnSite::Plain)
        .unwrap();
    let mobs = game.mobs.to_vec();
    let snapshot = mobs
        .iter()
        .map(|m| m.seen(None, game.items()))
        .collect::<Vec<_>>();
    let mut random = LevelRandom::for_level(horizon_core::random::LegacyRandom::new(7));
    random.next_gaussian();
    let start = Start {
        events: Vec::new(),
        random,
        guests: Vec::new(),
        player: None,
        bindings: Default::default(),
        died: Default::default(),
        ticked: Default::default(),
    };
    let serial = Group::new(mobs.clone(), snapshot.clone(), start.clone());
    let mut grouped = Group::new(Vec::new(), snapshot, start);
    assert_eq!(difference(&serial, &grouped, &mobs), None);
    assert_eq!(
        difference(&serial, &grouped, &[]),
        Some("1 mobs serially, 0 in groups".into())
    );
    grouped.snapshot[0].position.x += 1.0;
    assert_eq!(
        difference(&serial, &grouped, &mobs),
        Some("the snapshot entries differ".into())
    );
    grouped.snapshot[0] = serial.snapshot[0].clone();
    // Consuming the cached Gaussian changes no LCG bits, only the stream's cache.
    grouped.random.next_gaussian();
    assert_eq!(serial.random.state(), grouped.random.state());
    assert_eq!(
        difference(&serial, &grouped, &mobs),
        Some("the level random differ".into())
    );
}

#[test]
fn extreme_plan_boxes_fall_back_without_overflow_or_visits() {
    let b = Aabb::new(Vec3::new(-1e30, 0.0, -1e30), Vec3::new(1e30, 1.0, 1e30));
    for size in [CELL, INDEX_CELL] {
        let mut budget = PLAN_BUDGET;
        assert!(Cells::visit(b, size, &mut budget, |_| panic!("over budget")).is_none());
    }
}

/// Mobs of a random scene: herds and strays far apart, faster mobs and wider reads, a few
/// villagers claiming far away, village readers, pets near an owner elsewhere, links by id
/// (to mobs of the list or not) and raids. Unique ids; most mobs tick.
fn random_scene(seed: u64) -> Vec<Reach> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut next = move |n: u64| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) % n
    };
    let mut list = Vec::new();
    for _ in 0..4 + next(6) {
        let (cx, cz) = (next(6000) as f64 - 3000.0, next(6000) as f64 - 3000.0);
        let spread = 8 + next(200);
        for _ in 0..60 + next(80) {
            let id = 3 * list.len() as u32 + 1;
            let x = cx + next(spread) as f64 - spread as f64 / 2.0 + next(100) as f64 / 100.0;
            let z = cz + next(spread) as f64 - spread as f64 / 2.0 + next(100) as f64 / 100.0;
            let mut r = at(id, x, z);
            r.ticking = next(10) > 0;
            r.body = grow(r.body, (next(3) * next(8)) as f64);
            r.sense = grow(r.body, MIN_SENSE + 16.0 * next(2) as f64 + SLACK);
            match next(200) {
                0 | 1 => {
                    let (dx, dz) = (next(1000) as i32 - 500, next(1000) as i32 - 500);
                    let poi = point_box([x as i32 + dx, 64, z as i32 + dz]);
                    r.claims = Some(union_box(grow(r.body, POI_CLAIM), poi));
                }
                2 | 3 => r.village_reads = Some(grow(r.body, VILLAGE_SENSE)),
                4 => {
                    let (ax, az) = (next(6000) as f64 - 3000.0, next(6000) as f64 - 3000.0);
                    let body = grow(point_box([ax as i32, 64, az as i32]), 4.0);
                    r.away.push(Away {
                        at: (ax, az),
                        body,
                        sense: grow(body, MIN_SENSE + SLACK),
                        village_reads: None,
                    });
                }
                5 => r.links.push(3 * next(1500) as u32 + 1),
                6 => r.raid = Some(next(3) as i32),
                _ => {}
            }
            list.push(r);
        }
    }
    list
}

/// The plan as it was before `INDEX_CELL` (`islands_why` before the commit "mob islands: the
/// plan finds a column's boxes by cells of 32 blocks"): the columns' boxes found by cells of
/// `CELL` blocks, a column met in several of the cells a read covers tested again in each,
/// and the maps grown from empty. It is kept whole here, its cell index included, so that the
/// plan at every cell size is checked against the old one rather than against itself.
fn plan_before_index_cells(
    reaches: &[Reach],
    lanes: usize,
    census: &mut Census,
) -> std::result::Result<Plan, Verdict> {
    /// The cells of `CELL` blocks a box covers, as (x0, z0, x1, z1).
    fn cells(b: Aabb) -> Option<(i32, i32, i32, i32)> {
        let (x0, x1, z0, z1) = (
            b.min(Axis::X),
            b.max(Axis::X),
            b.min(Axis::Z),
            b.max(Axis::Z),
        );
        if !(x0.is_finite() && x1.is_finite() && z0.is_finite() && z1.is_finite()) {
            return None;
        }
        let c = |v: f64| (v / CELL).floor() as i32;
        Some((c(x0), c(z0), c(x1), c(z1)))
    }
    /// Boxes by the cells they cover, each visit paid from a budget.
    #[derive(Default)]
    struct Cells {
        map: FxHashMap<(i32, i32), Vec<u32>>,
    }
    impl Cells {
        /// How many cells `b` covers; None when that is no count.
        fn count(b: Aabb) -> Option<usize> {
            let (x0, z0, x1, z1) = cells(b)?;
            let n = (i64::from(x1) - i64::from(x0) + 1)
                .checked_mul(i64::from(z1) - i64::from(z0) + 1)?;
            usize::try_from(n).ok()
        }
        fn visit(b: Aabb, budget: &mut usize, mut f: impl FnMut((i32, i32))) -> Option<()> {
            let (x0, z0, x1, z1) = cells(b)?;
            *budget = budget.checked_sub(Self::count(b)?)?;
            for x in x0..=x1 {
                for z in z0..=z1 {
                    f((x, z));
                }
            }
            Some(())
        }
        fn insert(&mut self, i: u32, b: Aabb, budget: &mut usize) -> Option<()> {
            Self::visit(b, budget, |cell| self.map.entry(cell).or_default().push(i))
        }
        fn query(&self, b: Aabb, budget: &mut usize, mut f: impl FnMut(u32)) -> Option<()> {
            let mut found = 0usize;
            Self::visit(b, budget, |cell| {
                if let Some(list) = self.map.get(&cell) {
                    found += list.len();
                    list.iter().copied().for_each(&mut f);
                }
            })?;
            *budget = budget.checked_sub(found)?;
            Some(())
        }
    }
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
    // Joining two mobs that can't reach each other only costs parallelism, never the
    // result, so the plan works in columns of CELL blocks: every mob of a column is one
    // island, and a column joins every column its mobs' reaches meet. A column holds the box
    // around its mobs' bodies, around their reads, around its villagers' points of interest
    // and around the village reads of the mobs that make them.
    #[derive(Clone, Copy)]
    struct Column {
        first: u32,
        body: Aabb,
        sense: Aabb,
        claims: Option<Aabb>,
        village_reads: Option<Aabb>,
    }
    let widen = |a: Option<Aabb>, b: Option<Aabb>| match (a, b) {
        (Some(a), Some(b)) => Some(union_box(a, b)),
        (a, b) => a.or(b),
    };
    let mut columns: Vec<Column> = Vec::new();
    let mut column_of = FxHashMap::<(i32, i32), u32>::default();
    let mut index = FxHashMap::<u32, u32>::default();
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
    let (mut bodies, mut claims) = (Cells::default(), Cells::default());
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
    for col in &columns {
        bodies
            .query(col.sense, &mut budget, |j| {
                let other = &columns[j as usize];
                if other.body.intersects(col.sense) {
                    sets.join(col.first, other.first);
                }
            })
            .ok_or(Verdict::OverBudget)?;
        if let Some(reads) = col.village_reads {
            let mut meet = |j: u32| {
                let other = &columns[j as usize];
                if other.claims.is_some_and(|b| b.intersects(reads)) {
                    sets.join(col.first, other.first);
                }
            };
            // A village read covers some four hundred cells, and a level has few claiming
            // columns: testing each of them finds the same ones for less.
            if claiming.len() < Cells::count(reads).ok_or(Verdict::OverBudget)? {
                budget = budget
                    .checked_sub(claiming.len())
                    .ok_or(Verdict::OverBudget)?;
                claiming.iter().copied().for_each(&mut meet);
            } else {
                claims
                    .query(reads, &mut budget, &mut meet)
                    .ok_or(Verdict::OverBudget)?;
            }
        }
    }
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

/// The plan does not depend on the size of the cells it finds the boxes by: at the columns'
/// own size (`CELL`) and at smaller and larger ones, every random scene gives the groups the
/// plan gave before `INDEX_CELL` ([`plan_before_index_cells`]), or keeps the tick serial for
/// the same reason, and its census finds the same islands; so does `islands_why`, the tick's
/// own entry.
#[test]
fn the_plan_is_the_same_whatever_cells_find_the_boxes() {
    let (mut cases, mut grouped) = (0, 0);
    for seed in 0..48 {
        let list = random_scene(seed);
        for lanes in [2, 4, 7] {
            let census_of = |census: Census| (census.ticking, census.islands, census.largest);
            let plan = |cell: f64| {
                let mut census = Census::default();
                let plan = islands_in_cells(&list, lanes, &mut census, cell);
                (plan.map(|p| p.groups), census_of(census))
            };
            let expected = {
                let mut census = Census::default();
                let plan = plan_before_index_cells(&list, lanes, &mut census);
                (plan.map(|p| p.groups), census_of(census))
            };
            assert_ne!(
                expected.0,
                Err(Verdict::OverBudget),
                "seed {seed}: too big a scene"
            );
            cases += 1;
            grouped += usize::from(expected.0.is_ok());
            for cell in [CELL, 24.0, INDEX_CELL, 64.0, 128.0] {
                let found = plan(cell);
                assert_eq!(
                    found, expected,
                    "seed {seed}, {lanes} lanes, cells of {cell}"
                );
            }
            let tick = {
                let mut census = Census::default();
                let plan = islands_why(&list, lanes, &mut census);
                (plan.map(|p| p.groups), census_of(census))
            };
            assert_eq!(tick, expected, "seed {seed}, {lanes} lanes: islands_why");
        }
    }
    assert!(
        grouped * 4 > cases,
        "too few scenes split ({grouped} of {cases})"
    );
}

#[test]
fn parallel_spatial_merges_ranges_and_matches_serial_budget() {
    if horizon_client::parallel::helpers() < 2 {
        eprintln!("skipping parallel spatial test: at least two tick helpers are required");
        return;
    }
    const WORKERS: usize = 2;
    const TEST_MIN_RANGE: usize = 4;
    // Two four-column ranges. Bodies 3 and 4 meet across the split;
    // column 0 also reads a claim from column 7 in the second range.
    let columns: Vec<_> = [0.0, 20.0, 40.0, 60.0, 80.0, 1000.0, 2000.0, 175.0]
        .into_iter()
        .enumerate()
        .map(|(i, x)| {
            let first = i as u32;
            let reach = at(first, x, 0.0);
            Column {
                first,
                body: reach.body,
                sense: reach.sense,
                claims: (i == 7).then(|| grow(reach.body, POI_CLAIM)),
                village_reads: (i == 0).then(|| grow(reach.body, VILLAGE_SENSE)),
            }
        })
        .collect();
    assert_eq!(columns.len(), WORKERS * TEST_MIN_RANGE);

    let mut bodies = Cells::new(INDEX_CELL, columns.len());
    let mut claims = Cells::new(INDEX_CELL, 0);
    let mut claiming = Vec::new();
    let mut budget = PLAN_BUDGET;
    for col in &columns {
        bodies.insert(col.first, col.body, &mut budget).unwrap();
        if let Some(bounds) = col.claims {
            claims.insert(col.first, bounds, &mut budget).unwrap();
            claiming.push(col.first);
        }
    }
    let run = |workers, mut left| {
        let mut sets = Sets {
            parent: (0..columns.len() as u32).collect(),
        };
        connect_columns(
            &columns,
            &bodies,
            &claims,
            &claiming,
            &mut sets,
            &mut left,
            workers,
            TEST_MIN_RANGE,
        )?;
        let roots: Vec<_> = (0..columns.len() as u32).map(|i| sets.find(i)).collect();
        Ok::<_, Verdict>((roots, left))
    };

    let serial = run(1, budget).unwrap();
    assert_eq!(serial.0, vec![0, 0, 0, 0, 0, 5, 6, 0]);
    assert_eq!(run(WORKERS, budget).unwrap(), serial);
    let spent = budget - serial.1;
    // The exact total fits, even though the first range spends more than half.
    assert_eq!(run(WORKERS, spent), Ok((serial.0, 0)));
    // Both ranges fit this cap individually, but their sum exceeds it.
    assert_eq!(run(1, spent - 1), Err(Verdict::OverBudget));
    assert_eq!(run(WORKERS, spent - 1), Err(Verdict::OverBudget));
    assert_eq!(run(WORKERS, 0), Err(Verdict::OverBudget));
}

/// A mob with a one-block body at (x, z), reading 34 blocks around it (`MIN_SENSE` + `SLACK`).
fn at(id: u32, x: f64, z: f64) -> Reach {
    let feet = Vec3::new(x, 64.0, z);
    let body = grow(Aabb::new(feet, Vec3::new(x + 1.0, 65.0, z + 1.0)), SLACK);
    Reach {
        at: (x, z),
        ticking: true,
        body,
        sense: grow(body, MIN_SENSE + SLACK),
        village_reads: None,
        claims: None,
        id,
        links: Vec::new(),
        raid: None,
        away: Vec::new(),
    }
}

/// `count` mobs around (x, z), ids from `first`.
fn herd(first: u32, count: u32, x: f64, z: f64) -> Vec<Reach> {
    (0..count)
        .map(|k| at(first + k, x + f64::from(k % 8), z + f64::from(k / 8)))
        .collect()
}

/// The group holding each mob of the list.
fn group_of(plan: &Plan, n: usize) -> Vec<usize> {
    let mut of = vec![usize::MAX; n];
    for (g, members) in plan.groups.iter().enumerate() {
        for &k in members {
            assert_eq!(of[k], usize::MAX, "mob {k} is in two groups");
            of[k] = g;
        }
    }
    assert!(of.iter().all(|&g| g != usize::MAX), "a mob is in no group");
    of
}

/// Herds far apart, their mobs interleaved in the list: one group each, every group in list
/// order.
#[test]
fn far_herds_go_to_their_own_groups_in_list_order() {
    let (a, b) = (herd(0, 200, 0.0, 0.0), herd(1000, 200, 1000.0, 0.0));
    let list: Vec<Reach> = a.into_iter().zip(b).flat_map(|(a, b)| [a, b]).collect();
    let plan = islands(&list, 2).expect("two herds split");
    let of = group_of(&plan, list.len());
    for (k, r) in list.iter().enumerate() {
        assert_eq!(of[k], of[(r.id >= 1000) as usize], "mob {}", r.id);
    }
    assert_ne!(of[0], of[1]);
    assert!(plan.groups.iter().all(|g| g.is_sorted()));
}

/// A herd whose reads meet another's bodies joins it; a herd out of reach stays apart, and
/// so does one past the reach a mob's move and sense add up to.
#[test]
fn herds_within_reach_share_an_island() {
    let mut list = herd(0, 150, 0.0, 0.0);
    // 30 blocks past the first herd's edge: within its 34 blocks of sense.
    list.extend(herd(1000, 150, 38.0, 0.0));
    list.extend(herd(2000, 150, 500.0, 0.0));
    list.extend(herd(3000, 150, 1000.0, 0.0));
    let plan = islands(&list, 4).expect("three islands");
    let of = group_of(&plan, list.len());
    assert_eq!(of[0], of[150], "within reach");
    assert_ne!(of[0], of[300]);
    assert_ne!(of[300], of[450]);
    assert_eq!(plan.groups.len(), 3);
}

/// Mobs linked by id (a target, a leash, a raid...) share an island at any distance.
#[test]
fn links_join_mobs_at_any_distance() {
    let mut list = herd(0, 150, 0.0, 0.0);
    list.extend(herd(1000, 150, 1000.0, 0.0));
    list.extend(herd(2000, 150, 2000.0, 0.0));
    list.extend(herd(3000, 150, 3000.0, 0.0));
    list[5].links.push(1007);
    list[460].raid = Some(9);
    list[301].raid = Some(9);
    let plan = islands(&list, 4).expect("two islands");
    let of = group_of(&plan, list.len());
    assert_eq!(of[0], of[150], "the link");
    assert_eq!(of[300], of[450], "the raid");
    assert_ne!(of[0], of[300]);
    // An id that isn't in the list joins nothing.
    list[5].links = vec![99_999];
    assert_eq!(islands(&list, 4).expect("three islands").groups.len(), 3);
}

/// A villager's points of interest join the mobs that read the village data near them.
#[test]
fn village_readers_join_the_villagers_they_read() {
    let mut list = herd(0, 150, 0.0, 0.0);
    list.extend(herd(1000, 150, 1000.0, 0.0));
    list.extend(herd(2000, 150, 2000.0, 0.0));
    // A villager of the first herd claims a bed 600 blocks away; a mob of the third herd
    // reads the villages around it.
    let bed = point_box([600, 64, 0]);
    list[3].claims = Some(union_box(grow(list[3].body, POI_CLAIM), bed));
    list[300].village_reads = Some(grow(point_box([600, 64, 0]), 4.0));
    let plan = islands(&list, 3).expect("two islands");
    let of = group_of(&plan, list.len());
    assert_eq!(of[0], of[300]);
    assert_ne!(of[0], of[150]);
}

/// Exercise the actual Mob/Seen-to-reach conversion, not just hand-built planner boxes.
#[test]
#[ignore = "needs the upstream-parallel-mobs feature and prepared resources"]
fn actual_reaches_cover_links_villages_and_bounded_moves() {
    let mut resources = None;
    let mut game = super::super::super::native_machines::tests::server_game(&mut resources);
    game.spawn_mob(
        "minecraft:enderman",
        [0.5, 180.0, 0.5],
        true,
        SpawnSite::Plain,
    )
    .unwrap();
    let enderman = game.mobs.pop().unwrap();
    game.spawn_mob("minecraft:cow", [0.5, 65.0, 0.5], true, SpawnSite::Plain)
        .unwrap();
    let kind = Arc::clone(&game.mobs[0].kind);
    let mut mobs: Vec<_> = (0..400)
        .map(|i| {
            let x = f64::from(i / 100 * 1000 + i % 8);
            let z = f64::from(i % 100 / 8);
            let key = (x as i32 >> 4, z as i32 >> 4);
            if !game.world.chunks.contains_key(&key) {
                game.world.chunks.insert(
                    key,
                    Arc::new(horizon_client::chunk::Chunk::empty(key.0, key.1)),
                );
            }
            Mob::new(i, Arc::clone(&kind), Vec3::new(x, 65.0, z), 0.0)
        })
        .collect();
    let mut snapshot: Vec<_> = mobs.iter().map(|m| m.seen(None, game.items())).collect();
    // A bell in the first herd's acquisition range, placed before `turns` borrows
    // the world (the claim assertions below read it through `reaches`).
    let bell = game
        .pack
        .assets
        .registry
        .default_state("minecraft:bell")
        .unwrap();
    // No mob stands in the bell's chunk.
    game.world
        .chunks
        .insert((1, 0), Arc::new(horizon_client::chunk::Chunk::empty(1, 0)));
    game.world.set(20, 65, 0, bell).unwrap();
    let base = game.mob_world_base(&[]);
    let players = super::super::super::natural_spawning::NearestPlayers::new(&[]);
    let nearest = super::super::prep::MobsNearest::new(
        &players,
        &super::super::prep::positions(&mobs),
        false,
    );
    let turns = Turns {
        base: &base,
        ticking: &|_, _| true,
        listed: &|_, _| true,
        lazy: &|_| false,
        nearest: &nearest,
        single_player: Some(None),
        canceled: &|_| false,
        difficulty: &|_, _| horizon_client::mobs::spawning::LocalDifficulty::new(2, 0, 0, 0.0),
        moon: &|_| None,
        cached_difficulty: None,
        cached_moon: Vec::new(),
    };
    // The host player stands in the third herd.
    let owners = [([0, 0, 0, 7], Vec3::new(2003.5, 65.0, 3.5))];
    let plan = |mobs: &[Mob], snapshot: &[Seen]| {
        islands(&reaches(mobs, snapshot, &turns, &owners).unwrap(), 4).unwrap()
    };
    assert_eq!(plan(&mobs, &snapshot).groups.len(), 4);
    // A villager holding no point of interest, with no POI block within acquisition
    // range, claims nothing (#15519: herds of villagers ticked serially on the whole
    // acquisition box alone); the bell above at (20, 65, 0) is one a villager of the
    // first herd could claim this tick:
    snapshot[300].species = Species::Villager;
    let r = &reaches(&mobs, &snapshot, &turns, &owners).unwrap()[300];
    assert!(r.claims.is_none(), "nothing held, no POI block to claim");
    snapshot[300].species = Species::Cow;
    snapshot[0].species = Species::Villager;
    let r = &reaches(&mobs, &snapshot, &turns, &owners).unwrap()[0];
    let claimed = r.claims.expect("the bell in range is claimable");
    assert!(
        claimed.min(Axis::X) <= 20.0 && claimed.max(Axis::X) >= 21.0,
        "the bell at 20 is among its claims: {claimed:?}"
    );
    // Boxes extending past the world's Y limits must clamp rather than panic or drop POIs.
    assert!(
        horizon_client::mobs::villager_brain::pois_in_block_box(
            turns.base,
            [0, -200, -10],
            [40, 400, 10],
        )
        .contains(&[20, 65, 0]),
        "out-of-world Y bounds clamp to the world and still find the bell"
    );
    assert!(
        horizon_client::mobs::villager_brain::pois_in_block_box(
            turns.base,
            [0, 400, -10],
            [40, 500, 10],
        )
        .is_empty(),
        "boxes wholly outside the world's Y limits return no POIs"
    );
    snapshot[0].species = Species::Cow;
    assert_eq!(plan(&mobs, &snapshot).groups.len(), 4);
    for relation in 0..9 {
        let mut linked = snapshot.clone();
        match relation {
            0 => linked[0].target = Some(Who::Mob(100)),
            1 => linked[0].hurt_by = Some((Who::Mob(100), 1)),
            2 => linked[0].leash = Some(leash::Holder::Mob(100)),
            3 => linked[0].vehicle = Some(100),
            4 => linked[0].caravan = 101,
            5 => linked[0].school.0 = Some(100),
            6 => mobs[0].mount = Some(100),
            7 => mobs[0].last_hurt_mob = Some((100, 0)),
            _ => mobs[0].extra.rider = Some(100),
        }
        let of = group_of(&plan(&mobs, &linked), mobs.len());
        assert_eq!(of[0], of[100], "relation {relation}");
        assert_ne!(of[0], of[200]);
        mobs[0].mount = None;
        mobs[0].last_hurt_mob = None;
        mobs[0].extra.rider = None;
    }
    horizon_client::mobs::raider::state_mut(&mut mobs[0]).raid_id = Some(7);
    horizon_client::mobs::raider::state_mut(&mut mobs[100]).raid_id = Some(7);
    let of = group_of(&plan(&mobs, &snapshot), mobs.len());
    assert_eq!(of[0], of[100], "one raid cannot split");
    horizon_client::mobs::raider::state_mut(&mut mobs[0]).raid_id = None;
    horizon_client::mobs::raider::state_mut(&mut mobs[100]).raid_id = None;
    snapshot[0].species = Species::Villager;
    snapshot[0].bed = Some([2000, 65, 0]);
    snapshot[200].species = Species::IronGolem;
    let of = group_of(&plan(&mobs, &snapshot), mobs.len());
    assert_eq!(of[0], of[200], "a remote bed reaches its village reader");
    assert_ne!(of[0], of[100]);
    snapshot[0].species = Species::Cow;
    snapshot[0].bed = None;
    snapshot[200].species = Species::Cow;
    assert_eq!(plan(&mobs, &snapshot).groups.len(), 4);
    let unchanged = mobs[0].clone();
    // A wither's side head keeps its target by id (`wither::target_pos`).
    snapshot[0].species = Species::Wither;
    mobs[0].extra.ints[1] = 100;
    let of = group_of(&plan(&mobs, &snapshot), mobs.len());
    assert_eq!(of[0], of[100], "a wither's head target");
    assert_ne!(of[0], of[200]);
    mobs[0] = unchanged.clone();
    // A warden's suspect, kept in its anger.
    snapshot[0].species = Species::Warden;
    let mut warden = horizon_client::mobs::warden::Warden::default();
    warden.anger.increase(Who::Mob(300), 80);
    mobs[0].extra.warden = Some(Box::new(warden));
    let of = group_of(&plan(&mobs, &snapshot), mobs.len());
    assert_eq!(of[0], of[300], "a warden's suspect");
    assert_ne!(of[0], of[100]);
    snapshot[0].species = Species::Cow;
    mobs[0] = unchanged.clone();
    // A pet joins the mobs near its owner, and only those; another player's pet nothing.
    mobs[0].extra.owner = Some([0, 0, 0, 7]);
    let of = group_of(&plan(&mobs, &snapshot), mobs.len());
    assert_eq!(of[0], of[200], "the pet's owner stands in the third herd");
    assert_ne!(of[0], of[100]);
    assert_ne!(of[0], of[300]);
    mobs[0].extra.owner = Some([0, 0, 0, 8]);
    assert_eq!(plan(&mobs, &snapshot).groups.len(), 4, "no such owner here");
    mobs[0] = unchanged.clone();
    // A nearby teleport candidate can land far below the enderman.
    let watch = [enderman.seen(None, game.items())];
    let reach = reaches(std::slice::from_ref(&enderman), &watch, &turns, &owners).unwrap();
    let landing = enderman.bounds_at(Vec3::new(20.5, 65.0, 0.5));
    assert!(enderman.position.y - landing.min(Axis::Y) > jump(Species::Enderman));
    for axis in [Axis::X, Axis::Y, Axis::Z] {
        assert!(reach[0].body.min(axis) <= landing.min(axis));
        assert!(reach[0].body.max(axis) >= landing.max(axis));
    }
    // One that is angry or hurt keeps one jump; hurts of two kinds may each send it away in one turn.
    let east = |m: &Mob| {
        let reach = reaches(std::slice::from_ref(m), &watch, &turns, &owners).unwrap();
        reach[0].body.max(Axis::X)
    };
    let mut hurt = enderman.clone();
    hurt.fire_ticks = 20;
    assert_eq!(east(&hurt), east(&enderman));
    hurt.extra.counter2 = 1;
    let farther = east(&hurt) - east(&enderman);
    assert!(
        (farther - jump(Species::Enderman)).abs() < 1e-9,
        "{farther}"
    );
    // Chorus fruit: half its 16-block diameter around the mob, and down to the world's floor.
    mobs[0]
        .extra
        .set_main_hand(Some("minecraft:chorus_fruit".into()));
    let r = &reaches(&mobs, &snapshot, &turns, &owners).unwrap()[0];
    let plain = &reaches(
        std::slice::from_ref(&unchanged),
        &snapshot[..1],
        &turns,
        &owners,
    )
    .unwrap()[0];
    assert!((r.body.max(Axis::X) - plain.body.max(Axis::X) - 9.0).abs() < 1e-9);
    assert!(r.body.min(Axis::Y) < -1e9);
    assert_eq!(plan(&mobs, &snapshot).groups.len(), 4, "its own herd only");
    mobs[0] = unchanged.clone();
    // A tame cat's morning gift lands within 6 blocks of it and down to the ground, or of the
    // player who holds its lead.
    snapshot[0].species = Species::Cat;
    mobs[0].extra.tame = true;
    let r = &reaches(&mobs, &snapshot, &turns, &owners).unwrap()[0];
    assert!((r.body.max(Axis::X) - plain.body.max(Axis::X) - GIFT_HOP).abs() < 1e-9);
    assert!(r.body.min(Axis::Y) < -1e9 && r.away.is_empty());
    assert_eq!(plan(&mobs, &snapshot).groups.len(), 4, "its own herd only");
    mobs[0].extra.leash = Some(leash::Holder::Player);
    let of = group_of(&plan(&mobs, &snapshot), mobs.len());
    assert_eq!(of[0], of[200], "the holder stands in the third herd");
    assert_ne!(of[0], of[100]);
    snapshot[0].species = Species::Cow;
    mobs[0] = unchanged.clone();
    // Changed locomotion grows the reach by its bound, even from rest and with NoAI: a
    // Speed II effect by a few blocks, a speed of 128 to the next herd, not the one after.
    mobs[0]
        .extra
        .effects
        .push(horizon_client::mobs::StoredEffect::new(
            "minecraft:speed",
            100,
            1,
        ));
    let speedy = reaches(&mobs, &snapshot, &turns, &owners).unwrap()[0].body;
    let grown = speedy.max(Axis::X) - plain.body.max(Axis::X);
    assert!(grown > 1.0 && grown < 10.0, "{grown}");
    assert_eq!(plan(&mobs, &snapshot).groups.len(), 4);
    mobs[0] = unchanged.clone();
    for attr in [
        horizon_client::mobs::finalize::Attr::MovementSpeed,
        horizon_client::mobs::finalize::Attr::FlyingSpeed,
    ] {
        horizon_client::mobs::finalize::set_base(&mut mobs[0], attr, 128.0);
        mobs[0].no_ai = true;
        let of = group_of(&plan(&mobs, &snapshot), mobs.len());
        assert_eq!(of[0], of[100], "{attr:?}");
        assert_ne!(of[0], of[200], "{attr:?}");
        mobs[0] = unchanged.clone();
    }
    let bad = |mobs: &[Mob], snapshot: &[Seen]| {
        let bad = reaches_why(mobs, snapshot, &turns, &owners).err().unwrap();
        (bad.verdict, bad.mob.map(|m| m.0))
    };
    mobs[0].velocity.x = f64::NAN;
    assert_eq!(
        bad(&mobs, &snapshot),
        (Verdict::UnboundedState, Some(snapshot[0].id))
    );
    mobs[0] = unchanged;
    mobs[0].position.y = f64::NAN;
    assert_eq!(
        bad(&mobs, &snapshot),
        (Verdict::UnboundedState, Some(snapshot[0].id))
    );
    assert_eq!(
        bad(&mobs, &snapshot[..399]),
        (Verdict::UnboundedLists, None)
    );
    // Who reads the villages, by day and by night (`reads_villages`), whatever the lanes.
    let mut day = game.mob_world_base(&[]);
    day.daylight = true;
    let mut night = game.mob_world_base(&[]);
    night.daylight = false;
    let readers = [
        (Species::Villager, true, true),
        (Species::IronGolem, true, true),
        (Species::Fox, true, true),
        (Species::Zombie, false, true),
        (Species::Husk, false, true),
        (Species::ZombieVillager, false, true),
        (Species::Drowned, false, false),
        (Species::ZombifiedPiglin, false, false),
        (Species::Cow, false, false),
    ];
    for (species, by_day, by_night) in readers {
        let mut seen = snapshot[1..2].to_vec();
        seen[0].species = species;
        for (base, reads) in [(&day, by_day), (&night, by_night)] {
            let turns = Turns {
                base,
                ticking: &|_, _| true,
                listed: &|_, _| true,
                lazy: &|_| false,
                nearest: &nearest,
                single_player: Some(None),
                canceled: &|_| false,
                difficulty: &|_, _| {
                    horizon_client::mobs::spawning::LocalDifficulty::new(2, 0, 0, 0.0)
                },
                moon: &|_| None,
                cached_difficulty: None,
                cached_moon: Vec::new(),
            };
            let r = &reaches(&mobs[1..2], &seen, &turns, &[]).unwrap()[0];
            let by = if base.daylight { "day" } else { "night" };
            assert_eq!(r.village_reads.is_some(), reads, "{species:?} by {by}");
        }
    }
    // A random teleport of a mob outside the world border lands at the border's edge, however
    // far that is; one inside it has no such place.
    let border =
        horizon_core::geometry::border::BorderGeometry::new([0.0, 0.0], 200.0, 29_999_984).unwrap();
    let mut bordered = game.mob_world_base(&[]);
    bordered.border = Some(&border);
    let turns = Turns {
        base: &bordered,
        ticking: &|_, _| true,
        listed: &|_, _| true,
        lazy: &|_| false,
        nearest: &nearest,
        single_player: Some(None),
        canceled: &|_| false,
        difficulty: &|_, _| horizon_client::mobs::spawning::LocalDifficulty::new(2, 0, 0, 0.0),
        moon: &|_| None,
        cached_difficulty: None,
        cached_moon: Vec::new(),
    };
    for (x, places) in [(0.5, 0), (500.5, 1)] {
        let mut mob = enderman.clone();
        mob.position.x = x;
        let watch = [mob.seen(None, game.items())];
        let reach = reaches(std::slice::from_ref(&mob), &watch, &turns, &[]).unwrap();
        assert_eq!(reach[0].away.len(), places, "at {x}");
        if let Some(edge) = reach[0].away.first() {
            assert!(edge.body.min(Axis::X) <= 100.0 && edge.body.max(Axis::X) >= 100.0);
            assert!(edge.body.max(Axis::X) < reach[0].body.min(Axis::X));
        }
    }
}

/// A later id is visible frozen without waiting; an earlier id waits for its publication,
/// and a lane that unwinds without publishing releases the lookup instead of hanging it.
#[test]
#[ignore = "needs the upstream-parallel-mobs feature and prepared resources"]
fn foreign_lookup_observes_serial_visibility_and_unwind() {
    let mut resources = None;
    let mut game = super::super::super::native_machines::tests::server_game(&mut resources);
    game.spawn_mob("minecraft:cow", [0.5, 65.0, 0.5], true, SpawnSite::Plain)
        .unwrap();
    let template = game.mobs[0].seen(None, game.items());
    let (sent, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let draws = OrderedDraws::new(&horizon_core::random::LegacyRandom::new(7), 2);
        let mut frozen = vec![template.clone(), template];
        frozen[0].id = 10;
        frozen[1].id = 11;
        let board = Board {
            index: [(10, 0), (11, 1)].into_iter().collect(),
            frozen,
            published: vec![OnceLock::new(), OnceLock::new()],
            lane_of: vec![0, 1],
            lanes: 2,
            draws,
        };
        let foreign = Foreign {
            board: &board,
            reader: Cell::new(0),
        };
        assert_eq!(foreign.seen(11).unwrap().position, board.frozen[1].position);
        assert!(foreign.seen(999).is_none());
        std::thread::scope(|s| {
            s.spawn(|| {
                let mut random = board.draws.lane(0);
                let _done = random.lane_done();
                random.begin_item(0);
                let publisher = Foreign {
                    board: &board,
                    reader: Cell::new(0),
                };
                let mut moved = board.frozen[0].clone();
                moved.position.x = 42.0;
                publisher.publish(0, &moved);
            });
            let later = Foreign {
                board: &board,
                reader: Cell::new(1),
            };
            assert_eq!(later.seen(10).unwrap().position.x, 42.0);
        });
        let missing = Board {
            published: vec![OnceLock::new(), OnceLock::new()],
            draws: OrderedDraws::new(&horizon_core::random::LegacyRandom::new(7), 2),
            ..board
        };
        std::thread::scope(|s| {
            let earlier = s.spawn(|| {
                let random = missing.draws.lane(0);
                let _done = random.lane_done();
                panic!("turn failed before publication");
            });
            let later = Foreign {
                board: &missing,
                reader: Cell::new(1),
            };
            assert!(later.seen(10).is_none());
            assert!(earlier.join().is_err());
        });
        let _ = sent.send(());
    });
    finished
        .recv_timeout(std::time::Duration::from_secs(20))
        .expect("foreign wait released");
}

#[test]
#[ignore = "needs the upstream-parallel-mobs feature and prepared resources"]
fn moved_riders_use_loaded_and_ticking_state_at_their_turn() {
    let mut resources = None;
    let mut game = super::super::super::native_machines::tests::server_game(&mut resources);
    game.spawn_mob("minecraft:cow", [0.5, 65.0, 0.5], true, SpawnSite::Plain)
        .unwrap();
    let kind = Arc::clone(&game.mobs[0].kind);
    game.world.chunks.insert(
        (62, 0),
        Arc::new(horizon_client::chunk::Chunk::empty(62, 0)),
    );
    let mut mobs: Vec<_> = [1.5, 0.5, 1001.5, 1001.5]
        .into_iter()
        .enumerate()
        .map(|(i, x)| {
            let mut m = Mob::new(
                i as u32 + 10,
                Arc::clone(&kind),
                Vec3::new(x, 65.0, 0.5),
                0.0,
            );
            m.no_ai = true;
            m.persistent = true;
            // Numbered as the level's rows are, or each run's own list numbers them anew.
            m.join = horizon_client::join_seq::JoinSeq::next();
            m
        })
        .collect();
    horizon_client::mobs::riders::link_slots(&mut mobs, 11, 10);
    horizon_client::mobs::riders::link_slots(&mut mobs, 13, 12);
    let snapshot: Vec<_> = mobs.iter().map(|m| m.seen(None, game.items())).collect();
    // A passenger is repositioned after the initial snapshot: one enters the ticking area,
    // another leaves the loaded area. The turn must not reuse those initial roles.
    mobs[1].position.x = 1.5;
    mobs[3].position.x = 1024.5;
    let base = game.mob_world_base(&[]);
    let players = super::super::super::natural_spawning::NearestPlayers::new(&[]);
    let nearest = super::super::prep::MobsNearest::new(
        &players,
        &super::super::prep::positions(&mobs),
        false,
    );
    let ticking = |x: i32, _: i32| x.rem_euclid(1000) >= 1;
    let mut turns = Turns {
        base: &base,
        ticking: &ticking,
        listed: &|_, _| true,
        lazy: &|_| false,
        nearest: &nearest,
        single_player: Some(None),
        canceled: &|_| false,
        difficulty: &|_, _| horizon_client::mobs::spawning::LocalDifficulty::new(2, 0, 0, 0.0),
        moon: &|_| None,
        cached_difficulty: None,
        cached_moon: Vec::new(),
    };
    let start = Start {
        events: Vec::new(),
        random: LevelRandom::for_level(horizon_core::random::LegacyRandom::new(7)),
        guests: Vec::new(),
        player: None,
        bindings: Default::default(),
        died: Default::default(),
        ticked: Default::default(),
    };
    let shared = Shared {
        uuid: None,
        level_id: "minecraft:overworld",
        path_changes: &[],
        guest_ids: &[],
        guest_identities: &[],
        credits: &[],
        hurt_targets: &Default::default(),
        items: game.items(),
        registry: game.pack.assets.registry,
        block_registries: &game.pack.block_registries,
        damage_hooks: &game.damage_hooks,
    };
    let mut serial = Group::new(mobs.clone(), snapshot.clone(), start.clone());
    serial.run(&mut turns, &shared, None);
    turns.cached_difficulty = None;
    let grouped = Islands {
        uuid: None,
        ticking: &|| Box::new(ticking),
        listed: &|| Box::new(|_, _| true),
        host: HostSerial::default(),
    }
    .run(
        Plan {
            groups: vec![vec![0, 1], vec![2, 3]],
        },
        &mut mobs,
        snapshot,
        start,
        &mut turns,
        &shared,
    );
    let expected: FxHashSet<_> = [10, 11, 12].into_iter().collect();
    assert_eq!(serial.ticked, expected);
    assert_eq!(grouped.ticked, expected);
    // The mobs are back in the rows, in the list's order; the result holds none.
    assert!(grouped.mobs.is_empty());
    assert_eq!(
        mobs.iter().map(|m| m.id).collect::<Vec<_>>(),
        [10, 11, 12, 13]
    );
    assert_eq!(difference(&serial, &grouped, &mobs), None);
}

/// The loop stays serial with too few ticking mobs, one island holding most of them, or one
/// lane; resting mobs weigh nothing.
#[test]
fn small_or_lopsided_loops_run_serially() {
    let mut list = herd(0, 100, 0.0, 0.0);
    list.extend(herd(1000, 100, 1000.0, 0.0));
    assert!(islands(&list, 2).is_none(), "200 ticking mobs");
    list.extend(herd(2000, 100, 2000.0, 0.0));
    assert!(islands(&list, 2).is_some());
    assert!(islands(&list, 1).is_none(), "one lane");
    let mut lopsided = herd(0, 400, 0.0, 0.0);
    lopsided.extend(herd(1000, 100, 1000.0, 0.0));
    assert!(islands(&lopsided, 2).is_none(), "one island holds 4 in 5");
    // The small herd's resting mobs leave the big one 400 of 400 ticking mobs.
    let mut resting = herd(0, 300, 0.0, 0.0);
    resting.extend(herd(1000, 300, 1000.0, 0.0).into_iter().map(|r| Reach {
        ticking: false,
        ..r
    }));
    assert!(islands(&resting, 2).is_none());
}

/// A serial tick says why: the verdict the `mob_islands.ticks` counter is labelled with, and
/// what the plan found (how many tick, how many islands, the largest) when it got that far.
#[test]
fn a_serial_tick_names_its_rule() {
    let why = |list: &[Reach], lanes| {
        let mut census = Census::default();
        let verdict = islands_why(list, lanes, &mut census).err();
        (verdict, (census.ticking, census.islands, census.largest))
    };
    let mut few = herd(0, 100, 0.0, 0.0);
    few.extend(herd(1000, 100, 1000.0, 0.0));
    assert_eq!(why(&few, 2), (Some(Verdict::FewTicking), (200, 0, 0)));
    let mut three = few.clone();
    three.extend(herd(2000, 100, 2000.0, 0.0));
    assert_eq!(why(&three, 1), (Some(Verdict::OneLane), (300, 0, 0)));
    assert_eq!(why(&three, 2), (None, (300, 3, 100)));
    let mut lopsided = herd(0, 400, 0.0, 0.0);
    lopsided.extend(herd(1000, 100, 1000.0, 0.0));
    assert_eq!(why(&lopsided, 2), (Some(Verdict::OneIsland), (500, 2, 400)));
}

fn separated_herds_game<'a>(
    resources: &'a mut Option<std::sync::Arc<crate::game::Resources>>,
) -> Game<'a> {
    let mut game = super::super::super::native_machines::tests::server_game(resources);
    game.build_registries();
    game.set_allow_commands(true);
    let feet = Vec3::new(104.5, 65.0, 8.5);
    game.player = Some(horizon_client::motion::PlayerMotion::new(game.motion, feet).unwrap());
    for x in -3..=16 {
        for z in -3..=3 {
            let chunk = horizon_client::chunk::Chunk::empty(x, z);
            game.world.chunks.insert((x, z), Arc::new(chunk));
        }
    }
    game.update_chunk_tickets();
    let stone = game.pack.assets.registry.default_state("minecraft:stone");
    let kinds = [
        "pig",
        "cow",
        "sheep",
        "chicken",
        "wolf",
        "rabbit",
        "goat",
        "frog",
        "armadillo",
        "camel",
    ];
    for herd in 0..3 {
        let x0 = 96 * herd;
        for x in x0..x0 + 20 {
            for z in 0..20 {
                game.world.set(x, 64, z, stone.unwrap()).unwrap();
            }
        }
        // Packed 0.6 blocks apart: they push each other.
        for k in 0..110 {
            let x = f64::from(x0 + 2) + f64::from(k % 10) * 0.6;
            let z = 2.0 + f64::from(k / 10) * 0.6;
            let kind = kinds[k as usize % kinds.len()];
            assert!(game.run_command(&format!("summon {kind} {x:.2} 66 {z:.2}")));
        }
    }
    game
}

/// Mob ticks in islands on several threads leave every mob, the level random and the death
/// marks as the serial loop does: three herds of animals far apart, packed so they push each
/// other, some with brains that draw from the level random (no villagers: their village reads
/// reach the next herd).
#[test]
#[ignore = "needs the upstream-parallel-mobs feature and prepared resources"]
fn islands_tick_their_mobs_as_one_thread_does() {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            LANES.with(|l| l.set(None));
            VERIFY.with(|v| v.set(false));
        }
    }
    let _reset = Reset;
    let mut resources = None;
    let mut game = separated_herds_game(&mut resources);
    let (mobs, random, died) = (
        game.mobs.clone(),
        game.world.random.clone(),
        game.died.clone(),
    );
    let mut runs = Vec::new();
    let mut seeds = None;
    for lanes in [1, 3] {
        (game.mobs, game.world.random, game.died) = (mobs.clone(), random.clone(), died.clone());
        LANES.with(|l| l.set(Some(lanes)));
        RAN.with(|r| r.set(0));
        let tick = || {
            for _ in 0..20 {
                game.tick_creature_entities().unwrap();
            }
        };
        if lanes == 1 {
            seeds = Some(horizon_client::random_source::record_seeds(tick).1);
        } else {
            let seeds = seeds.as_ref().unwrap();
            horizon_client::random_source::replay_seeds(Arc::clone(seeds), tick);
            assert!(seeds.complete(), "the same new RNGs were created");
        }
        // `section_seq`'s counter runs on across the runs (see `difference`).
        let left: Vec<String> = game
            .mobs
            .iter()
            .map(|m| {
                let mut m = m.clone();
                m.extra.section_seq = 0;
                format!("{m:?}")
            })
            .collect();
        let mut died: Vec<u32> = game.died.iter().copied().collect();
        died.sort_unstable();
        runs.push((
            left,
            format!("{:?}", game.world.random),
            died,
            RAN.with(Cell::get),
        ));
    }
    assert_eq!(runs[0].3, 0, "one lane runs serially");
    let available = lanes_here(3);
    let grouped = if available > 1 { available } else { 0 };
    assert_eq!(
        runs[1].3, grouped,
        "the islands ran on available hardware, or fell back to serial"
    );
    assert_eq!(runs[0].0.len(), 330);
    assert!(
        runs[0]
            .0
            .iter()
            .zip(&mobs)
            .any(|(a, b)| *a != format!("{b:?}"))
    );
    for (a, b) in runs[0].0.iter().zip(&runs[1].0) {
        assert_eq!(a, b);
    }
    assert_eq!(runs[0].1, runs[1].1, "the level random");
    assert_eq!(runs[0].2, runs[1].2, "the death marks");
    (game.mobs, game.world.random, game.died) = (mobs, random, died);
    VERIFY.with(|v| v.set(true));
    CHECK.with(|c| c.set((0, 0)));
    for _ in 0..20 {
        game.tick_creature_entities().unwrap();
    }
    assert_eq!(
        CHECK.with(Cell::get),
        (if grouped > 1 { 20 } else { 0 }, 0),
        "verify checked every grouped tick, or the hardware cap kept it serial"
    );
}

/// The pushes a turn leaves (`Mob::pushed`, for `[entities] max_collisions`) count one more for
/// the mob and one for each mob it pushed, on the borrowed loop and in groups, and the list goes.
/// A mob's entry made again after its own turn keeps what it had taken before.
#[test]
#[ignore = "needs the upstream-parallel-mobs feature and prepared resources"]
fn a_turns_pushes_count_on_both_sides() {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            LANES.with(|l| l.set(None));
        }
    }
    let _reset = Reset;
    let mut resources = None;
    let mut game = separated_herds_game(&mut resources);
    let ids: Vec<u32> = game.mobs.iter().map(|m| m.id).collect();
    for lanes in [1, 3] {
        LANES.with(|l| l.set(Some(lanes)));
        RAN.with(|r| r.set(0));
        for (at, pushed) in [(0, vec![ids[1], ids[2]]), (2, vec![ids[1]])] {
            game.mobs.iter_mut().nth(at).unwrap().pushed = pushed;
        }
        let capture = CapturePasses::begin();
        game.tick_creature_entities().unwrap();
        let passes = capture.finish();
        let grouped = RAN.with(Cell::get);
        assert_eq!(grouped > 1, lanes_here(lanes) > 1, "{lanes} lanes");
        // The snapshot as the last turn left it, one entry a mob in the order of the list.
        let (what, entries) = &passes[0][1];
        assert_eq!(*what, "snapshot");
        let counted: Vec<&str> = entries
            .split("collisions: ")
            .skip(1)
            .map(|rest| rest.split(|c: char| !c.is_ascii_digit()).next().unwrap())
            .collect();
        assert!(counted.len() >= ids.len());
        assert_eq!(counted[..4], ["2", "2", "2", "0"], "{lanes} lanes");
        assert!(counted[4..].iter().all(|&count| count == "0"));
        assert!(game.mobs.iter().all(|m| m.pushed.is_empty()));
    }
}

/// The lanes `requested` lanes run on, on this machine.
fn lanes_here(requested: usize) -> usize {
    on_helpers(capped_lanes(requested, hardware()))
}

/// A lingering cloud doses each mob at its place in the join order with the islands on, as
/// with one thread (#12183): a cloud that joined between two pigs doses the first after its
/// turn and the second before it, and one that joined after every mob doses after them all.
/// Expected: the 26.3 server's values (`potions/cloud_dose_order_tests.rs`). The first cloud's
/// dose tick runs serially, so verify checks every other tick and not that one.
#[test]
#[ignore = "needs the upstream-parallel-mobs feature and prepared resources"]
fn cloud_doses_keep_the_join_order_on_islands() {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            LANES.with(|l| l.set(None));
            VERIFY.with(|v| v.set(false));
        }
    }
    let _reset = Reset;
    fn pig(game: &mut Game<'_>, n: i32, (x, z): (f64, f64)) {
        let summon = format!("summon pig {x} 65 {z} {{UUID:[I;0,12183,0,{n}],NoAI:1b,Silent:1b}}");
        assert!(game.run_command(&summon), "{summon}");
    }
    fn cloud(game: &mut Game<'_>, (x, z): (f64, f64)) {
        let summon = format!(
            "summon area_effect_cloud {x} 65 {z} {{Radius:1.5f,WaitTime:0,Duration:200,\
                 potion_contents:{{custom_effects:[{{id:\"minecraft:speed\",duration:100}},\
                 {{id:\"minecraft:instant_damage\"}}]}}}}"
        );
        assert!(game.run_command(&summon), "{summon}");
    }
    // Pig `n`: its Speed ticks left, hurt timer and health.
    fn values(game: &Game<'_>, n: i32) -> (i32, i32, f32) {
        let m = game
            .mobs
            .iter()
            .find(|m| game.persist.uuid_of(m.id) == Some([0, 12183, 0, n]))
            .expect("the pig is there");
        let speed = m.extra.effects.iter().find(|e| e.id == "minecraft:speed");
        (speed.map_or(0, |e| e.duration), m.hurt_time, m.health)
    }
    let mut runs = Vec::new();
    for lanes in [1, 3] {
        let mut resources = None;
        let mut game = separated_herds_game(&mut resources);
        // Beside the first herd: pig 1, a cloud, then pig 2; pig 3 under the cloud that
        // joins a tick later, after every mob.
        pig(&mut game, 1, (15.5, 15.5));
        cloud(&mut game, (15.5, 15.5));
        pig(&mut game, 2, (15.5, 15.5));
        pig(&mut game, 3, (15.5, 2.5));
        LANES.with(|l| l.set(Some(lanes)));
        VERIFY.with(|v| v.set(lanes > 1));
        CHECK.with(|c| c.set((0, 0)));
        let (mut ran, mut doses) = (Vec::new(), Vec::new());
        for tick in 1..=6 {
            if tick == 2 {
                cloud(&mut game, (15.5, 2.5));
            }
            RAN.with(|r| r.set(0));
            game.tick_potion_clouds();
            game.tick_creature_entities().unwrap();
            ran.push(RAN.with(Cell::get));
            // The first cloud's dose tick (its fifth), then the second's.
            match tick {
                5 => doses.extend([values(&game, 1), values(&game, 2)]),
                6 => doses.push(values(&game, 3)),
                _ => {}
            }
        }
        runs.push((doses, ran, CHECK.with(Cell::get)));
    }
    // Before its cloud: Speed 100 and hurt timer 10; after it: 99 and 9.
    let want = vec![(100, 10, 7.0), (99, 9, 7.0), (100, 10, 7.0)];
    assert_eq!(runs[0], (want.clone(), vec![0; 6], (0, 0)), "one lane");
    assert_eq!(runs[1].0, want, "three lanes");
    let groups = groups_for(3);
    assert_eq!(runs[1].1[0], groups, "the islands ran before any dose");
    assert_eq!(runs[1].1[5], groups, "and with the doses after every mob");
    let grouped = runs[1].1.iter().filter(|&&g| g > 1).count();
    assert_eq!(runs[1].2, (grouped, 0), "verify checked the grouped ticks");
    assert!(
        grouped == 0 || runs[1].1[4] == 0,
        "the doses between turns ran serially"
    );
}

/// The groups a plan of `islands` islands runs in on three requested lanes, on this machine.
fn groups_for(islands: usize) -> usize {
    let lanes = lanes_here(3);
    if lanes > 1 { islands.min(lanes) } else { 0 }
}

/// Ticks `game`'s mobs through the borrowed loop and on three lanes from the same start.
/// Compare the output of each pass before callbacks consume it, once plain and once under
/// verify. Replay the borrowed loop's RNG seeds in the grouped run. `each` runs before
/// every tick, as a goal would. Return the first grouped tick's lane count.
fn grouped_as_serial<'a>(
    game: &mut Game<'a>,
    ticks: usize,
    what: &str,
    each: fn(&mut Game<'a>),
) -> usize {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            LANES.with(|l| l.set(None));
            VERIFY.with(|v| v.set(false));
        }
    }
    let _reset = Reset;
    let (mobs, random, died) = (
        game.mobs.clone(),
        game.world.random.clone(),
        game.died.clone(),
    );
    let path_writes = game.world.path_writes.clone();
    let mut first = None;
    for verify in [false, true] {
        let mut expected = None;
        let mut seeds = None;
        for requested in [1, 3] {
            // Cloned rows are detached. Restore them through the live owner
            // so the residency journal sees the removals and installations.
            game.mobs.clear();
            game.mobs.restore(
                mobs.clone(),
                horizon_client::join_seq::RestoreOrder::SpawnsFirst,
            );
            game.world.random = random.clone();
            game.died = died.clone();
            game.world.path_writes = path_writes.clone();
            LANES.with(|l| l.set(Some(requested)));
            VERIFY.with(|v| v.set(verify && requested > 1));
            CHECK.with(|c| c.set((0, 0)));
            let mut ran = Vec::new();
            let capture = CapturePasses::begin();
            let tick = || {
                for _ in 0..ticks {
                    each(game);
                    RAN.with(|r| r.set(0));
                    game.tick_creature_entities().unwrap();
                    ran.push(RAN.with(Cell::get));
                }
            };
            if requested == 1 {
                seeds = Some(horizon_client::random_source::record_seeds(tick).1);
                assert!(
                    ran.iter().all(|&g| g == 0),
                    "{what}: one lane runs serially"
                );
            } else {
                let seeds = seeds.take().unwrap();
                horizon_client::random_source::replay_seeds(Arc::clone(&seeds), tick);
                assert!(seeds.complete(), "{what}: the same new RNGs were created");
                first.get_or_insert(ran[0]);
                let grouped = ran.iter().filter(|&&g| g > 1).count();
                let checked = if verify { grouped } else { 0 };
                assert_eq!(CHECK.with(Cell::get), (checked, 0), "{what}: verify");
            }
            let left: Vec<String> = game
                .mobs
                .iter()
                .map(|m| format!("{:?}", without_counters(m)))
                .collect();
            let mut died: Vec<u32> = game.died.iter().copied().collect();
            died.sort_unstable();
            let result = (
                left,
                format!("{:?}", game.world.random),
                died,
                capture.finish(),
            );
            match &expected {
                Some(expected) => assert_eq!(&result, expected, "{what}: grouped as serial"),
                None => expected = Some(result),
            }
        }
    }
    first.unwrap()
}

#[test]
#[ignore = "needs prepared resources and multiple helpers to exercise grouping"]
fn walk_to_matches_borrowed_turns_and_clear_stops_navigation() {
    let mut resources = None;
    let mut game = separated_herds_game(&mut resources);
    let quiet = mod_api::ModEntry::new(
        "walk-to-probe",
        Box::new(TurnSubscriptions(&[Some(mod_api::HookId::ServerTick)])),
    );
    mod_platform::testing::with_mods(vec![quiet].into(), || {
        let mut walkers = Vec::new();
        for x in [2, 98, 194] {
            let start = Vec3::new(f64::from(x) + 0.5, 65.0, 16.5);
            let destination = [x + 15, 65, 16];
            assert!(game.run_command(&format!("summon cow {x}.5 65 16.5")));
            assert!(
                game.entity_ticking_area()(x, 16),
                "walker at {x} cannot tick"
            );
            let m = game.mobs.last_mut().unwrap();
            assert_eq!(m.position, start);
            m.on_ground = true;
            // Start grounded with a downward delta for the first floor collision.
            m.velocity = Vec3::new(0.0, -0.08, 0.0);
            // Recently hurt mobs run AI on every turn even when DAB is enabled.
            // Set only the animation timer, with no attacker or damage impulse.
            m.hurt_time = 32;
            m.ai.goals.clear();
            m.ai.targets.clear();
            assert!(!m.no_ai && !m.ai.ai_paused);
            let id = m.id;
            // Exercise the normal pathfinder on a clone before installing the
            // goal. The live cow must acquire its own route on a real turn.
            let mut probe = m.clone();
            let w = game.mob_world_base(&[]);
            let path = probe
                .create_path_to(&w, destination, 1)
                .unwrap_or_else(|| panic!("walker {id}: fixture has no ground path"));
            assert!(
                path.target == destination && path.reached && path.nodes.len() > 1,
                "walker {id}: fixture route is unusable: {path:?}",
            );

            let host: &dyn mod_api::Host = &game;
            let mob = host.mob(host.entity(id).unwrap()).unwrap();
            assert!(mob.add_goal(
                &mut game,
                4,
                &mod_api::GoalSpec::WalkTo {
                    speed: 1.0,
                    stop: 2.0,
                },
            ));
            assert!(mob.set_walk_destination(&mut game, Some(destination)));
            walkers.push((id, mob, start, destination));
        }
        assert_eq!(
            grouped_as_serial(&mut game, 12, "walk_to", |_| {}),
            groups_for(3),
        );
        for &(id, _, start, destination) in &walkers {
            let m = game.mobs.iter().find(|m| m.id == id).unwrap();
            assert_eq!(m.age, 12, "walker {id}: creature turns");
            assert!(
                m.ai.goals.is_running("walk_to"),
                "walker {id}: goal did not start (paused={}, target={:?})",
                m.ai.ai_paused,
                m.ai.target,
            );
            assert!(
                !m.ai.nav.is_done(),
                "walker {id}: goal has no active route: {:?}",
                m.ai.nav,
            );
            assert_eq!(m.ai.nav.target_pos, Some(destination));
            let remaining = (m.position.x - (f64::from(destination[0]) + 0.5))
                .hypot(m.position.z - (f64::from(destination[2]) + 0.5));
            assert!(
                m.position.x > start.x && remaining < 15.0,
                "walker {id}: active route did not move it toward its destination (position={:?}, control={:?}, velocity={:?})",
                m.position,
                m.ai.mov,
                m.velocity,
            );
            assert!(remaining > 2.0, "walker {id} arrived before clear");
        }
        for &(_, mob, _, _) in &walkers {
            assert!(mob.set_walk_destination(&mut game, None));
        }
        assert_eq!(
            grouped_as_serial(&mut game, 4, "walk_to clear", |_| {}),
            groups_for(3),
        );
        for (id, _, _, _) in walkers {
            let m = game.mobs.iter().find(|m| m.id == id).unwrap();
            assert_eq!(m.age, 16, "walker {id}: creature turns after clear");
            assert!(
                !m.ai.goals.is_running("walk_to"),
                "walker {id}: goal still running"
            );
            assert!(m.ai.nav.is_done(), "walker {id}: route still active");
            assert_eq!(m.ai.nav.target_pos, None, "walker {id}: route can reappear");
            assert_eq!(m.ai.zza, 0.0, "walker {id}: still driving forward");
        }
    });
}

#[test]
#[ignore = "needs the upstream-parallel-mobs feature and prepared resources"]
fn static_mannequin_turns_match_the_borrowed_loop() {
    for (x, stale) in [(15.5_f64, false), (15.5, true), (110.5, false)] {
        let mut resources = None;
        let mut game = separated_herds_game(&mut resources);
        assert!(game.run_command(&format!("summon mannequin {x} 65 15.5")));
        let revision = game.world.revision;
        let m = game.mobs.last_mut().unwrap();
        m.first_tick = false;
        m.invulnerable_flag = true;
        m.extra.immovable = true;
        m.effects_dirty = false;
        m.velocity = Vec3::ZERO;
        m.previous = m.position;
        m.on_ground = true;
        assert!(m.is_static_mannequin());
        let stamp = (
            revision,
            m.position.components().map(f64::to_bits),
            [m.width().to_bits(), m.height().to_bits()],
        );
        m.extra.static_env_stamp = Some((
            if stale {
                revision.wrapping_sub(1)
            } else {
                revision
            },
            stamp.1,
            stamp.2,
        ));
        let (id, age) = (m.id, m.age);
        let groups = grouped_as_serial(&mut game, 1, "static mannequin", |_| {});
        assert_eq!(groups, groups_for(3));
        let m = game.mobs.iter().find(|m| m.id == id).unwrap();
        assert_eq!(m.age, age + 1);
        assert_eq!(m.extra.static_env_stamp, Some(stamp));
    }
}

/// A pet teleports to its owner (`FollowOwnerGoal`) from one herd into another: the plan joins
/// it with the herd around its owner, and the herd far from both still ticks in a group of its
/// own.
#[test]
#[ignore = "needs the upstream-parallel-mobs feature and prepared resources"]
fn a_pet_teleports_to_its_owner_while_a_far_herd_ticks_apart() {
    let mut resources = None;
    let mut game = separated_herds_game(&mut resources);
    // Keep the neighbors in place while pets cross the 96-block gap.
    for m in &mut game.mobs {
        m.no_ai = true;
    }
    let herds = game.mobs.clone();
    for species in ["wolf", "cat", "parrot"] {
        game.mobs = herds.clone();
        game.spawn_mob(
            &format!("minecraft:{species}"),
            [2.5, 65.0, 2.5],
            true,
            SpawnSite::Plain,
        )
        .unwrap();
        let mut pet = game.mobs.pop().unwrap();
        horizon_client::mobs::tame::set_tame(&mut pet, true);
        pet.extra.owner = Some(game.level.player_uuid.unwrap_or_default());
        pet.random =
            horizon_core::random::EntityRandom::own(horizon_core::random::LegacyRandom::new(7));
        // Its destination neighbors come later, so they must see its moved snapshot.
        game.mobs.insert(0, pet);
        // The pet's herd and its owner's herd, and the third one.
        let groups = grouped_as_serial(&mut game, 20, species, |_| {});
        assert_eq!(groups, groups_for(2), "{species}");
        let pet = &game.mobs[0];
        assert!(
            pet.position.x > 96.0 && pet.position.x < 112.0,
            "{species} really teleported from the origin herd: {:?}",
            pet.position
        );
    }
}

/// With the villagers on their own random (`parallel::villagers_own_random`), villagers in one
/// herd tick in groups beside the other herds and leave the mobs and the level random as the
/// serial loop does, since the serial loop draws the same way while the switch is on.
#[test]
#[ignore = "needs the upstream-parallel-mobs feature and prepared resources"]
fn villagers_on_their_own_random_tick_in_groups_as_serial() {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            horizon_client::parallel::OWN_RANDOM_TEST
                .store(false, std::sync::atomic::Ordering::Relaxed);
        }
    }
    let _reset = Reset;
    horizon_client::parallel::OWN_RANDOM_TEST.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut resources = None;
    let mut game = separated_herds_game(&mut resources);
    for k in 0..12 {
        let x = 4.0 + f64::from(k % 6) * 2.0;
        let z = 14.0 + f64::from(k / 6) * 2.0;
        assert!(game.run_command(&format!("summon villager {x:.1} 66 {z:.1}")));
    }
    let groups = grouped_as_serial(&mut game, 30, "villagers", |_| {});
    assert_eq!(groups, groups_for(3));
}

/// The plan follows `reads_villages` in a ticking game: by day, zombies and husks within a
/// village reader's reach of the villagers' claims tick in a group of their own beside them; by
/// night, zombies join them; drowned and zombified piglins don't, by night either. Each way the
/// groups leave the mobs and the level random as the serial loop does. The one point of interest,
/// a composter over the void, is in the villagers' range to claim but out of their reach: they
/// hold none, so no zombie reads a village either way, and this checks the groups that ran (on
/// three lanes or more). Each species' reach by day and by night is checked in
/// `actual_reaches_cover_links_villages_and_bounded_moves`; that a zombie reads nothing by day
/// rests on the audit in `docs/mob-islands.md`.
#[test]
#[ignore = "needs the upstream-parallel-mobs feature and prepared resources"]
fn zombies_read_the_villages_by_night_only() {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            horizon_client::parallel::OWN_RANDOM_TEST
                .store(false, std::sync::atomic::Ordering::Relaxed);
        }
    }
    let _reset = Reset;
    horizon_client::parallel::OWN_RANDOM_TEST.store(true, std::sync::atomic::Ordering::Relaxed);
    let groups = |kind: &str, time: &str| {
        let mut resources = None;
        let mut game = separated_herds_game(&mut resources);
        // Peaceful refuses to summon monsters.
        assert!(game.run_command("difficulty normal"));
        for k in 0..12 {
            let x = 4.0 + f64::from(k % 6) * 2.0;
            let z = 14.0 + f64::from(k / 6) * 2.0;
            assert!(game.run_command(&format!("summon villager {x:.1} 66 {z:.1}")));
        }
        assert!(game.run_command("setblock 58 65 14 composter"));
        // In the third herd, some 190 blocks from the villagers: a village reader's reach
        // (`VILLAGE_SENSE`) meets their claims, and the player in the second herd is out of a
        // zombie's follow range.
        for k in 0..6 {
            let x = 196.0 + f64::from(k) * 2.0;
            assert!(game.run_command(&format!("summon {kind} {x:.1} 66 14.0")));
        }
        assert!(game.run_command(&format!("time set {time}")));
        grouped_as_serial(&mut game, 30, &format!("{kind} at {time}"), |_| {})
    };
    assert_eq!(groups("zombie", "noon"), groups_for(3), "zombies by day");
    assert_eq!(groups("husk", "noon"), groups_for(3), "husks by day");
    assert_eq!(
        groups("zombie", "midnight"),
        groups_for(2),
        "zombies by night"
    );
    assert_eq!(groups("drowned", "midnight"), groups_for(3), "drowned");
    assert_eq!(
        groups("zombified_piglin", "midnight"),
        groups_for(3),
        "zombified piglins"
    );
}

/// The level random after three ticks of the herds with four cod among them, each leading a
/// school of `followers` (a leader rolls one in 200 on the level's stream every tick,
/// `aquatic::school_tick`).
fn level_random_after_ticks(own: bool, followers: i32) -> String {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            super::super::mob_group::OWN_RANDOM.with(|o| o.set(false));
        }
    }
    let _reset = Reset;
    super::super::mob_group::OWN_RANDOM.with(|o| o.set(own));
    let mut resources = None;
    let mut game = separated_herds_game(&mut resources);
    for k in 0..4 {
        let x = 100.0 + f64::from(k) * 2.0;
        assert!(game.run_command(&format!("summon cod {x:.1} 66 14.0")));
        let cod = game.mobs.last_mut().unwrap();
        assert_eq!(cod.kind.id, "minecraft:cod");
        cod.extra.followers = followers;
        cod.persistent = true;
    }
    // A mob's first tick does not run its step.
    for _ in 0..3 {
        game.tick_creature_entities().unwrap();
    }
    format!("{:?}", game.world.random)
}

/// With the mobs on their own random (`parallel::mobs_own_random`), a turn takes nothing from
/// the level's stream, so no lane waits for it: the school leaders' rolls, which move the
/// level random otherwise, leave it where a tick without them does.
#[test]
#[ignore = "needs the upstream-parallel-mobs feature and prepared resources"]
fn mobs_on_their_own_random_leave_the_level_stream_alone() {
    assert_ne!(
        level_random_after_ticks(false, 3),
        level_random_after_ticks(false, 0),
        "a school leader draws from the level random"
    );
    assert_eq!(
        level_random_after_ticks(true, 3),
        level_random_after_ticks(true, 0)
    );
}

/// The raiders of one raid order their hurts across it (`raids.rs`): one in each of two herds
/// joins them, and the herd between ticks in a group of its own.
#[test]
#[ignore = "needs the upstream-parallel-mobs feature and prepared resources"]
fn a_raid_shares_one_group_beside_a_herd() {
    let mut resources = None;
    let mut game = separated_herds_game(&mut resources);
    for x in [2.5, 194.5] {
        game.spawn_mob("minecraft:pillager", [x, 66.0, 2.5], true, SpawnSite::Plain)
            .unwrap();
        let raider = game.mobs.len() - 1;
        let state = horizon_client::mobs::raider::state_mut(&mut game.mobs[raider]);
        state.raid_id = Some(42);
        state.active_raid = true;
    }
    let groups = grouped_as_serial(&mut game, 20, "raid", |_| {});
    assert_eq!(groups, groups_for(2));
}

/// A fox about to finish its meal keeps the tick serial: the meal pauses its turn for the game
/// to serve it (`TickProgress::Consumption`). Fed, the same fox ticks in the island of the
/// herd 85 blocks below, where its chorus fruit could take it.
#[test]
#[ignore = "needs the upstream-parallel-mobs feature and prepared resources"]
fn a_fox_about_to_eat_keeps_the_tick_serial() {
    let mut resources = None;
    let mut game = separated_herds_game(&mut resources);
    for m in &mut game.mobs {
        m.no_ai = true;
    }
    // The fox waits 85 blocks above the second herd, far outside every read of it, and
    // finishes its fruit this tick (`TICKS_SINCE_EATEN` is 600; the tick makes it 601).
    game.spawn_mob("minecraft:fox", [2.5, 65.0, 2.5], true, SpawnSite::Plain)
        .unwrap();
    let mut fox = game.mobs.pop().unwrap();
    // It stands on a one-block pillar, so `travel` keeps it on the ground until it eats.
    let pillar = game.pack.assets.registry.default_state("minecraft:stone");
    game.world.set(106, 149, 10, pillar.unwrap()).unwrap();
    fox.position = Vec3::new(106.5, 150.0, 10.5);
    fox.previous = fox.position;
    fox.velocity = Vec3::ZERO;
    fox.on_ground = true;
    fox.ai.goals = Default::default();
    fox.ai.targets = Default::default();
    fox.extra
        .set_main_hand(Some("minecraft:chorus_fruit".into()));
    fox.random =
        horizon_core::random::EntityRandom::own(horizon_core::random::LegacyRandom::new(7));
    // The herd's mobs come later, so the serial loop shows them the landed fox.
    game.mobs.insert(0, fox);
    // One tick settles it on the pillar (the first tick of a mob does not run its step);
    // it has just started eating, so it does not finish yet.
    game.tick_creature_entities().unwrap();
    assert_eq!(game.mobs[0].position, Vec3::new(106.5, 150.0, 10.5));
    game.mobs[0].extra.ints[1] = 600;
    // Awake, unhurried and on the ground, as a fox eats: it sleeps by day.
    game.mobs[0].extra.ints[0] &= !horizon_client::mobs::fox::SLEEPING;
    game.mobs[0].ai.target = None;
    // On its pillar: the first tick, which runs no step, left it unsettled.
    game.mobs[0].on_ground = true;
    let hungry = {
        let w = game.mob_world_base(&[]);
        horizon_client::mobs::fox::may_eat_next_tick(&game.mobs[0], &w)
    };
    assert!(
        hungry,
        "the fox holds what it eats and has not eaten for 600 ticks"
    );
    // A creative player target can drop in the fox's turn before the meal check.
    assert!(game.run_command("gamemode creative @s"));
    let hungry_fox = game.mobs[0].clone();
    game.mobs[0].ai.target = Some(Who::Player);
    assert!(!horizon_client::mobs::fox::may_eat_next_tick(
        &game.mobs[0],
        &game.mob_world_base(&[]),
    ));
    let groups = grouped_as_serial(&mut game, 1, "fox with a target", |_| {});
    assert_eq!(
        groups, 0,
        "a fox that may reach its meal keeps the tick serial"
    );

    game.mobs[0] = hungry_fox.clone();
    let groups = grouped_as_serial(&mut game, 1, "hungry fox", |_| {});
    assert_eq!(groups, 0, "a fox that may eat keeps the tick serial");

    game.mobs[0] = hungry_fox.clone();
    game.mobs[0].extra.ints[0] |= horizon_client::mobs::fox::SLEEPING;
    let groups = grouped_as_serial(&mut game, 1, "sleeping fox holding food", |_| {});
    assert_eq!(groups > 0, lanes_here(3) > 1);

    for (item, label) in [
        (None, "hungry fox with an empty mouth"),
        (
            Some("minecraft:feather".into()),
            "hungry fox holding a feather",
        ),
    ] {
        game.mobs[0] = hungry_fox.clone();
        game.mobs[0].extra.set_main_hand(item);
        let groups = grouped_as_serial(&mut game, 1, label, |_| {});
        assert_eq!(
            groups > 0,
            lanes_here(3) > 1,
            "{label}: use available helpers"
        );
    }
    game.mobs[0] = hungry_fox;
    // Fed, the same fox ticks in the island of the herd its fruit could take it to.
    game.mobs[0].extra.ints[1] = 0;
    let groups = grouped_as_serial(&mut game, 1, "fed fox", |_| {});
    assert_eq!(groups, groups_for(3));
}

/// A ravager's roar flings the mobs around it by `4 / d`, and those whose turns come after its own
/// move by it in the same tick, farther than the reach planned from their velocity: that tick runs
/// serially, and the one before it in groups.
#[test]
#[ignore = "needs the upstream-parallel-mobs feature and prepared resources"]
fn a_roaring_ravager_keeps_the_tick_serial() {
    let mut resources = None;
    let mut game = separated_herds_game(&mut resources);
    // Peaceful removes a ravager.
    assert!(game.run_command("difficulty normal"));
    game.spawn_mob(
        "minecraft:ravager",
        [4.7, 66.0, 4.7],
        true,
        SpawnSite::Plain,
    )
    .unwrap();
    let ravager = game.mobs.pop().unwrap();
    // Its herd's mobs come later, so the serial loop shows them its roar.
    game.mobs.insert(0, ravager);
    // The first tick of a mob does not run its step.
    game.tick_creature_entities().unwrap();
    assert!(game.mobs[0].entity_ticking);
    game.mobs[0].extra.anim_ticks = 12;
    let groups = grouped_as_serial(&mut game, 1, "ravager about to roar", |_| {});
    assert_eq!(groups, groups_for(3));
    assert_eq!(game.mobs[0].extra.anim_ticks, 11);
    let groups = grouped_as_serial(&mut game, 1, "roaring ravager", |_| {});
    assert_eq!(groups, 0, "a roar keeps the tick serial");
    assert_eq!(game.mobs[0].extra.anim_ticks, 10);
    assert!(
        game.mobs
            .iter()
            .any(|m| (m.position.x - m.previous.x).abs() > SLACK),
        "the roar moved a mob by more than the reach's margin in its own tick"
    );
}

/// `MoveControl` accelerates a stationary mob with a movement speed of 8 into the next herd,
/// 96 blocks on: its locomotion bound joins that herd, not the one past it, and the pushes
/// at the destination come out as serially.
#[test]
#[ignore = "needs the upstream-parallel-mobs feature and prepared resources"]
fn a_fast_mob_joins_only_the_herds_its_bound_reaches() {
    let mut resources = None;
    let mut game = separated_herds_game(&mut resources);
    for m in &mut game.mobs {
        m.no_ai = true;
        m.position.y = 65.0;
        m.on_ground = true;
        m.velocity = Vec3::ZERO;
    }
    game.spawn_mob("minecraft:cow", [2.5, 65.0, 2.5], true, SpawnSite::Plain)
        .unwrap();
    let mut fast = game.mobs.pop().unwrap();
    // A road from its herd's floor to the next herd's, so it runs rather than falls.
    let stone = game.pack.assets.registry.default_state("minecraft:stone");
    for x in 20..212 {
        for z in 0..5 {
            game.world.set(x, 64, z, stone.unwrap()).unwrap();
        }
    }
    fast.on_ground = true;
    fast.velocity = Vec3::ZERO;
    fast.yaw = -90.0;
    fast.ai.goals = Default::default();
    fast.ai.targets = Default::default();
    horizon_client::mobs::finalize::set_base(
        &mut fast,
        horizon_client::mobs::finalize::Attr::MovementSpeed,
        8.0,
    );
    // Destination mobs come later, so the serial loop applies these pushes at their turn.
    game.mobs.insert(0, fast);
    // A goal sets the move control again every tick; `MoveControl.tick` lets it go after one.
    let groups = grouped_as_serial(&mut game, 20, "fast cow", |game| {
        game.mobs[0].ai.mov.set_wanted(110.0, 65.0, 2.5, 1.0);
    });
    assert_eq!(groups, groups_for(2));
    let fast = &game.mobs[0];
    assert!(
        fast.position.x > 96.0,
        "it really ran into the destination herd: {:?}",
        fast.position
    );
}

/// Islands are packed heaviest first, each into the lightest group.
#[test]
fn islands_are_packed_into_the_lightest_group() {
    let mut list = herd(0, 200, 0.0, 0.0);
    list.extend(herd(1000, 100, 1000.0, 0.0));
    list.extend(herd(2000, 100, 2000.0, 0.0));
    let plan = islands(&list, 2).expect("two groups");
    let of = group_of(&plan, list.len());
    assert_ne!(of[0], of[200]);
    assert_eq!(of[200], of[300], "both small herds fill the lighter group");
}

/// A village read meets the same claims whether it tests each claiming column (a wide read
/// beside few villagers) or looks them up cell by cell (a narrow one).
#[test]
fn village_reads_meet_the_same_claims_however_found() {
    let mut list = herd(0, 150, 0.0, 0.0);
    list.extend(herd(1000, 150, 1000.0, 0.0));
    list.extend(herd(2000, 150, 2000.0, 0.0));
    // A villager of the first herd claims a bed at x 600; one of the second herd a bed at
    // x 900, which neither read below meets.
    let bed = |x| point_box([x, 64, 0]);
    list[3].claims = Some(union_box(grow(list[3].body, POI_CLAIM), bed(600)));
    list[153].claims = Some(union_box(grow(list[153].body, POI_CLAIM), bed(900)));
    // One cell, fewer than the two claiming columns; then the hundreds a village read covers.
    for reads in [bed(600), grow(bed(600), VILLAGE_SENSE)] {
        let mut list = list.clone();
        list[300].village_reads = Some(reads);
        let plan = islands(&list, 3).expect("two islands");
        let of = group_of(&plan, list.len());
        assert_eq!(of[0], of[300], "{reads:?}");
        assert_ne!(of[150], of[300], "{reads:?}");
        assert_ne!(of[0], of[150], "{reads:?}");
    }
}

/// A plan of more groups than threads runs in fewer, every mob in one group and each group in
/// list order; a plan that fits stays as it is.
#[test]
fn a_plan_fits_the_threads_it_has() {
    let groups = vec![vec![0, 5], vec![1, 6], vec![2], vec![3, 4]];
    let fitted = Plan { groups }.fit(2);
    assert_eq!(fitted.groups.len(), 2);
    group_of(&fitted, 7);
    assert!(fitted.groups.iter().all(|g| g.is_sorted()));
    let fits = Plan {
        groups: vec![vec![0, 2], vec![1]],
    }
    .fit(3);
    assert_eq!(fits.groups, vec![vec![0, 2], vec![1]]);
}
