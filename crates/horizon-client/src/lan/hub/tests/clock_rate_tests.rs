//! A clock's rate (`/time rate`, a mod's `level_set_clock_rate`) reaches the players through the
//! time sync: at once when it changes, with the clock's time unmoved, and in the full sync a
//! joining player gets (`ServerClockManager.modifyClock` and `createFullSyncPacket`).
use super::*;

/// The hub's per-tick world sync with the Overworld clock at `day`, running at `rate`.
fn sync_at(hub: &mut Hub, day: i64, rate: f32) {
    let mut world = World::new(horizon_world::registry::BlockStateId(0), 0);
    world.day_time = day;
    let mut next_entity = 2;
    let border = crate::worldborder::WorldBorder::default();
    let ctx = TickCtx {
        sea_level: 63,
        world: &mut world,
        entities: &[],
        next_entity: &mut next_entity,
        spawn: [0.5, 64.0, 0.5],
        spawn_angle: [0.0; 2],
        spawn_dimension: "minecraft:overworld",
        difficulty: 2,
        difficulty_locked: false,
        clock_rate: rate,
        tick_rate: 20.0,
        tick_frozen: false,
        tick_steps: Default::default(),
        collision: None,
        border: &border,
        streaming: None,
    };
    hub.sync_world(&ctx);
}

/// The clock states the guest was sent: each one's total ticks and rate.
fn clocks_sent(rx: &std::sync::mpsc::Receiver<crate::lan::Out>) -> Vec<(i64, f32)> {
    sent(rx)
        .into_iter()
        .flat_map(|packet| match packet {
            play::Clientbound::SetTime(time) => time.clocks,
            _ => Vec::new(),
        })
        .map(|clock| (clock.total_ticks, clock.rate))
        .collect()
}

#[test]
fn a_new_clock_rate_reaches_the_players_at_once_without_a_jump() {
    let (mut hub, rx) = hub_with_a_guest();
    sync_at(&mut hub, 1_000, 1.0);
    sync_at(&mut hub, 1_001, 1.0);
    let _ = clocks_sent(&rx);
    // A slower clock: the players get the rate at the time the clock shows.
    sync_at(&mut hub, 1_001, 0.75);
    assert_eq!(clocks_sent(&rx), [(1_001, 0.75)]);
    // Running at it sends nothing more: the clients advance the clock themselves.
    sync_at(&mut hub, 1_002, 0.75);
    sync_at(&mut hub, 1_002, 0.75);
    assert!(clocks_sent(&rx).is_empty());
    // Stopped (rate 0, or `advance_time` off, which the game sends as 0), then faster.
    sync_at(&mut hub, 1_002, 0.0);
    assert_eq!(clocks_sent(&rx), [(1_002, 0.0)]);
    sync_at(&mut hub, 1_002, 2.5);
    assert_eq!(clocks_sent(&rx), [(1_002, 2.5)]);
    // Two ticks at 2.5 is a step of at most 3 per tick: no resend.
    sync_at(&mut hub, 1_004, 2.5);
    sync_at(&mut hub, 1_007, 2.5);
    assert!(clocks_sent(&rx).is_empty());
}

#[test]
fn a_joining_player_gets_the_rate_in_the_full_sync() {
    let (mut hub, _rx) = hub_with_a_guest();
    // The Overworld's clock, id 0 in the synchronized registry.
    hub.clock_ids = vec![0];
    let mut world = World::new(horizon_world::registry::BlockStateId(0), 0);
    world.day_time = 13_000;
    let C::SetTime(time) = hub.time_packet(&world, 0.8) else {
        panic!("the full sync is a time packet");
    };
    let clocks: Vec<_> = time
        .clocks
        .iter()
        .map(|c| (c.clock, c.total_ticks, c.rate))
        .collect();
    assert_eq!(clocks, [(0, 13_000, 0.8)]);
}
