//! Server-triggered entity animations (GeckoLib's `triggerAnim`): a Horizon server asks the
//! Horizon clients that track an entity to play one named animation on it once. Vanilla clients
//! are never sent it, and nothing is kept: a client that starts tracking the entity later is not
//! told.
//!
//! A payload is the entity's network id as a varint, then the animation's id as a
//! varint-prefixed UTF-8 string of at most [`MAX_ID_BYTES`] bytes, and nothing after it.
use crate::{
    Error, Result,
    buf::{Reader, Writer},
};

/// The custom payload channel, clientbound in play.
pub const CHANNEL: &str = "horizon:entity_animation";
/// The longest animation id, in UTF-8 bytes.
pub const MAX_ID_BYTES: usize = 256;

/// One trigger as it travels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trigger {
    /// The entity's network id.
    pub entity: i32,
    /// The animation's id (`test:attack`).
    pub animation: String,
}

/// A trigger's payload; an error for an id over [`MAX_ID_BYTES`] bytes.
pub fn encode(trigger: &Trigger) -> Result<Vec<u8>> {
    check_len(trigger.animation.len())?;
    let mut w = Writer::new();
    w.varint(trigger.entity);
    w.string(&trigger.animation);
    Ok(w.data)
}

/// A payload's trigger; an error for an id over [`MAX_ID_BYTES`] bytes, an id that is not UTF-8,
/// a cut payload or trailing bytes.
pub fn decode(data: &[u8]) -> Result<Trigger> {
    let mut r = Reader::new(data);
    let entity = r.varint()?;
    let len = r.count(MAX_ID_BYTES)?;
    let animation = std::str::from_utf8(r.bytes(len)?)
        .map_err(|_| Error::new("entity animation: id is not UTF-8"))?
        .to_owned();
    if r.remaining() > 0 {
        return Err(Error::new("entity animation: trailing bytes"));
    }
    Ok(Trigger { entity, animation })
}

fn check_len(len: usize) -> Result<()> {
    if len > MAX_ID_BYTES {
        return Err(Error::new(format!("entity animation: id of {len} bytes")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trigger(entity: i32, animation: &str) -> Trigger {
        Trigger {
            entity,
            animation: animation.to_owned(),
        }
    }

    /// The id as a varint, then the animation's length and bytes; it reads back as it was.
    #[test]
    fn a_trigger_is_the_entity_then_the_animation_and_reads_back() {
        let attack = trigger(300, "test:attack");
        let bytes = encode(&attack).unwrap();
        let mut expected = vec![0xAC, 0x02, 11];
        expected.extend_from_slice(b"test:attack");
        assert_eq!(bytes, expected);
        assert_eq!(decode(&bytes).unwrap(), attack);
        // A negative id takes five bytes and still reads back.
        let odd = trigger(-1, "");
        let bytes = encode(&odd).unwrap();
        assert_eq!(bytes, [0xFF, 0xFF, 0xFF, 0xFF, 0x0F, 0]);
        assert_eq!(decode(&bytes).unwrap(), odd);
    }

    /// An id of 256 bytes goes both ways; one of 257 is refused when written and when read.
    #[test]
    fn the_animation_id_is_at_most_256_bytes() {
        let longest = trigger(7, &"a".repeat(MAX_ID_BYTES));
        let bytes = encode(&longest).unwrap();
        assert_eq!(decode(&bytes).unwrap(), longest);
        assert!(encode(&trigger(7, &"a".repeat(MAX_ID_BYTES + 1))).is_err());
        // The same bytes written by hand: id 7, length 257 (0x81 0x02), 257 bytes.
        let mut long = vec![7, 0x81, 0x02];
        long.extend(std::iter::repeat_n(b'a', MAX_ID_BYTES + 1));
        assert!(decode(&long).is_err());
        // A multi-byte character counts its bytes, not one.
        let wide = trigger(7, &"é".repeat(MAX_ID_BYTES / 2 + 1));
        assert!(encode(&wide).is_err());
    }

    /// Every cut of a payload, trailing bytes, a negative length and an id that is not UTF-8 are
    /// refused without a panic.
    #[test]
    fn a_bad_payload_is_refused() {
        let bytes = encode(&trigger(300, "test:attack")).unwrap();
        for cut in 0..bytes.len() {
            assert!(decode(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        let mut long = bytes;
        long.push(0);
        assert!(decode(&long).is_err());
        // Length -1.
        assert!(decode(&[1, 0xFF, 0xFF, 0xFF, 0xFF, 0x0F]).is_err());
        assert!(decode(&[1, 2, 0xC3, 0x28]).is_err());
        // A varint of six bytes.
        assert!(decode(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x00, 0]).is_err());
    }

    /// The channel is an engine channel, which mods cannot claim.
    #[test]
    fn the_channel_is_reserved() {
        assert!(crate::packets::custom_payload::is_reserved_channel(CHANNEL));
    }
}
