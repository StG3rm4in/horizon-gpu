//! `PlayerRef::set_sprint_forbidden`: a player a mod forbids to sprint. The hub refuses every
//! START_SPRINTING itself, without asking the mods, and holds each move to what a player who does
//! not sprint can travel in that tick; a move beyond it is sent back to the last accepted
//! position, as vanilla's corrections are, so a modified client cannot run either. A player who
//! is not forbidden pays one `Option` check per move and per start, and nothing else changes.
//!
//! A tick's step is at most the velocity the last accepted step left (that step times what its
//! medium keeps of it) plus what the tick's medium pushes: the movement speed on the ground, 0.02
//! in the air, the water's or the lava's push in a liquid, each shortened by crouching and item
//! use as the client's input is. The ground and the liquids also allow their steady step over any
//! friction, and a steady step once allowed decays by the air drag a tick (a slowdown, a crouch,
//! leaving a liquid). A move is airborne only when its height follows the last one's under
//! gravity (a jump, a fall, their landing): a client that claims the air without falling is held
//! to the ground's bound, and a jump's air lasts as long as its fall.
use super::*;
use crate::motion::PlayerMotion;
use crate::pose::Pose;
use std::time::Instant;

/// Server ticks in which nothing is checked after the state is set, and after the server itself
/// pushed the player (knockback, an explosion, a wind charge, riptide): the sprint's or the
/// push's momentum decays, and the client hears of the push a ping late.
pub const GRACE_TICKS: u64 = 40;
/// Server ticks a movement speed is remembered after it drops (an effect ending, a mod's
/// slowness): the client hears of it a ping late.
const SPEED_MEMORY: u64 = 40;
/// How far (blocks) the moves may run past their bounds in all before one is sent back.
const MARGIN: f64 = 0.5;
/// What each move pays back of that excess (blocks). A move under its bound pays no more: a run
/// in some ticks is not paid for by a slower walk in others.
const LEAK: f64 = 0.003;
/// The pushes' margin over vanilla's, and a millimetre a move for the rounding.
const PUSH_MARGIN: f64 = 1.03;
const EPSILON: f64 = 0.001;
/// The longest single move, in bounds.
const PEAK: f64 = 1.5;
/// The travel the moves may catch up at once after a stall, in ticks of their bound: a backlog of
/// reports is reconciled with the time it took, not counted.
const BACKLOG_TICKS: f64 = 60.0;
/// A horizontal velocity the server gave (blocks per tick) above which nothing is checked
/// (`Entity.setDeltaMovement`'s own tiny-motion threshold).
const VELOCITY_EPSILON: f64 = 0.003;
/// `travelInAir`'s push off the ground (`Player.getFlyingSpeed`, not sprinting), plain ground's
/// friction, and the vertical drag.
const AIR_PUSH: f64 = 0.02;
const GROUND_FRICTION: f64 = 0.6;
const VERTICAL_DRAG: f64 = 0.98;
/// How far a height step may be from a free flight's and still be one (blocks).
const FLIGHT_TOLERANCE: f64 = 0.02;
/// `travelInWater` (`getWaterSlowDown`, depth strider's limit, dolphin's grace) and
/// `travelInLava`: what they keep of the velocity, and the most a current pushes a tick.
const WATER_KEEP: f64 = 0.8;
const STRIDER_KEEP: f64 = 0.546;
const DOLPHIN_KEEP: f64 = 0.96;
const LAVA_KEEP: f64 = 0.5;
const WATER_FLOW: f64 = 0.014;
const LAVA_FLOW: f64 = 0.007;
/// A glide's start (`updateFallFlyingMovement`): a tenth of the fall turns horizontal, and 0.99
/// of the velocity is kept. Server ticks a glide asked for may do that before the game rules.
const GLIDE_TURN: f64 = 0.1;
const GLIDE_KEEP: f64 = 0.99;
const GLIDE_WINDOW_TICKS: u64 = 2;
/// The player's values when it has no body: vanilla's.
const DEFAULT_SPEED: f64 = 0.1;
const DEFAULT_DRAG: f64 = 0.91;
const DEFAULT_GRAVITY: f64 = 0.08;
const DEFAULT_SNEAKING: f64 = 0.3;

