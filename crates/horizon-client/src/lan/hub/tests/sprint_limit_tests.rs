//! `PlayerRef::set_sprint_forbidden`, the hub's half: the limit against honest and running clients
//! (on the ground, in the air, in water, slowed, crouching), its clock and its backlog, a glide's
//! start; a forbidden guest's start refused without the mods, its run and its crossing sent back,
//! the limit's ruling kept only with its move; a guest who is not forbidden untouched.
use super::pending_move_tests::{drain, standing, tick_end, walking};
use super::sprint_start_tests::{command, held_starts};
use super::*;
use crate::lan::guest::InboxItem;
use crate::lan::hub::sprint_limit::{
    Fluid, GRACE_TICKS, LimitState, SprintLimit, Step, walk_bound,
};
use horizon_core::geometry::Vec3;
use std::f64::consts::SQRT_2;
use std::time::{Duration, Instant};

/// A client's moves (horizontal, vertical; blocks a tick) by vanilla's travel without sprinting:
/// pushed by `speed` on ground of friction `friction` (by `speed * 0.216 / f³` above 0.6) and by
/// `air` off it, the input at `input`, jumping as soon as it lands when `jump` is set (0.42 up,
/// that much ahead: a sprint's 0.2), with the air drag 0.91 and the gravity 0.08.
#[derive(Clone, Copy)]
struct Client {
    speed: f64,
    air: f64,
    friction: f64,
    input: f64,
    jump: Option<f64>,
}

impl Client {
    fn walking(speed: f64, friction: f64, input: f64) -> Self {
        Self {
            speed,
            air: 0.02,
            friction,
            input,
            jump: None,
        }
    }

    fn jumping(self) -> Self {
        Self {
            jump: Some(0.0),
            ..self
        }
    }

    fn moves(self, ticks: usize) -> Vec<[f64; 2]> {
        let slip = if self.friction > 0.6 {
            0.216 / self.friction.powi(3)
        } else {
            1.0
        };
        let (mut velocity, mut vy, mut height, mut grounded) = (0.0, 0.0, 0.0, true);
        (0..ticks)
            .map(|_| {
                let (mut push, keep) = if grounded {
                    (self.speed * self.input * slip, self.friction * 0.91)
                } else {
                    (self.air * self.input, 0.91)
                };
                if let Some(ahead) = self.jump.filter(|_| grounded) {
                    (vy, push) = (0.42, push + ahead);
                }
                let step = velocity + push;
                velocity = step * keep;
                // Entity.move stops a fall on the floor (height 0), and the vertical motion with
                // it; then the gravity and the vertical drag.
                let mut dy = vy;
                grounded = height + dy <= 0.0;
                if grounded {
                    (dy, vy) = (-height, 0.0);
                }
                height += dy;
                vy = (vy - 0.08) * 0.98;
                [step, dy]
            })
            .collect()
    }
}

/// A limit set at tick 0, and the move the tests vary.
struct Judge {
    limit: SprintLimit,
    step: Step,
}

impl Judge {
    /// Past the grace, at movement speed `speed`, on the ground's air, with a full input.
    fn new(speed: f64) -> Self {
        let step = Step {
            tick: GRACE_TICKS,
            clock_ms: 0.0,
            tick_ms: 50.0,
            moved: 0.0,
            dy: 0.0,
            speed,
            drag: 0.91,
            gravity: 0.08,
            input: 1.0,
            fluid: Fluid::None,
            levitating: false,
            slow_falling: false,
        };
        let limit = SprintLimit::new(0, Instant::now());
        Self { limit, step }
    }

    /// The ruling on the next move, a server tick and `ms` on, committed when accepted.
    fn rule(&mut self, [moved, dy]: [f64; 2], ms: f64) -> bool {
        self.step.tick += 1;
        self.step.clock_ms += ms;
        (self.step.moved, self.step.dy) = (moved, dy);
        let ruling = self.limit.preview(&self.step);
        if let Some(next) = ruling {
            self.limit.commit(next);
        }
        ruling.is_some()
    }

    /// The rulings on `moves`, 50 ms apart.
    fn rulings(&mut self, moves: &[[f64; 2]]) -> Vec<bool> {
        moves.iter().map(|&m| self.rule(m, 50.0)).collect()
    }
}

