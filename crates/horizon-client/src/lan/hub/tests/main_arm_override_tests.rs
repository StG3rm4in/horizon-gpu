//! A mod's forced main arm (`Hub::set_main_arm_override`): `Player.getMainArm` answers the forced
//! arm in place of the client's option, and it travels as the same `Avatar.DATA_PLAYER_MAIN_HAND`
//! entry (index 15, `HumanoidArm`) the option does, to the player and to their trackers. A Horizon
//! client is also told on `horizon:main_arm` whether a force holds.
use super::*;
use horizon_protocol::{main_arm, packets::configuration::ClientInformation};

const HUMANOID_ARM: i32 = 42;
type Rx = std::sync::mpsc::Receiver<crate::lan::Out>;

/// Every packet the receiver got, in order.
fn packets(rx: &Rx) -> Vec<C> {
    let mut all = Vec::new();
    while let Ok(out) = rx.try_recv() {
        let bodies = match out {
            crate::lan::Out::Packet(body) => vec![body],
            crate::lan::Out::Packets(bodies) => bodies,
            crate::lan::Out::Disconnect(_) => Vec::new(),
        };
        for body in bodies {
            let mut r = horizon_protocol::buf::Reader::new(&body);
            let id = r.varint().unwrap();
            if let Ok(packet) = C::decode(id, r.rest()) {
                all.push(packet);
            }
        }
    }
    all
}

/// What the receiver got: the index-15 values about Bob (entity 1), and the `horizon:main_arm`
/// forces, each in order.
fn drain(rx: &Rx) -> (Vec<Value>, Vec<Option<bool>>) {
    let (mut arms, mut forces) = (Vec::new(), Vec::new());
    for packet in packets(rx) {
        match packet {
            C::SetEntityData(p) if p.id == 1 => {
                arms.extend(
                    p.values
                        .into_iter()
                        .filter_map(|(index, serializer, value)| {
                            (index == 15 && serializer == HUMANOID_ARM).then_some(value)
                        }),
                );
            }
            C::CustomPayload(p) if p.channel == main_arm::CHANNEL => {
                forces.push(main_arm::decode(&p.data).unwrap());
            }
            _ => {}
        }
    }
    (arms, forces)
}

/// The index-15 values sent to the receiver about Bob (entity 1).
fn bob_arm(rx: &Rx) -> Vec<Value> {
    drain(rx).0
}

/// The `horizon:main_arm` forces the receiver got.
fn forces(rx: &Rx) -> Vec<Option<bool>> {
    drain(rx).1
}

fn with_ctx<T>(f: impl FnOnce(&mut TickCtx) -> T) -> T {
    let mut world = World::new(horizon_world::registry::BlockStateId(0), 0);
    let mut next_entity = 3;
    let border = crate::worldborder::WorldBorder::default();
    let mut ctx = TickCtx {
        sea_level: 63,
        world: &mut world,
        entities: &[],
        next_entity: &mut next_entity,
        spawn: [0.5, 64.0, 0.5],
        spawn_angle: [0.0; 2],
        spawn_dimension: "minecraft:overworld",
        difficulty: 2,
        difficulty_locked: false,
        clock_rate: 1.0,
        tick_rate: 20.0,
        tick_frozen: false,
        tick_steps: Default::default(),
        collision: None,
        border: &border,
        streaming: None,
    };
    f(&mut ctx)
}

/// Bob (`hub_with_a_guest`), and Ada (entity 2) who watches him; Ada's receiver.
fn bob_watched_by_ada() -> (Hub, Rx, Rx) {
    let (mut hub, own) = hub_with_a_guest();
    hub.guests.update(0, |g| {
        g.sent_chunks.insert((0, 0));
    });
    let (tx, watching) = std::sync::mpsc::channel();
    let mut ada = Guest::new(
        crate::lan::Joined {
            conn: 2,
            uuid: 2,
            name: "Ada".into(),
            properties: Vec::new(),
            info: ClientInformation::new(8),
            brand: "vanilla".into(),
            sender: crate::lan::PlayerSender::new(tx, Arc::default()),
            latency: Arc::new(std::sync::atomic::AtomicI32::new(0)),
            address: "127.0.0.1:25566".parse().unwrap(),
            expected: false,
        },
        2,
        [0.5, 64.0, 0.5],
        8,
    );
    ada.placed = true;
    ada.dimension = "minecraft:overworld".into();
    ada.sent_chunks.insert((0, 0));
    hub.guests.push(ada);
    hub.entity_types.insert("minecraft:player".into(), 1);
    (hub, own, watching)
}

/// Bob plays on a Horizon client, which is told of the forces.
fn on_horizon(hub: &mut Hub) {
    hub.guests.update(0, |g| g.brand = "horizon".into());
}

