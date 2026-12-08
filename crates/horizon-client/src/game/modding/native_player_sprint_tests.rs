//! `player_sprint_start` and `PlayerRef::stop_sprinting` in the real game tick: a listening mod
//! refuses a start and stops a running sprint, and the server's player reads not sprinting.
use super::native_guest_turn_tests::with_guests;
use horizon_client::lan::guest::{Guest, InboxItem};
use horizon_protocol::packets::play::{PlayerCommand, Serverbound as S};
use mod_api::{Flow, Hooks, ModEntry, PlayerSprintEvent, PlayerSprintStartEvent, ServerHost};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

/// A body-health rule. While `legless`, a start is refused; while `stop_heard`, a sprint that
/// `player_sprint` hears is ended at once, from inside the player's turn. Records what it heard.
#[derive(Clone, Default)]
struct Legs {
    legless: Arc<AtomicBool>,
    stop_heard: Arc<AtomicBool>,
    heard: Arc<Mutex<Vec<&'static str>>>,
}

impl Legs {
    fn take(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.heard.lock().unwrap())
    }

    fn note(&self, what: &'static str) {
        self.heard.lock().unwrap().push(what);
    }
}

#[mod_api::__subscriptions]
impl Hooks for Legs {
    fn player_sprint_start(
        &self,
        _: &mut dyn ServerHost,
        _event: &mut PlayerSprintStartEvent<'_>,
    ) -> Flow {
        self.note("start");
        if self.legless.load(Ordering::SeqCst) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn player_sprint(&self, host: &mut dyn ServerHost, event: &mut PlayerSprintEvent<'_>) {
        self.note(if event.sprinting { "sprint" } else { "walk" });
        if event.sprinting
            && self.stop_heard.load(Ordering::SeqCst)
            && let Some(player) = host.player(event.player)
        {
            let stopped = player.stop_sprinting(host);
            self.note(if stopped { "stopped" } else { "kept" });
        }
    }
}

/// Guest 13's START_SPRINTING.
fn start() -> S {
    S::PlayerCommand(PlayerCommand {
        id: 13,
        action: 1,
        data: 0,
    })
}

/// Guest 13 loaded, long past its first tick, with `packets` in its inbox.
fn queue(game: &mut super::Game<'_>, packets: Vec<S>) {
    let hub = &mut game.lan.as_mut().unwrap().hub;
    hub.ticks = 10;
    hub.update_guest(13, |g| {
        g.load_timeout = 0;
        g.first_good = g.position;
        g.level_entered = 0;
        g.inbox
            .extend(packets.into_iter().map(|p| InboxItem::Packet(p, None)));
    });
}

/// One server tick of the real game: the poll, the guests' packets, and the events the hub tells
/// the game, with the mods' ruling in them.
fn game_tick(game: &mut super::Game<'_>) {
    game.level_pass.packets_drained = false;
    game.tick_lan_packets();
}

fn guest<'a>(game: &'a super::Game<'_>) -> &'a Guest {
    game.lan.as_ref().unwrap().hub.guest(13).unwrap()
}

/// Whether guest 13's server body has the sprint speed modifier (None: no body yet).
fn sprint_modifier(game: &super::Game<'_>) -> Option<bool> {
    guest(game).motion.as_ref().map(|m| m.has_sprint_modifier())
}

#[test]
#[ignore = "daily"]
fn a_listening_mod_refuses_a_start_and_stops_a_running_sprint() {
    let legs = Legs::default();
    let mods = vec![ModEntry::new("legs", Box::new(legs.clone()))].into();
    mod_platform::testing::with_mods(mods, || {
        with_guests(|game| {
            // A leg lost: the start is refused and the player stays not sprinting.
            legs.legless.store(true, Ordering::SeqCst);
            queue(game, vec![start()]);
            game_tick(game);
            assert!(game.lan.as_ref().unwrap().hub.sprint_starts_listened);
            assert_eq!(
                legs.take(),
                ["start"],
                "a refused start is not `player_sprint`'s"
            );
            assert!(!guest(game).sprinting);
            assert!(guest(game).inbox.is_empty(), "ruled in the same tick");

            // Legs back: the start is taken and `player_sprint` hears it as before.
            legs.legless.store(false, Ordering::SeqCst);
            queue(game, vec![start()]);
            game_tick(game);
            assert_eq!(legs.take(), ["start", "sprint"]);
            assert!(guest(game).sprinting);
            assert_eq!(sprint_modifier(game), Some(true));

            // A leg lost mid-sprint: the mod stops the running sprint outside the turn.
            let epoch = game.native_lifecycle.epoch().unwrap();
            let entity = mod_api::EntityRef::new(epoch, 13);
            let player = mod_api::__private::game::player_ref(entity, 13);
            assert!(player.stop_sprinting(game));
            assert!(!guest(game).sprinting);
            assert_eq!(sprint_modifier(game), Some(false));
            assert!(!player.stop_sprinting(game), "nothing is left to stop");
            let stale = mod_api::__private::game::player_ref(entity, 999);
            assert!(!stale.stop_sprinting(game));

            // From inside the player's own turn: the listener ends the sprint it hears.
            legs.stop_heard.store(true, Ordering::SeqCst);
            queue(game, vec![start()]);
            game_tick(game);
            assert_eq!(legs.take(), ["start", "sprint", "stopped"]);
            assert!(!guest(game).sprinting);
            assert_eq!(sprint_modifier(game), Some(false));
        });
    });
}

/// The no-mod path: nothing listens, nothing is held, and the start is taken in the tick.
#[test]
#[ignore = "daily"]
fn with_no_listener_a_start_is_taken_in_the_tick_as_before() {
    with_guests(|game| {
        queue(game, vec![start()]);
        game_tick(game);
        assert!(!game.lan.as_ref().unwrap().hub.sprint_starts_listened);
        assert!(guest(game).sprinting);
        assert!(guest(game).inbox.is_empty());
    });
}