/// The longest input while crouching and while using an item: the diagonal's.
const CROUCHING: f64 = 0.98 * SQRT_2 * 0.3;
const USING: f64 = 0.98 * SQRT_2 * 0.2;

#[test]
fn the_ground_bound_is_the_steadiest_step_on_any_friction() {
    assert!((walk_bound(0.1, 0.91) - 0.24).abs() < 1e-9);
    for friction in [0.6, 0.8, 0.98, 0.989] {
        let steady = Client::walking(0.1, friction, 1.0).moves(400)[399][0];
        assert!(steady <= walk_bound(0.1, 0.91), "{friction}: {steady}");
    }
}

/// Walking, diagonally too, walk-jumping, on ice and blue ice, on slime, with speed II, crouching,
/// using an item, and slowed by 40 %, bunny-hopping too: twenty seconds, no refusal.
#[test]
fn honest_moves_are_accepted() {
    let walker = Client::walking;
    let cases = [
        ("walking", walker(0.1, 0.6, 0.98)),
        ("walking diagonally", walker(0.1, 0.6, 1.0)),
        ("walk-jumping", walker(0.1, 0.6, 1.0).jumping()),
        ("on ice", walker(0.1, 0.98, 1.0)),
        ("on blue ice", walker(0.1, 0.989, 1.0)),
        ("jumping on blue ice", walker(0.1, 0.989, 1.0).jumping()),
        ("on slime", walker(0.1, 0.8, 1.0)),
        ("with speed II", walker(0.14, 0.6, 1.0)),
        ("jumping with speed II", walker(0.14, 0.6, 1.0).jumping()),
        ("crouching", walker(0.1, 0.6, CROUCHING)),
        ("using an item", walker(0.1, 0.6, USING)),
        ("slowed", walker(0.06, 0.6, 1.0)),
        ("bunny-hopping slowed", walker(0.06, 0.6, 1.0).jumping()),
    ];
    for (name, client) in cases {
        let mut judge = Judge::new(client.speed);
        // The longest input the server allows: a full key's, or the crouch's, the item's.
        judge.step.input = if client.input < 0.98 {
            client.input
        } else {
            1.0
        };
        let moves = client.moves(400);
        let refused = judge.rulings(&moves).iter().position(|&ok| !ok);
        assert_eq!(refused, None, "{name}: {moves:?}");
    }
}

#[test]
fn running_for_a_second_is_refused() {
    let sprinting = Client {
        air: 0.026,
        ..Client::walking(0.13, 0.6, 0.98)
    };
    let sprint_jumping = Client {
        jump: Some(0.2),
        ..sprinting
    };
    let sprint = sprinting.moves(400)[399];
    assert!((sprint[0] - 0.2806).abs() < 1e-3, "{sprint:?}");
    let runs = [
        ("sprinting", vec![sprint; 20]),
        ("sprint-jumping", sprint_jumping.moves(20)),
    ];
    for (name, moves) in runs {
        let refused = Judge::new(0.1).rulings(&moves).iter().position(|&ok| !ok);
        assert!(refused.is_some(), "{name}: {moves:?}");
    }
}

/// Slowed by 40 % (bodyhealth's lost leg), the walk it had is sent back: on the ground, hovering
/// above it, in hops that do not fall as a body does, and in real jumps.
#[test]
fn a_slowed_player_cannot_keep_the_walk_it_had() {
    let walk = Client::walking(0.1, 0.6, 1.0).moves(400)[399][0];
    let hops = [0.5, 0.0, -0.5, 0.0].map(|dy| [walk, dy]);
    let jumps = Client::walking(0.06, 0.6, 1.0).jumping().moves(30);
    let runs = [
        ("walking", vec![[walk, 0.0]; 30]),
        ("hopping", hops.iter().cycle().take(30).copied().collect()),
        ("jumping", jumps.iter().map(|&[_, dy]| [walk, dy]).collect()),
    ];
    for (name, moves) in runs {
        let refused = Judge::new(0.06).rulings(&moves).iter().position(|&ok| !ok);
        assert!(refused.is_some(), "{name}");
    }
}

/// Crouching and using an item shorten the client's input, and the bound with them.
#[test]
fn crouching_or_using_an_item_at_a_walk_is_sent_back() {
    let walk = [Client::walking(0.1, 0.6, 1.0).moves(400)[399][0], 0.0];
    for input in [CROUCHING, USING] {
        let mut judge = Judge::new(0.1);
        judge.step.input = input;
        assert!(judge.rulings(&[walk; 20]).contains(&false), "{input}");
    }
}

