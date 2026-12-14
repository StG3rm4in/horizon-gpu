//! A guest's click on another player (`handleInteract` with INTERACT): the server aims the
//! guest at that player as at a mob, and the mods' `entity_interact_specific` and
//! `entity_interact` hear the click with the kind `minecraft:player`, as they hear one on a
//! mob. The click used to stop before them (`look_at_entity` knows no player, `level_entity`
//! leaves the players aside): a medical kit used on a downed player did nothing.
use super::*;
use crate::game::lan::LanSettings;
use crate::game::native_entity_refs::tests::with_game;
use horizon_client::{
    chunk::Chunk,
    lan::{Joined, NetConfig, PlayerSender, guest::Guest, hub::HubConfig},
};
use horizon_protocol::packets::configuration::ClientInformation;
use mod_api::{Flow, Hooks, HostSide, InteractionResult, ServerHost};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering},
};

/// The guest who clicks and the player clicked: connection and entity id.
const ACTOR: (u32, i32) = (12, 9_012);
const PATIENT: (u32, i32) = (13, 9_013);
/// Where the click lands, from the patient's feet (the packet's location).
const LOCATION: [f64; 3] = [0.0, 1.0, 0.0];

/// What the spy heard, in order: the entity, its kind, and the location or the hand.
#[derive(Clone, Debug, PartialEq)]
enum Heard {
    Specific(i32, String, [f64; 3]),
    Interact(i32, String, Hand),
}

#[derive(Clone, Default)]
struct InteractSpy {
    heard: Arc<Mutex<Vec<Heard>>>,
    /// `entity_interact` takes the click (CONSUME).
    claim: Arc<AtomicBool>,
}

#[mod_api::__subscriptions]
impl Hooks for InteractSpy {
    fn entity_interact_specific(
        &self,
        _: &mut dyn ServerHost,
        event: &mut mod_api::EntityInteractSpecificEvent<'_>,
    ) -> Flow {
        self.heard.lock().unwrap().push(Heard::Specific(
            event.entity,
            event.kind.to_owned(),
            event.location,
        ));
        Flow::Continue
    }

    fn entity_interact(
        &self,
        host: HostSide<'_>,
        event: &mut mod_api::EntityInteractEvent<'_>,
    ) -> Option<InteractionResult> {
        assert!(matches!(host, HostSide::Server(_)));
        self.heard.lock().unwrap().push(Heard::Interact(
            event.entity,
            event.kind.to_owned(),
            event.hand,
        ));
        self.claim
            .load(Ordering::Relaxed)
            .then_some(InteractionResult::Consume)
    }
}

/// Hosts the level in place with the actor and the patient a block and a half apart along +z,
/// the actor facing away (yaw 180): their receivers, which keep their connections open.
fn two_players(game: &mut Game<'_>) -> Vec<std::sync::mpsc::Receiver<horizon_client::lan::Out>> {
    game.world
        .chunks
        .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
    game.lan_host(
        LanSettings {
            port: 0,
            guest_commands: false,
            force_game_mode: false,
        },
        NetConfig {
            listen: false,
            announce: false,
            lod_distance: 0,
            ..NetConfig::lan(0, String::new(), 2)
        },
        HubConfig {
            default_game_mode: 0,
            guest_commands: false,
            force_game_mode: false,
            hardcore: false,
            view_distance: 2,
            simulation_distance: 2,
            dimension: game.dim.id().to_owned(),
            allow_flight: true,
            seed: 0,
            max_players: 2,
            integrated: true,
            levels: game.level_shapes,
            level_seeds: game.levels.runtime.seeds(),
        },
    )
    .unwrap();
    let mut receivers = Vec::new();
    for ((conn, id), at) in [(ACTOR, [0.5, 64.0, 0.5]), (PATIENT, [0.5, 64.0, 2.0])] {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut guest = Guest::new(
            Joined {
                conn,
                uuid: u128::from(conn),
                name: format!("guest_{conn}"),
                properties: Vec::new(),
                info: ClientInformation::new(8),
                brand: String::new(),
                sender: PlayerSender::new(tx, Arc::new(AtomicUsize::new(0))),
                latency: Arc::new(AtomicI32::new(0)),
                address: "127.0.0.1:1".parse().unwrap(),
                expected: false,
            },
            id,
            at,
            10,
        );
        guest.placed = true;
        guest.dimension = game.dim.id().into();
        if conn == ACTOR.0 {
            guest.yaw = 180.0;
        }
        game.lan.as_mut().unwrap().hub.guests.push(guest);
        receivers.push(rx);
    }
    // The bodies enter the entity table, as a join puts them there.
    game.reset_entity_residency();
    receivers
}

