//! Engine payloads only Horizon clients read (`Hub::send_to_tracking_horizon`) reach the placed
//! guests on a Horizon client that track the entity, and nobody else.
use super::*;
use horizon_protocol::{
    entity_animation::{self, CHANNEL, Trigger},
    packets::configuration::CustomPayload,
};

/// The entity animation triggers the guest was sent, in order.
fn triggers(rx: &std::sync::mpsc::Receiver<crate::lan::Out>) -> Vec<Trigger> {
    let mut sent = Vec::new();
    while let Ok(out) = rx.try_recv() {
        let crate::lan::Out::Packet(body) = out else {
            continue;
        };
        let mut r = horizon_protocol::buf::Reader::new(&body);
        let pid = r.varint().unwrap();
        if let Ok(C::CustomPayload(p)) = C::decode(pid, r.rest())
            && p.channel == CHANNEL
        {
            sent.push(entity_animation::decode(&p.data).unwrap());
        }
    }
    sent
}

fn attack(entity: i32) -> C {
    C::CustomPayload(CustomPayload {
        channel: CHANNEL.into(),
        data: entity_animation::encode(&Trigger {
            entity,
            animation: "test:attack".into(),
        })
        .unwrap(),
    })
}

/// Tracking alone sends nothing on the channel; a trigger reaches the guest tracking the entity
/// only once it is on a Horizon client, and never for an entity it does not track or while it
/// is in another level.
#[test]
fn a_horizon_payload_reaches_only_horizon_clients_tracking_the_entity() {
    let mut sync = SyncData::empty();
    sync.builtin.registries.insert(
        "minecraft:entity_type".into(),
        horizon_protocol::registry::Ids::from_names(vec!["minecraft:mooshroom".into()]),
    );
    let (mut hub, rx) = hub_with_sync(sync);
    hub.guests.update(0, |g| g.sent_chunks.insert((0, 0)));
    let entities = [EntityState {
        id: 37,
        uuid: 37,
        kind: "minecraft:mooshroom".into(),
        position: [0.5, 64.0, 0.5],
        ..EntityState::default()
    }];
    let mut world = World::new(horizon_world::registry::BlockStateId(0), 0);
    let border = crate::worldborder::WorldBorder::default();
    let mut next_entity = 38;
    let mut ctx = TickCtx {
        sea_level: 63,
        world: &mut world,
        entities: &entities,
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
    hub.track_entities(&mut ctx);
    assert!(hub.guests[0].tracker.is_tracking(37));
    assert!(!hub.guests[0].tracker.is_tracking(38));
    assert!(triggers(&rx).is_empty(), "tracking sends no trigger");

    // The guest is on a vanilla client.
    hub.send_to_tracking_horizon(37, &attack(37));
    assert!(triggers(&rx).is_empty(), "a vanilla client gets nothing");

    hub.guests.update(0, |g| g.brand = "horizon".into());
    hub.send_to_tracking_horizon(37, &attack(37));
    assert_eq!(
        triggers(&rx),
        [Trigger {
            entity: 37,
            animation: "test:attack".into(),
        }],
        "once, to the Horizon client tracking it"
    );
    hub.send_to_tracking_horizon(38, &attack(38));
    assert!(triggers(&rx).is_empty(), "an entity it does not track");

    hub.guests
        .update(0, |g| g.dimension = "minecraft:the_nether".into());
    hub.send_to_tracking_horizon(37, &attack(37));
    assert!(triggers(&rx).is_empty(), "a guest in another level");
}
