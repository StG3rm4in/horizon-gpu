//! Clientbound play: the main arm a server mod forces on the receiving player
//! (`PlayerRef::set_main_arm_override`), or none. Sent to a Horizon client only when a force is
//! set, changed or lifted. The arm in effect still reaches every client as
//! `Avatar.DATA_PLAYER_MAIN_HAND`; without a force a client draws its own player with its option,
//! as vanilla's `LocalPlayer.getMainArm` does.
use crate::{
    Error, Result,
    packets::{configuration::CustomPayload, play::Clientbound},
};

pub const CHANNEL: &str = "horizon:main_arm";

/// `forced`: `Some(true)` for a forced LEFT arm, `Some(false)` for RIGHT, `None` when the
/// player's option decides again.
pub fn packet(forced: Option<bool>) -> Clientbound {
    let byte = match forced {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    };
    Clientbound::CustomPayload(CustomPayload {
        channel: CHANNEL.into(),
        data: vec![byte],
    })
}

pub fn decode(data: &[u8]) -> Result<Option<bool>> {
    match data {
        [0] => Ok(None),
        [1] => Ok(Some(true)),
        [2] => Ok(Some(false)),
        _ => Err(Error::new("invalid main arm force")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buf::Reader;

    #[test]
    fn a_main_arm_force_round_trips_in_play() {
        for forced in [None, Some(true), Some(false)] {
            let bytes = packet(forced).encode();
            let mut reader = Reader::new(&bytes);
            let id = reader.varint().unwrap();
            let Clientbound::CustomPayload(payload) =
                Clientbound::decode(id, reader.rest()).unwrap()
            else {
                panic!("expected a custom payload");
            };
            assert_eq!(payload.channel, CHANNEL);
            assert_eq!(decode(&payload.data).unwrap(), forced);
        }
        let invalid: [&[u8]; 4] = [&[], &[3], &[0, 0], &[255]];
        for data in invalid {
            assert!(decode(data).is_err(), "{data:?}");
        }
    }
}