/// In water a move is held to the water's travel, never excused: a swim passes, a walk's pace is
/// sent back. Out of it, what the water allowed decays, and a dip every two seconds does not let
/// a run along the bank through.
#[test]
fn water_bounds_a_swim_and_its_allowance_decays_out_of_it() {
    let water = Fluid::Water {
        efficiency: 0.0,
        dolphin: false,
    };
    let mut judge = Judge::new(0.1);
    judge.step.fluid = water;
    let swim = [0.02 / (1.0 - 0.8), 0.0];
    assert!(judge.rulings(&[swim; 200]).iter().all(|&ok| ok));
    let walk = [Client::walking(0.1, 0.6, 1.0).moves(400)[399][0], 0.0];
    assert!(judge.rulings(&[walk; 40]).contains(&false), "a walk's pace");

    // Dolphin's grace: fast in the water, and for a while out of it, then not.
    let mut judge = Judge::new(0.1);
    judge.step.fluid = Fluid::Water {
        efficiency: 0.0,
        dolphin: true,
    };
    assert!(judge.rulings(&[[0.5, 0.0]; 40]).iter().all(|&ok| ok));
    judge.step.fluid = Fluid::None;
    let out = judge.rulings(&[[0.5, 0.0]; 60]);
    assert!(out[0] && out.contains(&false), "{out:?}");

    let mut judge = Judge::new(0.1);
    let mut refused = false;
    for _ in 0..5 {
        judge.step.fluid = water;
        refused |= !judge.rule(swim, 50.0);
        judge.step.fluid = Fluid::None;
        refused |= judge.rulings(&[[0.2806, 0.0]; 39]).contains(&false);
    }
    assert!(refused, "a run along the bank, a dip every two seconds");
}

/// Reports are reconciled with the time they took: three in one tick then none for two, or a
/// stall of over two seconds caught up at once, pass; a clock twice as fast is caught.
#[test]
fn a_backlog_is_reconciled_with_the_time_and_a_fast_clock_is_not() {
    let walk = Client::walking(0.1, 0.6, 1.0).moves(400)[399];
    let mut judge = Judge::new(0.1);
    let bursts: Vec<bool> = (0..300)
        .map(|k| judge.rule(walk, [150.0, 0.0, 0.0][k % 3]))
        .collect();
    assert!(bursts.iter().all(|&ok| ok));

    let mut judge = Judge::new(0.1);
    assert!((0..40).all(|_| judge.rule(walk, 50.0)));
    assert!(judge.rule(walk, 2550.0), "two and a half seconds of stall");
    assert!(
        (0..49).all(|_| judge.rule(walk, 0.0)),
        "and its reports at once"
    );

    let mut judge = Judge::new(0.1);
    let timer: Vec<bool> = (0..400).map(|_| judge.rule(walk, 25.0)).collect();
    assert!(timer[..40].iter().all(|&ok| ok));
    assert!(timer.contains(&false));
}

/// The clock is the wall clock's or the ticks' time since one anchor, whichever is ahead: a
/// stretch where the ticks lead and one where the wall clock does are not both counted.
#[test]
fn the_clock_reads_one_timebase_from_its_anchor() {
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let near = |read: f64, ms: f64| (read - ms).abs() < 1e-6;
    let mut limit = SprintLimit::new(0, start);
    assert!(near(limit.clock_ms(0, start, 50.0), 0.0));
    // Ten ticks in 100 ms (the ticks lead), then 900 ms in the same tick (the wall clock does).
    assert!(near(limit.clock_ms(10, at(100), 50.0), 500.0));
    assert!(near(limit.clock_ms(10, at(1000), 50.0), 1000.0));
    assert!(near(limit.clock_ms(20, at(1100), 50.0), 1100.0));
    // A new tick length: its ticks count from there.
    assert!(near(limit.clock_ms(20, at(1100), 25.0), 1100.0));
    assert!(near(limit.clock_ms(60, at(1200), 25.0), 2100.0));
}