/// A liquid around the player, from the server's own body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fluid {
    None,
    /// Water: the water movement efficiency (depth strider) and dolphin's grace.
    Water {
        efficiency: f64,
        dolphin: bool,
    },
    Lava,
}

/// One position move, as [`SprintLimit::preview`] weighs it.
#[derive(Clone, Copy, Debug)]
pub struct Step {
    /// The server tick it arrived in, and the limit's clock then ([`SprintLimit::clock_ms`]).
    pub tick: u64,
    pub clock_ms: f64,
    /// One server tick (ms).
    pub tick_ms: f64,
    /// Its horizontal and vertical distances from the last accepted position (blocks).
    pub moved: f64,
    pub dy: f64,
    /// The movement speed attribute, with its modifiers (effects, a mod's slowness, soul speed).
    pub speed: f64,
    /// The air drag (0.91, unless the `air_drag_modifier` attribute changes it) and the gravity.
    pub drag: f64,
    pub gravity: f64,
    /// The longest input the client moves with: 1, or less while crouching, crawling or using
    /// an item.
    pub input: f64,
    pub fluid: Fluid,
    pub levitating: bool,
    pub slow_falling: bool,
}

/// What the limit keeps between moves, taken from a move only when the move is accepted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LimitState {
    /// When the limit was set: a ruling made under another limit is not taken.
    born: Instant,
    /// The server tick the grace lasts until (not included).
    grace_until: u64,
    /// The highest movement speed read lately, and the last tick it was read.
    speed: (f64, u64),
    /// The steady step allowed lately, decaying by the air drag a tick.
    steady: f64,
    last: Last,
    /// How far (blocks) the moves ran past their bounds, less what they paid back.
    ahead: f64,
    /// The travel (blocks) the elapsed time allows and the moves have not used.
    credit: f64,
    /// The limit's clock at the last accepted move.
    clock_ms: f64,
}

/// The last accepted step: its horizontal length (at most its bound), the share of it its medium
/// keeps as the next tick's velocity, its height, and whether it was a free flight.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Last {
    moved: f64,
    keep: f64,
    dy: f64,
    airborne: bool,
}

/// A forbidden player's sprint limit, as the hub judges its moves. Lives on the guest's record:
/// through deaths, respawns and dimension changes, never saved, gone with the connection.
pub struct SprintLimit {
    state: LimitState,
    /// The clock's anchor: the tick, the instant and the tick length it was taken at, and the
    /// clock then.
    anchor: (u64, Instant, f64, f64),
    /// A glide asked for (START_FALL_FLYING) that the game has not ruled on: its window's last
    /// tick.
    glide: Option<u64>,
    /// The game refused a glide: no window again until the player is on the ground.
    glide_refused: bool,
}

impl SprintLimit {
    /// A limit set at server tick `tick`, in its grace.
    pub fn new(tick: u64, now: Instant) -> Self {
        let last = Last {
            moved: 0.0,
            keep: 0.0,
            dy: 0.0,
            airborne: false,
        };
        Self {
            state: LimitState {
                born: now,
                grace_until: tick.saturating_add(GRACE_TICKS),
                speed: (0.0, tick),
                steady: 0.0,
                last,
                ahead: 0.0,
                credit: f64::INFINITY,
                clock_ms: 0.0,
            },
            anchor: (tick, now, 0.0, 0.0),
            glide: None,
            glide_refused: false,
        }
    }