/// One sync of Bob's own data and one tracking pass: (what Bob got, what Ada got).
fn round(hub: &mut Hub, own: &Rx, watching: &Rx) -> (Vec<Value>, Vec<Value>) {
    hub.sync_player_state(0);
    let mine = bob_arm(own);
    with_ctx(|ctx| hub.track_entities(ctx));
    (mine, bob_arm(watching))
}

fn client_information(hub: &mut Hub, main_hand: i32) {
    let mut world = World::new(horizon_world::registry::BlockStateId(0), 0);
    let info = ClientInformation {
        main_hand,
        ..ClientInformation::new(8)
    };
    tick_packet(hub, &mut world, S::ClientInformation(info));
}

#[test]
fn a_forced_arm_reaches_the_players_own_client_and_its_trackers() {
    let (mut hub, own, watching) = bob_watched_by_ada();
    on_horizon(&mut hub);
    assert_eq!(
        round(&mut hub, &own, &watching),
        (vec![], vec![]),
        "RIGHT is the default"
    );
    assert!(hub.set_main_arm_override(1, 1, Some(0)));
    assert_eq!(forces(&own), [Some(true)], "his client is told at once");
    assert!(forces(&watching).is_empty(), "only his");
    assert_eq!(hub.main_arm(1, 1), Some(0), "the forced arm is in effect");
    assert_eq!(hub.guests[0].info.main_hand, 1, "the option is kept");
    assert_eq!(
        round(&mut hub, &own, &watching),
        (vec![Value::Id(0)], vec![Value::Id(0)]),
        "the player's own client and the tracker both get LEFT"
    );
    assert_eq!(
        round(&mut hub, &own, &watching),
        (vec![], vec![]),
        "only on a change"
    );
    assert!(
        hub.set_main_arm_override(1, 1, Some(0)),
        "forcing the same arm again"
    );
    assert!(forces(&own).is_empty(), "nothing new to tell");
    assert_eq!(round(&mut hub, &own, &watching), (vec![], vec![]));
}

/// A vanilla client is not sent `horizon:main_arm`: it draws its own player with its option, as
/// vanilla's `LocalPlayer.getMainArm` does, and the others see the force.
#[test]
fn a_vanilla_client_gets_only_the_entity_data() {
    let (mut hub, own, watching) = bob_watched_by_ada();
    assert!(hub.set_main_arm_override(1, 1, Some(0)));
    assert!(forces(&own).is_empty());
    assert_eq!(
        round(&mut hub, &own, &watching),
        (vec![Value::Id(0)], vec![Value::Id(0)])
    );
}

#[test]
fn a_forced_arm_is_sent_again_after_a_respawn() {
    let (mut hub, own) = hub_with_a_guest();
    assert!(
        hub.set_main_arm_override(1, 1, Some(7)),
        "any id other than 1 is LEFT"
    );
    hub.sync_player_state(0);
    assert_eq!(bob_arm(&own), [Value::Id(0)]);
    with_ctx(|ctx| hub.respawn(0, [0.5, 64.0, 0.5], Some([0.0; 2]), ctx));
    assert_eq!(
        hub.guests[0].main_arm_override,
        Some(0),
        "the force outlives the death"
    );
    hub.sync_player_state(0);
    assert_eq!(
        bob_arm(&own),
        [Value::Id(0)],
        "the new player's data carries the forced arm again"
    );
    hub.sync_player_state(0);
    assert_eq!(bob_arm(&own), []);
}

/// A force a mod sets as the player respawns (`player_clone`, before `Hub::respawn`) is not
/// lost to the respawn's reset of the arm sent: a left-handed player forced RIGHT is sent RIGHT
/// after it, and his Horizon client was told at once.
#[test]
fn a_force_set_in_player_clone_is_sent_after_the_respawn() {
    let (mut hub, own) = hub_with_a_guest();
    on_horizon(&mut hub);
    hub.guests.update(0, |g| g.info.main_hand = 0);
    hub.sync_player_state(0);
    assert_eq!(bob_arm(&own), [Value::Id(0)], "his option, LEFT");
    // player_clone: the mod forces RIGHT, then the player respawns.
    assert!(hub.set_main_arm_override(1, 1, Some(1)));
    assert_eq!(forces(&own), [Some(false)]);
    with_ctx(|ctx| hub.respawn(0, [0.5, 64.0, 0.5], Some([0.0; 2]), ctx));
    hub.sync_player_state(0);
    assert_eq!(
        bob_arm(&own),
        [Value::Id(1)],
        "the pending RIGHT is still sent"
    );
    hub.sync_player_state(0);
    assert_eq!(bob_arm(&own), []);
}