#[test]
fn a_push_the_server_gave_is_not_checked_for_the_grace() {
    let mut judge = Judge::new(0.1);
    assert!(judge.rule([0.2, 0.0], 50.0));
    let pushed = judge.limit.pushed(&judge.step);
    judge.limit.commit(pushed);
    assert!((0..39).all(|_| judge.rule([0.8, 0.0], 50.0)));
    assert!(
        (0..3).any(|_| !judge.rule([0.8, 0.0], 50.0)),
        "the grace is over"
    );
}

#[test]
fn a_speed_that_drops_is_remembered_while_the_client_slows_down() {
    let fast = Client::walking(0.14, 0.6, 1.0).moves(400)[399];
    let mut judge = Judge::new(0.14);
    assert!(judge.rulings(&[fast; 40]).iter().all(|&ok| ok));
    // Speed II ends; the client hears of it ten ticks later, then slows down.
    judge.step.speed = 0.1;
    assert!(judge.rulings(&[fast; 10]).iter().all(|&ok| ok));
    let mut pace = fast[0];
    let slowing: Vec<[f64; 2]> = (0..20)
        .map(|_| {
            pace = pace * 0.546 + 0.1;
            [pace, 0.0]
        })
        .collect();
    assert!(judge.rulings(&slowing).iter().all(|&ok| ok));
    // Two seconds on, speed II's walk is a run.
    assert!(judge.rulings(&[fast; 40]).contains(&false));
}

/// A glide asked for may turn a fall into the horizontal as a glide's start does until the game
/// rules; refused, it may not, nor may another glide asked for until the player stands again.
#[test]
fn a_glide_asked_for_turns_a_fall_until_the_game_refuses_it() {
    let mut judge = Judge::new(0.1);
    let mut dy = 0.0;
    let mut fall = |judge: &mut Judge, moved: f64| {
        dy = (dy - 0.08) * 0.98;
        judge.rule([moved, dy], 50.0)
    };
    assert!(
        (0..20).all(|_| fall(&mut judge, 0.0)),
        "a fall of 1.3 blocks a tick"
    );
    judge.limit.glide_asked(judge.step.tick);
    assert!(judge.limit.glide_open(judge.step.tick + 1));
    assert!(fall(&mut judge, 0.1), "a tenth of it turned");
    judge.limit.glide_ruled(false);
    assert!(judge.limit.glide_locked());
    assert!(!fall(&mut judge, 0.2), "refused, the fall is a fall");
    judge.limit.glide_asked(judge.step.tick);
    assert!(!judge.limit.glide_open(judge.step.tick + 1));
    // On the ground again, a glide may be asked for.
    assert!(judge.rule([0.0, 0.0], 50.0));
    assert!(!judge.limit.glide_locked());
    judge.limit.glide_asked(judge.step.tick);
    assert!(judge.limit.glide_open(judge.step.tick + 1));
}

/// One client tick of guest 0 at server tick `tick`: a move `by` blocks east of where the hub has
/// it, and the tick's end. The tick's begin is the poll's (vanilla's own speed check's origin).
fn step(hub: &mut Hub, tick: u64, by: f64) -> Vec<HostEvent> {
    hub.ticks = tick;
    hub.guests.update(0, |g| {
        g.first_good = g.position;
        g.known_moves = g.received_moves;
        let packets = [walking(g.position[0] + by), tick_end()];
        g.inbox.extend(packets.map(InboxItem::uncredited));
    });
    drain(hub)
}

fn limit_state(hub: &Hub) -> LimitState {
    hub.guests[0].sprint_limit.as_deref().unwrap().state()
}

/// Zero cost: a guest who is not forbidden moves at twice a sprint's speed, untouched.
#[test]
fn a_guest_not_forbidden_is_untouched_at_any_speed() {
    let mut hub = standing(false, Vec::new());
    let conn = hub.guests[0].conn;
    for tick in 11..51 {
        step(&mut hub, tick, 0.5);
    }
    assert_eq!(hub.guests[0].position[0], 20.0);
    assert!(hub.guests[0].awaiting_teleport.is_none());
    assert_eq!(hub.sprint_forbidden(conn), Some(false));
}