    /// The limit's clock (ms): the wall clock's time and the server ticks' since one anchor,
    /// whichever is ahead, never going back. A new tick length starts a new anchor from there.
    pub fn clock_ms(&mut self, tick: u64, now: Instant, tick_ms: f64) -> f64 {
        let read = |(at_tick, at, length, base): (u64, Instant, f64, f64)| {
            let wall = now.saturating_duration_since(at).as_secs_f64() * 1000.0;
            base + wall.max(tick.saturating_sub(at_tick) as f64 * length)
        };
        if self.anchor.2 != tick_ms {
            self.anchor = (tick, now, tick_ms, read(self.anchor));
        }
        read(self.anchor).max(self.state.clock_ms)
    }

    /// The state the limit keeps.
    pub fn state(&self) -> LimitState {
        self.state
    }

    /// The player asked to glide (START_FALL_FLYING) at tick `tick`: until the game rules, a
    /// move may turn its fall into the horizontal as a glide's start does.
    pub fn glide_asked(&mut self, tick: u64) {
        if !self.glide_refused {
            self.glide = Some(tick.saturating_add(GLIDE_WINDOW_TICKS));
        }
    }

    /// The game ruled on the glide asked for: its window ends; refused, no other opens until the
    /// player is on the ground again.
    pub fn glide_ruled(&mut self, gliding: bool) {
        if self.glide.take().is_some() && !gliding {
            self.glide_refused = true;
        }
    }

    /// Whether a glide asked for is still waiting for the game's ruling at tick `tick`.
    pub fn glide_open(&self, tick: u64) -> bool {
        self.glide.is_some_and(|end| tick <= end)
    }

    /// Whether a refused glide keeps another from opening.
    pub fn glide_locked(&self) -> bool {
        self.glide_refused
    }

    /// Takes a ruling's state with its accepted move. One made under another limit is not.
    pub fn commit(&mut self, next: LimitState) {
        if next.born == self.state.born {
            if !next.last.airborne {
                self.glide_refused = false;
            }
            self.state = next;
        }
    }

    /// A move the limit does not check (creative or spectator, flying, gliding): its step is
    /// remembered with what a glide keeps of it, and the excess and the backlog start afresh.
    pub fn unchecked(&self, step: &Step) -> LimitState {
        let mut next = self.advanced(step);
        next.last = Last {
            moved: step.moved,
            keep: GLIDE_KEEP,
            dy: step.dy,
            airborne: false,
        };
        (next.ahead, next.credit) = (0.0, f64::INFINITY);
        next
    }

    /// A move the server pushed (knockback, an explosion, a wind charge, riptide): not checked,
    /// and nothing is for a grace from now.
    pub fn pushed(&self, step: &Step) -> LimitState {
        let mut next = self.unchecked(step);
        next.grace_until = next.grace_until.max(step.tick.saturating_add(GRACE_TICKS));
        next
    }

    /// The state after `step` if the move stays within what the player can travel; None refuses
    /// it. The state is the limit's only once [`SprintLimit::commit`] takes it with the accepted
    /// move: a move refused afterwards (a collision, a mod's veto) leaves the limit as it was.
    pub fn preview(&self, step: &Step) -> Option<LimitState> {
        if !step.moved.is_finite() || !step.dy.is_finite() {
            return None;
        }
        let mut next = self.advanced(step);
        let elapsed = next.clock_ms - self.state.clock_ms;
        // The velocity the last step left, decayed over the ticks with no move since.
        let ticks = elapsed / step.tick_ms;
        let drag = step.drag.clamp(0.0, 1.0);
        let last = &self.state.last;
        let velocity = last.moved * last.keep * drag.powf((ticks - 1.0).max(0.0));
        let gliding = self.glide_open(step.tick);
        let Some(allowed) = travel(velocity, last, step, next.speed.0, gliding) else {
            return Some(self.unchecked(step));
        };
        let decayed = next.steady * drag.powf(ticks.max(0.0));
        next.steady = (allowed.steady * PUSH_MARGIN).max(decayed);
        let bound = allowed.bound.max(next.steady);
        next.last = Last {
            moved: step.moved.min(bound),
            ..allowed.last
        };
        if step.tick < next.grace_until {
            next.last.moved = step.moved;
            (next.ahead, next.credit) = (0.0, f64::INFINITY);
            return Some(next);
        }
        let ahead = (next.ahead - LEAK).max(0.0) + (step.moved - bound).max(0.0);
        let credit = (next.credit + ticks * bound).min(BACKLOG_TICKS * bound);
        if step.moved > PEAK * bound || ahead > MARGIN || credit < step.moved {
            return None;
        }
        (next.ahead, next.credit) = (ahead, credit - step.moved);
        Some(next)
    }

