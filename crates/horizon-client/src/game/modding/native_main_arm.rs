//! A player's main arm (`Player.getMainArm`) as a server mod may force it
//! (`PlayerRef::set_main_arm_override`, a player who lost an arm), and as this game uses it: the
//! hub keeps the force with the connection and sends the arm in effect as the usual
//! `Avatar.DATA_PLAYER_MAIN_HAND`. A Horizon client is told on `horizon:main_arm` whether a
//! force holds, and draws its own player with it, else with its option.

use super::Game;
use mod_api::{MainHand, PlayerRef};

/// The local player's arm (whether LEFT) on a client: the arm a server mod forces
/// (`RemoteState::forced_main_arm`), else the option, as vanilla's `LocalPlayer.getMainArm`.
/// The own `DATA_PLAYER_MAIN_HAND` echoes are not read, so one that answers an option the
/// player has changed since, however late it comes, cannot move the arm.
fn own_arm_left(forced: Option<bool>, option_left: bool) -> bool {
    forced.unwrap_or(option_left)
}

impl Game<'_> {
    pub(super) fn player_set_main_arm_override(
        &mut self,
        player: PlayerRef,
        arm: Option<MainHand>,
    ) -> bool {
        if !self.is_logical_server() || self.player_handle_read(player).is_none() {
            return false;
        }
        // HumanoidArm ids: LEFT 0, RIGHT 1.
        let arm = arm.map(|arm| i32::from(arm != MainHand::Left));
        let Some(host) = self.lan.as_mut() else {
            return false;
        };
        host.hub
            .set_main_arm_override(player.uuid(), player.entity().id(), arm)
    }

    pub(super) fn player_main_arm(&self, player: PlayerRef) -> Option<MainHand> {
        let left = if self.is_logical_server() {
            self.player_handle_read(player)?;
            let hub = &self.lan.as_ref()?.hub;
            hub.main_arm(player.uuid(), player.entity().id())? != 1
        } else {
            (self.local_player()? == player).then_some(())?;
            self.player_main_arm_left()
        };
        Some(if left {
            MainHand::Left
        } else {
            MainHand::Right
        })
    }

    /// Whether the player this game acts for holds their main-hand item in the left arm: on a
    /// server during a player's turn, that player's arm in effect (a mod's forced arm, else their
    /// client's option); on a client, the arm a server mod forces on the local player, else the
    /// option (`own_arm_left`). Every local use of the arm reads this; the options screen and the
    /// client information packet keep the option. A query about another player reads theirs
    /// (`Guest::main_arm`).
    pub(super) fn player_main_arm_left(&self) -> bool {
        if let (Some(uuid), Some(entity)) = (self.lan_acting_uuid, self.lan_acting_entity)
            && let Some(host) = self.lan.as_ref()
            && let Some(i) = host.hub.guests.identity_index(uuid, entity)
        {
            return host.hub.guests[i].main_arm() != 1;
        }
        let forced = self.remote.as_ref().and_then(|r| r.forced_main_arm);
        own_arm_left(forced, self.settings.main_hand_left)
    }
}

#[cfg(test)]
mod tests {
    use super::own_arm_left;
    use mod_api::{Hooks, MainHand, PlayerLoggedInEvent, ServerHost};

    /// A server mod for a player who lost his right arm: it forces his left arm as he joins.
    struct Amputee;
    #[mod_api::__subscriptions]
    impl Hooks for Amputee {
        fn player_logged_in(&self, host: &mut dyn ServerHost, event: &mut PlayerLoggedInEvent<'_>) {
            if let Some(player) = host.player(event.player) {
                let _ = player.set_main_arm_override(host, Some(MainHand::Left));
            }
        }
    }

    #[test]
    fn without_a_force_the_option_applies() {
        assert!(!own_arm_left(None, false));
        assert!(own_arm_left(None, true));
    }

    #[test]
    fn a_force_holds_whatever_the_option() {
        for option in [false, true] {
            assert!(own_arm_left(Some(true), option), "a forced LEFT");
            assert!(!own_arm_left(Some(false), option), "a forced RIGHT");
        }
    }