#[test]
fn a_forbidden_start_is_refused_without_asking_the_mods() {
    let mut hub = standing(false, Vec::new());
    hub.sprint_starts_listened = true;
    let conn = hub.guests[0].conn;
    assert!(hub.set_sprint_forbidden(conn, true));
    assert!(!hub.set_sprint_forbidden(conn, true), "already forbidden");
    assert_eq!(hub.sprint_forbidden(conn), Some(true));
    hub.guests.update(0, |g| {
        g.sent_shared = 0;
        g.inbox.push_back(InboxItem::uncredited(command(1)));
    });
    assert!(held_starts(&drain(&mut hub)).is_empty());
    assert!(!hub.packets_paused());
    let g = &hub.guests[0];
    assert!(!g.sprinting && g.client_sprinting);
    assert_eq!(g.sent_shared & 0x08, 0x08, "flags sent again");

    // Lifted: the start waits for the mods again; forbidden from the hook, it is refused.
    assert!(hub.set_sprint_forbidden(conn, false));
    hub.guests
        .update(0, |g| g.inbox.push_back(InboxItem::uncredited(command(1))));
    assert_eq!(held_starts(&drain(&mut hub)), [conn]);
    assert!(hub.set_sprint_forbidden(conn, true));
    assert!(!hub.resolve_sprint_start(conn, true));
    assert!(!hub.guests[0].sprinting);
    let stranger = conn.wrapping_add(1);
    assert!(!hub.set_sprint_forbidden(stranger, true));
    assert_eq!(hub.sprint_forbidden(stranger), None);
}

#[test]
fn a_forbidden_guest_walks_but_is_sent_back_when_it_runs() {
    let mut hub = standing(false, Vec::new());
    let conn = hub.guests[0].conn;
    assert!(hub.set_sprint_forbidden(conn, true));
    // The sprint's momentum in the grace: not checked.
    for tick in 11..31 {
        step(&mut hub, tick, 0.2806);
    }
    let mut tick = 10 + GRACE_TICKS;
    for _ in 0..60 {
        tick += 1;
        step(&mut hub, tick, 0.2159);
    }
    assert!(hub.guests[0].awaiting_teleport.is_none(), "a walk");
    let mut sent_back = false;
    for _ in 0..20 {
        tick += 1;
        let before = hub.guests[0].position;
        let events = step(&mut hub, tick, 0.2806);
        if let Some((_, to)) = hub.guests[0].awaiting_teleport {
            assert_eq!(hub.guests[0].position, before, "the step was not taken");
            assert_eq!(to, before, "sent back to the last accepted position");
            assert!(events.iter().any(|e| matches!(e, HostEvent::Warn(_))));
            sent_back = true;
            break;
        }
    }
    assert!(sent_back, "a second at sprint speed is sent back");
}

/// The limit keeps a ruling only with its move: a move the mods veto leaves it as it was, one
/// they pass is committed with it.
#[test]
fn the_limit_keeps_a_ruling_only_with_its_move() {
    let mut hub = standing(true, Vec::new());
    let conn = hub.guests[0].conn;
    assert!(hub.set_sprint_forbidden(conn, true));
    let before = limit_state(&hub);
    step(&mut hub, 11, 0.2);
    assert!(hub.guests[0].pending_move.is_some());
    hub.resolve_move(conn, false);
    assert_eq!(
        limit_state(&hub),
        before,
        "a vetoed move leaves the limit as it was"
    );
    // The correction confirmed, the next move is passed: its ruling is the limit's.
    hub.guests.update(0, |g| g.awaiting_teleport = None);
    step(&mut hub, 12, 0.3);
    assert!(hub.guests[0].pending_move.is_some());
    hub.resolve_move(conn, true);
    assert_ne!(limit_state(&hub), before);
}

/// The start of a crossing is the client's own report: a forbidden guest's is held to the limit
/// as a move is, and refused, the game never hears of the crossing.
#[test]
fn a_forbidden_guests_crossing_starts_only_where_it_can_walk_to() {
    use horizon_protocol::packets::configuration::CustomPayload;
    use horizon_protocol::passage_sync::{CROSS_CHANNEL, Cross, encode_cross};
    for forbidden in [false, true] {
        let mut hub = standing(false, Vec::new());
        let conn = hub.guests[0].conn;
        if forbidden {
            assert!(hub.set_sprint_forbidden(conn, true));
        }
        hub.ticks = 11 + GRACE_TICKS;
        hub.guests.update(0, |g| {
            let data = encode_cross(&Cross {
                id: 1,
                from: [3.0, 64.0, 0.0],
            });
            let payload = CustomPayload {
                channel: CROSS_CHANNEL.into(),
                data,
            };
            g.inbox
                .push_back(InboxItem::uncredited(S::CustomPayload(payload)));
        });
        let events = drain(&mut hub);
        let told = events.iter().any(|e| matches!(e, HostEvent::Packet(..)));
        assert_eq!(told, !forbidden, "the game hears of the crossing");
        let x = if forbidden { 0.0 } else { 3.0 };
        assert_eq!(hub.guests[0].position[0], x);
    }
}