    /// The state moved on to `step`'s clock and movement speed.
    fn advanced(&self, step: &Step) -> LimitState {
        let mut next = self.state;
        let (peak, read) = next.speed;
        if step.speed >= peak || step.tick.saturating_sub(read) >= SPEED_MEMORY {
            next.speed = (step.speed, step.tick);
        }
        next.clock_ms = next.clock_ms.max(step.clock_ms);
        next
    }
}

/// What one tick allows: the bound on its step, the steady step its medium allows, and the step
/// as the limit remembers it.
struct Travel {
    bound: f64,
    steady: f64,
    last: Last,
}

/// How a move's height follows the last one's.
#[derive(Clone, Copy, PartialEq)]
enum Flight {
    /// Level, or anything else a free flight does not do: on the ground, as far as the limit can
    /// tell.
    Grounded,
    /// As a body in free flight (a jump's rise and fall, a fall off an edge), or levitating.
    Free,
    /// After a free step, one cut short by what it met: a landing, a ceiling.
    CutShort,
}

/// Vanilla's travel for `step` (`travelInAir`, `travelInWater`, `travelInLava`), entered with
/// `velocity` after `last`, at movement speed `speed`, `gliding` while a glide asked for waits for
/// the game. None when nothing bounds it (an unreadable value, a drag of 1 or more).
fn travel(velocity: f64, last: &Last, step: &Step, speed: f64, gliding: bool) -> Option<Travel> {
    let values = [velocity, speed, step.drag, step.gravity, step.input];
    if values.iter().any(|v| !v.is_finite()) || step.drag >= 1.0 {
        return None;
    }
    let (speed, drag) = (speed.max(0.0), step.drag.max(0.0));
    let input = step.input.clamp(0.0, 1.0);
    let kind = if step.levitating {
        Flight::Free
    } else {
        flight(last, step)
    };
    let (push, keep, steady) = match step.fluid {
        Fluid::Water {
            efficiency,
            dolphin,
        } => {
            let (push, keep) = water(speed, efficiency, dolphin);
            let push = push * input + WATER_FLOW;
            (push, keep, push / (1.0 - keep))
        }
        Fluid::Lava => {
            let push = AIR_PUSH * input + LAVA_FLOW;
            (push, LAVA_KEEP, push / (1.0 - LAVA_KEEP))
        }
        Fluid::None if kind == Flight::Grounded => {
            let push = speed * input;
            (push, GROUND_FRICTION * drag, walk_bound(push, drag))
        }
        Fluid::None if gliding => {
            let turn = GLIDE_TURN * ((-last.dy).max(0.0) + step.gravity);
            (turn.max(AIR_PUSH * input), GLIDE_KEEP, 0.0)
        }
        Fluid::None => (AIR_PUSH * input, drag, 0.0),
    };
    Some(Travel {
        bound: velocity + push * PUSH_MARGIN + EPSILON,
        steady,
        last: Last {
            moved: step.moved,
            keep,
            dy: step.dy,
            airborne: step.fluid == Fluid::None && kind == Flight::Free,
        },
    })
}