    /// A server mod forces the left arm of a right-handed player as he logs in: his own client
    /// is told of the force and sent LEFT, and holds its items in the left arm while his option
    /// still says RIGHT, whatever late echoes of his option come; another player's client draws
    /// him left-handed. Once the force is lifted his option decides again, late echoes or not.
    #[test]
    #[ignore = "daily"]
    fn a_mods_forced_left_arm_reaches_the_players_own_client_and_another_player() {
        use crate::game::view_pass::tests::{host_a_viewer, open_game};
        use horizon_client::lan::{Joined, Out, PlayerSender, guest::Guest};
        use horizon_protocol::{
            buf::Reader,
            connection::Pipe,
            entity_data::{Value, serializer},
            main_arm,
            packets::play::{AddEntity, Clientbound as C, SetEntityData},
        };
        use mod_api::ModEntry;
        use std::{
            sync::mpsc::Receiver,
            time::{Duration, Instant},
        };

        /// The packets about `id` the receiver got, and the main arm forces.
        fn about(rx: &Receiver<Out>, id: i32, into: &mut Vec<C>) {
            let bodies = rx.try_iter().flat_map(|o| match o {
                Out::Packet(body) => vec![body],
                Out::Packets(bodies) => bodies,
                Out::Disconnect(_) => Vec::new(),
            });
            for body in bodies {
                let mut r = Reader::new(&body);
                let Ok(id_of) = r.varint() else {
                    continue;
                };
                match C::decode(id_of, r.rest()) {
                    Ok(C::SetEntityData(p)) if p.id == id => into.push(C::SetEntityData(p)),
                    Ok(C::AddEntity(p)) if p.id == id => into.push(C::AddEntity(p)),
                    Ok(C::CustomPayload(p)) if p.channel == main_arm::CHANNEL => {
                        into.push(C::CustomPayload(p));
                    }
                    _ => {}
                }
            }
        }
        let forced = |packets: &[C]| {
            packets
                .iter()
                .filter_map(|p| match p {
                    C::CustomPayload(p) => main_arm::decode(&p.data).ok(),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let left = |packets: &[C]| {
            packets.iter().any(|p| {
                matches!(p, C::SetEntityData(d)
                    if d.values.iter().any(|v| v.0 == 15 && v.2 == Value::Id(0)))
            })
        };

        let root = std::path::PathBuf::from(std::env::var_os("HORIZON_TEST_RESOURCES").unwrap());
        let home =
            std::path::PathBuf::from(std::env::var_os("HORIZON_HOME").unwrap()).join("main-arm");
        let _ = std::fs::remove_dir_all(&home);
        let mods: mod_api::Mods = vec![ModEntry::new("amputee", Box::new(Amputee))].into();
        let (viewer, own, seen) = mod_platform::testing::with_mods(mods, || {
            let mut resources = None;
            let mut game = open_game(&mut resources, &root, &home);
            let own_rx = host_a_viewer(&mut game);
            let viewer = game.next_entity as i32;
            // Ada stands next to him; her client is the one that sees him.
            let (tx, ada_rx) = std::sync::mpsc::channel();
            game.next_entity += 1;
            let mut ada = Guest::new(
                Joined {
                    conn: 3,
                    uuid: 3,
                    name: "Ada".into(),
                    properties: Vec::new(),
                    info: horizon_protocol::packets::configuration::ClientInformation::new(2),
                    brand: "vanilla".into(),
                    sender: PlayerSender::new(tx, std::sync::Arc::default()),
                    latency: std::sync::Arc::new(std::sync::atomic::AtomicI32::new(0)),
                    address: "127.0.0.1:25566".parse().unwrap(),
                    expected: false,
                },
                game.next_entity as i32,
                [2.5, 80.0, 0.5],
                2,
            );
            ada.placed = true;
            ada.loaded = true;
            ada.loading = false;
            ada.load_timeout = 0;
            ada.dimension = "minecraft:overworld".into();
            ada.max_unacknowledged = 1000;
            // Her client already has the column they stand in, so the tracker pairs him with her
            // on its first pass (as `native_living_flags`'s observer guests are set up).
            ada.sent_chunks.insert((0, 0));
            game.lan.as_mut().unwrap().hub.guests.push(ada);
            game.native_lifecycle
                .begin_open(mod_api::Authority::IntegratedServer);
            game.announce_login(2, "Viewer");
            let player = game.player(2).expect("the viewer is online");
            assert_eq!(
                player.main_arm(&game),
                Some(MainHand::Left),
                "the force is in effect"
            );
            let (mut own, mut seen) = (Vec::new(), Vec::new());
            let deadline = Instant::now() + Duration::from_secs(20);
            while !(left(&own) && left(&seen)) && Instant::now() < deadline {
                game.tick_server(false).unwrap();
                about(&own_rx, viewer, &mut own);
                about(&ada_rx, viewer, &mut seen);
                std::thread::sleep(Duration::from_millis(20));
            }
            (viewer, own, seen)
        });
        assert!(left(&own), "his own client is sent LEFT");
        assert_eq!(forced(&own), [Some(true)], "and told of the force, once");
        assert!(left(&seen), "the other player's client is sent LEFT");
        assert!(forced(&seen).is_empty(), "only the forced player is told");

        // His own client: right-handed by option, left-handed in effect.
        crate::game::native_entity_refs::tests::with_client_game(|game| {
            let (client, _server) = Pipe::pair();
            game.connect_local(client, "Viewer").unwrap();
            let remote = game.remote.as_mut().unwrap();
            remote.logged_in = true;
            remote.entity_id = viewer;
            assert!(!game.player_main_arm_left(), "the option alone: RIGHT");
            for packet in own.into_iter().filter(|p| !matches!(p, C::AddEntity(_))) {
                game.handle_packet(packet).unwrap();
            }
            assert!(!game.settings.main_hand_left, "the option still says RIGHT");
            assert!(
                game.player_main_arm_left(),
                "the client holds its items in the left arm"
            );
            // Echoes of the option, late and out of order, between option changes.
            let echo = |arm: i32| {
                C::SetEntityData(SetEntityData {
                    id: viewer,
                    values: vec![(15, serializer::HUMANOID_ARM, Value::Id(arm))],
                })
            };
            for (option, late) in [(true, 1), (false, 0), (true, 1)] {
                game.settings.main_hand_left = option;
                game.handle_packet(echo(late)).unwrap();
                assert!(game.player_main_arm_left(), "the force holds");
            }
            game.settings.main_hand_left = false;
            game.handle_packet(main_arm::packet(None)).unwrap();
            assert!(!game.player_main_arm_left(), "lifted: the option, RIGHT");
            game.handle_packet(echo(0)).unwrap();
            assert!(
                !game.player_main_arm_left(),
                "a late LEFT echo changes nothing"
            );
            game.settings.main_hand_left = true;
            assert!(game.player_main_arm_left(), "a new option applies at once");
            game.handle_packet(echo(1)).unwrap();
            assert!(
                game.player_main_arm_left(),
                "and a late RIGHT echo keeps it"
            );
        });
        // Ada's client draws him left-handed.
        crate::game::native_entity_refs::tests::with_client_game(|game| {
            let (client, _server) = Pipe::pair();
            game.connect_local(client, "Ada").unwrap();
            let remote = game.remote.as_mut().unwrap();
            remote.logged_in = true;
            remote.entity_id = viewer + 1;
            let kind = remote
                .builtin
                .get("minecraft:entity_type")
                .unwrap()
                .id("minecraft:player")
                .unwrap();
            game.player = Some(
                horizon_client::motion::PlayerMotion::new(
                    game.motion,
                    horizon_core::geometry::Vec3::ZERO,
                )
                .unwrap(),
            );
            game.handle_packet(C::AddEntity(AddEntity {
                id: viewer,
                uuid: 2,
                kind,
                position: [0.5, 80.0, 0.5],
                velocity: [0.0; 3],
                pitch: 0,
                yaw: 0,
                head_yaw: 0,
                data: 0,
            }))
            .unwrap();
            for packet in seen
                .into_iter()
                .filter(|p| matches!(p, C::SetEntityData(_)))
            {
                game.handle_packet(packet).unwrap();
            }
            let him = game.mobs.iter().find(|m| m.id == viewer as u32).unwrap();
            assert!(him.main_arm_left(), "the other player is drawn left-handed");
        });
    }
}