/// A forbidden guest's START_FALL_FLYING opens the glide's window until the game rules on it.
#[test]
fn a_glide_asked_for_opens_the_window_of_a_forbidden_guest() {
    let mut hub = standing(false, Vec::new());
    let conn = hub.guests[0].conn;
    assert!(hub.set_sprint_forbidden(conn, true));
    hub.guests
        .update(0, |g| g.inbox.push_back(InboxItem::uncredited(command(6))));
    drain(&mut hub);
    let limit = hub.guests[0].sprint_limit.as_deref().unwrap();
    assert!(limit.glide_open(hub.ticks));
}

/// A body from the vanilla resources, or None where they are missing (CI without vanilla data).
fn body() -> Option<Box<crate::motion::PlayerMotion>> {
    let root = std::env::var_os("HORIZON_TEST_RESOURCES").map_or_else(
        || {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../.local/horizon-client")
                .join(horizon_core::VANILLA_VERSION)
        },
        std::path::PathBuf::from,
    );
    if !root.join("movement-properties.nbt").exists() {
        return None;
    }
    let assets = crate::assets::Assets::load(&root).unwrap();
    let resources = crate::motion::MotionResources::load(&root, &assets).unwrap();
    let body = crate::motion::PlayerMotion::new(&resources, Vec3::ZERO).unwrap();
    Some(Box::new(body))
}

/// Gives guest 0's body the server's own `velocity`, as a hit's knockback does.
fn push(hub: &mut Hub, velocity: Vec3) {
    hub.guests.update(0, |g| {
        let body = g.motion.as_mut().unwrap();
        body.velocity = velocity;
    });
}

#[test]
fn the_bound_reads_the_body_and_a_knockback_just_given_is_accepted() {
    let Some(body) = body() else {
        return;
    };
    let mut hub = standing(false, Vec::new());
    let conn = hub.guests[0].conn;
    hub.guests.update(0, |g| g.motion = Some(body));
    assert!(hub.set_sprint_forbidden(conn, true));
    // Speed II on the body's movement speed: its walk, faster than a plain sprint, is a walk.
    hub.guests.update(0, |g| {
        let m = g.motion.as_mut().unwrap();
        let speed = "minecraft:movement_speed";
        m.set_modifier(speed, "test:speed", 0.4, "add_multiplied_total", true)
            .unwrap();
    });
    let mut tick = 10 + GRACE_TICKS;
    for _ in 0..40 {
        tick += 1;
        step(&mut hub, tick, 0.3084);
    }
    assert!(hub.guests[0].awaiting_teleport.is_none());
    // A hit's knockback, the server's own velocity: the move it throws is not checked.
    push(&mut hub, Vec3::new(0.4, 0.36, 0.0));
    tick += 1;
    step(&mut hub, tick, 0.9);
    assert!(hub.guests[0].awaiting_teleport.is_none());
    // The push spent and its grace over, the same move is sent back.
    push(&mut hub, Vec3::ZERO);
    tick += GRACE_TICKS;
    step(&mut hub, tick, 0.9);
    assert!(hub.guests[0].awaiting_teleport.is_some());
}

/// Water bounds a forbidden guest's move instead of excusing it.
#[test]
fn in_water_a_forbidden_guest_is_held_to_a_swim() {
    let Some(body) = body() else {
        return;
    };
    let mut hub = standing(false, Vec::new());
    let conn = hub.guests[0].conn;
    hub.guests.update(0, |g| g.motion = Some(body));
    assert!(hub.set_sprint_forbidden(conn, true));
    hub.guests.update(0, |g| {
        g.motion.as_mut().unwrap().fluids.was_touching_water = true;
    });
    let mut tick = 10 + GRACE_TICKS;
    for _ in 0..40 {
        tick += 1;
        step(&mut hub, tick, 0.2159);
        if hub.guests[0].awaiting_teleport.is_some() {
            return;
        }
    }
    panic!("a walk's pace in water is sent back");
}