/// How `step`'s height follows `last`'s: a free flight's is `travelInAir`'s gravity (slow
/// falling's while it falls), then its vertical drag. A jump's rise and fall and a fall off an
/// edge follow it; after a free step, so does one cut short by what it met (a landing, a
/// ceiling). A level step does not.
fn flight(last: &Last, step: &Step) -> Flight {
    let gravity = if step.slow_falling && last.dy <= 0.0 {
        step.gravity.min(0.01)
    } else {
        step.gravity
    };
    let expected = (last.dy - gravity) * VERTICAL_DRAG;
    if (step.dy - expected).abs() <= FLIGHT_TOLERANCE {
        Flight::Free
    } else if last.airborne && step.dy * expected > 0.0 && step.dy.abs() < expected.abs() {
        Flight::CutShort
    } else {
        Flight::Grounded
    }
}

/// `LivingEntity.travelInWater` for a player not sprinting: the push (before the input) and what
/// the water keeps of the velocity, the larger of what the efficiency gives on the ground and off
/// it (halved).
fn water(speed: f64, efficiency: f64, dolphin: bool) -> (f64, f64) {
    let at = |e: f64| {
        let e = if e.is_nan() { 0.0 } else { e.clamp(0.0, 1.0) };
        let keep = if dolphin {
            DOLPHIN_KEEP
        } else {
            WATER_KEEP + (STRIDER_KEEP - WATER_KEEP) * e
        };
        (AIR_PUSH + (speed - AIR_PUSH) * e, keep)
    };
    let ((push, keep), (half_push, half_keep)) = (at(efficiency), at(efficiency / 2.0));
    (push.max(half_push), keep.max(half_keep))
}

/// The longest step (blocks a tick) a player who does not sprint keeps up on any ground, pushed
/// by `push` with the air drag `drag` (below 1). `travelInAir` pushes by the speed on the ground
/// (by `speed * 0.216 / f³` above a friction `f` of 0.6) and keeps `f * drag` of the velocity;
/// over every friction from 0 to 1 the steady step peaks at 0.6 or at 1 (blue ice is 0.989), so
/// no block is read.
pub fn walk_bound(push: f64, drag: f64) -> f64 {
    push * (1.0 / (1.0 - GROUND_FRICTION * drag)).max(0.216 / (1.0 - drag))
}

/// The longest input the client moves with (`LocalPlayer.modifyInput`): 0.98 of a key, a fifth
/// while using an item, the sneaking speed while crouching or crawling, the diagonal brought
/// back to the unit square, so 1 at most.
fn input(sneaking: Option<f64>, item: bool) -> f64 {
    let item = if item { 0.2 } else { 1.0 };
    (0.98 * std::f64::consts::SQRT_2 * sneaking.unwrap_or(1.0) * item).min(1.0)
}

impl Hub {
    /// `PlayerRef::set_sprint_forbidden` on guest `conn`: the limit set, in its grace, or lifted.
    /// The single-player owner, whose moves vanilla never checks, is never forbidden. True when
    /// the state changed; the game stops a running sprint.
    pub fn set_sprint_forbidden(&mut self, conn: u32, forbidden: bool) -> bool {
        let (tick, owner) = (self.ticks, self.singleplayer_owner);
        self.update_guest(conn, |g| {
            if owner == Some(g.uuid) || g.sprint_limit.is_some() == forbidden {
                return false;
            }
            g.sprint_limit = forbidden.then(|| Box::new(SprintLimit::new(tick, Instant::now())));
            true
        })
        .unwrap_or(false)
    }

    /// Whether guest `conn`'s sprint is forbidden; None when it is not here.
    pub fn sprint_forbidden(&self, conn: u32) -> Option<bool> {
        self.guest(conn).map(|g| g.sprint_limit.is_some())
    }

