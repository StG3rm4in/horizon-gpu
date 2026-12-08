//! `player_sprint_start` and `PlayerRef::stop_sprinting`, the hub's half: a start the server would
//! take waits for the game's ruling only when a mod listens, and a stop clears the server's sprint.
use super::pending_move_tests::{drain, standing, walking};
use super::*;

/// The sprint bit of the shared flags.
const SPRINT: i8 = 0x08;

pub(super) fn command(action: i32) -> S {
    S::PlayerCommand(play::PlayerCommand {
        id: 0,
        action,
        data: 0,
    })
}

/// The starts held for the game, by connection.
pub(super) fn held_starts(events: &[HostEvent]) -> Vec<u32> {
    events
        .iter()
        .filter_map(|e| match e {
            HostEvent::SprintStart(conn) => Some(*conn),
            _ => None,
        })
        .collect()
}

/// The sprint changes passed on to the game for `player_sprint`: connection and action.
fn told(events: &[HostEvent]) -> Vec<(u32, i32)> {
    events
        .iter()
        .filter_map(|e| match e {
            HostEvent::Packet(conn, p) => match &**p {
                S::PlayerCommand(c) if matches!(c.action, 1 | 2) => Some((*conn, c.action)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// The no-mod path is unchanged: the start is taken in place, `player_sprint` is told, and the
/// packets behind it go on in the same pass.
#[test]
fn with_no_listener_a_start_is_taken_in_place_and_the_turn_goes_on() {
    let mut hub = standing(false, vec![command(1), walking(1.0)]);
    let conn = hub.guests[0].conn;
    let events = drain(&mut hub);
    assert!(held_starts(&events).is_empty(), "nothing is held");
    assert!(!hub.packets_paused());
    assert_eq!(told(&events), [(conn, 1)]);
    let g = &hub.guests[0];
    assert!(g.sprinting && g.client_sprinting);
    assert!(
        g.inbox.is_empty(),
        "the move behind it went in the same pass"
    );
}

#[test]
fn a_listened_start_waits_for_the_ruling_with_the_later_packets_behind_it() {
    let mut hub = standing(false, vec![command(1), walking(1.0)]);
    hub.sprint_starts_listened = true;
    let conn = hub.guests[0].conn;
    let events = drain(&mut hub);
    assert_eq!(held_starts(&events), [conn]);
    assert!(told(&events).is_empty());
    assert!(matches!(events.last(), Some(HostEvent::InputCredits(_))));
    assert!(hub.packets_paused(), "the turn waits for the game");
    assert!(
        !hub.guests[0].sprinting,
        "nothing is taken before the ruling"
    );
    assert_eq!(hub.guests[0].inbox.len(), 1, "the move waits behind it");

    assert!(hub.resolve_sprint_start(conn, true));
    assert!(hub.guests[0].sprinting && hub.guests[0].client_sprinting);
    let events = drain(&mut hub);
    assert!(held_starts(&events).is_empty() && told(&events).is_empty());
    assert!(!hub.packets_paused());
    assert!(
        hub.guests[0].inbox.is_empty(),
        "the turn went on in the same tick"
    );
}

#[test]
fn a_refused_start_leaves_the_player_not_sprinting_and_resends_its_flags() {
    let mut hub = standing(false, vec![command(1)]);
    hub.sprint_starts_listened = true;
    let conn = hub.guests[0].conn;
    hub.guests.update(0, |g| g.sent_shared = 0);
    drain(&mut hub);
    assert!(!hub.resolve_sprint_start(conn, false));
    let g = &hub.guests[0];
    assert!(!g.sprinting, "the server's player is not sprinting");
    assert!(
        g.client_sprinting,
        "the client started before it asked: its speed stays allowed until it stops"
    );
    assert_eq!(
        g.sent_shared & SPRINT,
        SPRINT,
        "the next sync sends the client its flags, the sprint bit clear"
    );
    drain(&mut hub);
    assert!(!hub.packets_paused());
}

#[test]
fn a_start_while_sprinting_and_a_stop_are_never_held() {
    let mut hub = standing(false, vec![command(1), command(2)]);
    hub.sprint_starts_listened = true;
    hub.guests.update(0, |g| g.sprinting = true);
    let conn = hub.guests[0].conn;
    let events = drain(&mut hub);
    assert!(held_starts(&events).is_empty());
    assert!(!hub.packets_paused());
    assert_eq!(told(&events), [(conn, 2)], "only the stop changed anything");
    assert!(!hub.guests[0].sprinting);
}

#[test]
fn stopping_clears_the_sprint_and_marks_the_flags_for_resending() {
    let mut hub = standing(false, vec![command(1)]);
    let conn = hub.guests[0].conn;
    drain(&mut hub);
    assert!(hub.guests[0].sprinting);
    // Started and stopped before any sync: the client never heard the server's sprint.
    hub.guests.update(0, |g| g.sent_shared = 0);
    assert!(hub.stop_sprinting(conn));
    let g = &hub.guests[0];
    assert!(!g.sprinting);
    assert!(
        g.client_sprinting,
        "what the client last said stays, as after a hit's knockback"
    );
    assert_eq!(g.sent_shared & SPRINT, SPRINT);
    assert!(!hub.stop_sprinting(conn), "nothing is left to stop");
    let stranger = conn.wrapping_add(1);
    assert!(!hub.stop_sprinting(stranger), "no such guest");
    assert!(!hub.resolve_sprint_start(stranger, true), "no such guest");
}

/// A listener that disconnected the player while it ruled, and let the start through: nothing is
/// taken for a player on its way out.
#[test]
fn a_start_is_not_taken_for_a_player_a_listener_disconnected() {
    for leaving in [false, true] {
        let mut hub = standing(false, vec![command(1)]);
        hub.sprint_starts_listened = true;
        let conn = hub.guests[0].conn;
        assert_eq!(held_starts(&drain(&mut hub)), [conn]);
        hub.guests.update(0, |g| {
            g.disconnect_pending = !leaving;
            g.leaving = leaving;
        });
        assert!(!hub.resolve_sprint_start(conn, true));
        assert!(!hub.guests[0].sprinting);
    }
}