/// Under a force, a new option is remembered but changes nothing in effect: nothing is sent,
/// to the player or to the trackers, and the Horizon client keeps drawing the force it was told.
#[test]
fn client_information_during_a_force_changes_the_option_not_the_arm() {
    let (mut hub, own, watching) = bob_watched_by_ada();
    on_horizon(&mut hub);
    assert!(hub.set_main_arm_override(1, 1, Some(0)));
    assert_eq!(forces(&own), [Some(true)]);
    assert_eq!(
        round(&mut hub, &own, &watching),
        (vec![Value::Id(0)], vec![Value::Id(0)])
    );
    for option in [0, 1, 1] {
        client_information(&mut hub, option);
        assert_eq!(
            hub.guests[0].info.main_hand, option,
            "the option is remembered"
        );
        assert_eq!(
            hub.main_arm(1, 1),
            Some(0),
            "the forced arm stays in effect"
        );
        let sent = packets(&own);
        assert!(
            !sent
                .iter()
                .any(|p| matches!(p, C::CustomPayload(p) if p.channel == main_arm::CHANNEL)),
            "no new force"
        );
        assert_eq!(round(&mut hub, &own, &watching), (vec![], vec![]));
    }
}

#[test]
fn lifting_the_force_goes_back_to_the_clients_option() {
    let (mut hub, own, watching) = bob_watched_by_ada();
    on_horizon(&mut hub);
    hub.guests.update(0, |g| g.info.main_hand = 0);
    assert_eq!(
        round(&mut hub, &own, &watching),
        (vec![Value::Id(0)], vec![Value::Id(0)])
    );
    assert!(hub.set_main_arm_override(1, 1, Some(1)));
    assert_eq!(forces(&own), [Some(false)]);
    assert_eq!(
        round(&mut hub, &own, &watching),
        (vec![Value::Id(1)], vec![Value::Id(1)])
    );
    assert!(hub.set_main_arm_override(1, 1, None));
    assert_eq!(
        forces(&own),
        [None],
        "his client is told the option decides"
    );
    assert_eq!(hub.main_arm(1, 1), Some(0), "the option decides again");
    assert_eq!(
        round(&mut hub, &own, &watching),
        (vec![Value::Id(0)], vec![Value::Id(0)]),
        "everyone is back to the option's LEFT"
    );
    assert!(hub.set_main_arm_override(1, 1, None), "lifting twice");
    assert!(forces(&own).is_empty());
    assert_eq!(round(&mut hub, &own, &watching), (vec![], vec![]));
}

/// A force set before the player's Login would be dropped by the client with the Login: it is
/// told right after the Login instead.
#[test]
fn a_force_set_before_the_login_is_told_after_it() {
    let (mut hub, own) = hub_with_a_guest();
    on_horizon(&mut hub);
    hub.guests.update(0, |g| g.placed = false);
    assert!(hub.set_main_arm_override(1, 1, Some(0)));
    assert!(forces(&own).is_empty(), "not before the Login");
    with_ctx(|ctx| hub.place_new_player(1, ctx));
    let sent = packets(&own);
    let login = sent.iter().position(|p| matches!(p, C::Login(_)));
    let force = sent.iter().position(
        |p| matches!(p, C::CustomPayload(p) if p.channel == main_arm::CHANNEL && p.data == [1]),
    );
    assert!(login.is_some() && force.is_some(), "{login:?} {force:?}");
    assert!(login < force, "after the Login");
}

/// The no-mod path: the option alone decides, sent once per change, as before the override, and
/// no `horizon:main_arm` is sent.
#[test]
fn without_a_force_client_information_sends_the_option_as_before() {
    let (mut hub, own, watching) = bob_watched_by_ada();
    on_horizon(&mut hub);
    assert_eq!(hub.guests[0].main_arm_override, None);
    client_information(&mut hub, 0);
    assert_eq!(hub.main_arm(1, 1), Some(0));
    assert_eq!(
        round(&mut hub, &own, &watching),
        (vec![Value::Id(0)], vec![Value::Id(0)])
    );
    client_information(&mut hub, 0);
    assert_eq!(
        round(&mut hub, &own, &watching),
        (vec![], vec![]),
        "no resend without a force"
    );
    client_information(&mut hub, 1);
    assert!(forces(&own).is_empty(), "no force told");
    assert_eq!(
        round(&mut hub, &own, &watching),
        (vec![Value::Id(1)], vec![Value::Id(1)])
    );
}

/// The integrated server's own player is a guest over a memory connection: the force works the
/// same, and only a player with that exact identity can be forced.
#[test]
fn the_integrated_servers_own_player_is_forced_like_any_other() {
    let (mut hub, own) = hub_with_a_guest();
    on_horizon(&mut hub);
    hub.singleplayer_owner = Some(1);
    assert!(hub.set_main_arm_override(1, 1, Some(0)));
    hub.sync_player_state(0);
    assert_eq!(drain(&own), (vec![Value::Id(0)], vec![Some(true)]));
    assert!(!hub.set_main_arm_override(9, 1, Some(0)), "no such player");
    assert!(!hub.set_main_arm_override(1, 5, Some(1)), "a stale body");
    assert_eq!(hub.main_arm(9, 1), None);
    assert_eq!(
        hub.main_arm(1, 1),
        Some(0),
        "a refused call changed nothing"
    );
}