    /// `position_change` for forbidden guest `i` (it has a limit): the limit's ruling on its move
    /// to `to`, None refusing it. What the server moves itself, or vanilla does not check, passes
    /// unchecked. The ruling is the limit's only once the accepted move commits it.
    pub(super) fn sprint_limit_ruling(&mut self, i: usize, to: [f64; 3]) -> Option<LimitState> {
        let (tick, owner) = (self.ticks, self.singleplayer_owner);
        let tick_ms = 1000.0 / f64::from(self.ticking.0.max(1.0));
        let now = Instant::now();
        self.guests.update(i, |g| {
            let unchecked = owner == Some(g.uuid)
                || g.creative()
                || g.spectator()
                || g.abilities.flying
                || g.fall_flying;
            let pushed = g.motion.as_deref().is_some_and(pushed_by_the_server);
            let step = weigh(g, tick, tick_ms, to);
            let limit = g.sprint_limit.as_deref_mut()?;
            let step = Step {
                clock_ms: limit.clock_ms(tick, now, tick_ms),
                ..step
            };
            if unchecked {
                Some(limit.unchecked(&step))
            } else if pushed {
                Some(limit.pushed(&step))
            } else {
                limit.preview(&step)
            }
        })
    }
}

/// Guest `g`'s move to `to` at tick `tick`, as the limit weighs it, its clock apart: the server's
/// own values for the guest, its body's when it has one.
fn weigh(g: &mut Guest, tick: u64, tick_ms: f64, to: [f64; 3]) -> Step {
    let pose = g.pose();
    // `isMovingSlowly`: crouching, or crawling (swimming out of the water).
    let slowly = |water: bool| pose == Pose::Crouching || (pose == Pose::Swimming && !water);
    let item = g.living_flags & 1 != 0;
    let effect = |name: &str| g.effects.get(name).is_some();
    let (levitating, slow_falling) = (effect("levitation"), effect("slow_falling"));
    let dolphin = effect("dolphins_grace");
    let mut step = Step {
        tick,
        clock_ms: 0.0,
        tick_ms,
        moved: (to[0] - g.position[0]).hypot(to[2] - g.position[2]),
        dy: to[1] - g.position[1],
        speed: DEFAULT_SPEED,
        drag: DEFAULT_DRAG,
        gravity: DEFAULT_GRAVITY,
        input: input(slowly(false).then_some(DEFAULT_SNEAKING), item),
        fluid: Fluid::None,
        levitating,
        slow_falling,
    };
    if let Some(m) = g.motion.as_deref_mut() {
        let (water, lava) = (m.fluids.was_touching_water, m.is_in_lava());
        let sneaking = attribute(m, "minecraft:sneaking_speed", DEFAULT_SNEAKING);
        let efficiency = attribute(m, "minecraft:water_movement_efficiency", 0.0);
        step.speed = attribute(m, "minecraft:movement_speed", DEFAULT_SPEED);
        step.drag = air_drag(m);
        step.gravity = attribute(m, "minecraft:gravity", DEFAULT_GRAVITY);
        step.input = input(slowly(water).then_some(sneaking), item);
        step.fluid = if water {
            Fluid::Water {
                efficiency,
                dolphin,
            }
        } else if lava {
            Fluid::Lava
        } else {
            Fluid::None
        };
    }
    step
}

/// The server moves the player itself: a velocity it gave (knockback, an explosion), the grace
/// after an impulse (a wind charge, a mace), riptide.
fn pushed_by_the_server(m: &PlayerMotion) -> bool {
    m.impulse.is_in_grace_time()
        || m.auto_spin_attack_ticks > 0
        || m.velocity.x.hypot(m.velocity.z) > VELOCITY_EPSILON
}

/// Attribute `name` of body `m`, or `default` where it has none.
fn attribute(m: &mut PlayerMotion, name: &str, default: f64) -> f64 {
    m.attribute(name).unwrap_or(default)
}

/// `LivingEntity.travelInAir`'s drag: 0.91, changed by the `air_drag_modifier` attribute.
fn air_drag(m: &mut PlayerMotion) -> f64 {
    let modifier = attribute(m, "minecraft:air_drag_modifier", 1.0);
    f64::from(horizon_world::living_air::modified_friction(
        0.91,
        modifier as f32,
    ))
}