fn actor_index(game: &Game<'_>) -> usize {
    game.lan
        .as_ref()
        .unwrap()
        .hub
        .guests
        .connection_index(ACTOR.0)
        .unwrap()
}

/// The actor's Interact packet on the patient reaches `entity_interact_specific`, then
/// `entity_interact`, on the server, with the kind `minecraft:player` and the packet's hand; a
/// hook that takes the click consumes it, as on a mob.
#[test]
#[ignore = "daily"]
fn a_guests_click_on_another_player_reaches_the_interaction_hooks() {
    let spy = InteractSpy::default();
    let mods = vec![mod_api::ModEntry::new(
        "player_interact_spy",
        Box::new(spy.clone()),
    )]
    .into();
    mod_platform::testing::with_mods(mods, || {
        with_game(|game| {
            let _receivers = two_players(game);
            let player = "minecraft:player".to_owned();
            game.lan_guest_packet(
                ACTOR.0,
                S::Interact(play::Interact {
                    id: PATIENT.1,
                    hand: 1,
                    location: LOCATION,
                    secondary: false,
                }),
            );
            assert_eq!(
                *spy.heard.lock().unwrap(),
                [
                    Heard::Specific(PATIENT.1, player.clone(), LOCATION),
                    Heard::Interact(PATIENT.1, player.clone(), Hand::Off),
                ]
            );

            spy.heard.lock().unwrap().clear();
            spy.claim.store(true, Ordering::Relaxed);
            let gi = actor_index(game);
            assert_eq!(
                game.guest_interact(ACTOR.0, gi, PATIENT.1, Hand::Main, LOCATION),
                Ok(true),
                "the hook took the click",
            );
            assert_eq!(
                *spy.heard.lock().unwrap(),
                [
                    Heard::Specific(PATIENT.1, player.clone(), LOCATION),
                    Heard::Interact(PATIENT.1, player, Hand::Main),
                ]
            );
        });
    });
}

/// `look_at_other_player` aims the actor at a point of the patient's box, as at a mob, and
/// finds nobody under the actor's own id or an id no player has.
#[test]
#[ignore = "daily"]
fn another_player_is_aimed_at_as_a_mob_is() {
    with_game(|game| {
        let _receivers = two_players(game);
        let gi = actor_index(game);
        assert!(game.look_at_other_player(gi, ACTOR.1).is_none(), "oneself");
        assert!(
            game.look_at_other_player(gi, 4_242).is_none(),
            "no such player"
        );
        assert_eq!(game.lan.as_ref().unwrap().hub.guests[gi].yaw, 180.0);
        let b = game
            .other_player_box(gi, PATIENT.1)
            .expect("the patient's box");
        let (lo, hi) = (b.min_position(), b.max_position());
        let (aim, eye) = game.look_at_other_player(gi, PATIENT.1).expect("aimed");
        for (k, (lo, hi)) in [(lo.x, hi.x), (lo.y, hi.y), (lo.z, hi.z)]
            .into_iter()
            .enumerate()
        {
            assert!(
                lo <= aim[k] && aim[k] <= hi,
                "{aim:?} is outside the patient"
            );
        }
        assert!(eye[2] < aim[2], "the patient is ahead along +z");
        let guest = &game.lan.as_ref().unwrap().hub.guests[gi];
        // Turned to face the patient (south, +z), looking down at their middle.
        assert!(guest.yaw.abs() < 0.01, "yaw {}", guest.yaw);
        assert!(guest.pitch > 0.0, "pitch {}", guest.pitch);
    });
}
