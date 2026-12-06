//! Clientbound replacement of an open mod menu's container slot positions.
use crate::{
    Error, Result,
    buf::{Reader, Writer},
};

/// The play payload channel.
pub const CHANNEL: &str = "horizon:menu_slots";

/// Slots have signed short indices in the container click protocol.
pub const MAX_SLOTS: usize = i16::MAX as usize;

/// Positions relative to the open menu's origin.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    /// Window whose positions are being replaced.
    pub window: i32,
    /// Container positions in menu order. None and omitted entries hide slots.
    pub slots: Vec<Option<[f32; 2]>>,
}

/// Encode a validated layout, with little-endian coordinates.
pub fn encode(window: i32, slots: &[Option<[f32; 2]>]) -> Vec<u8> {
    let mut w = Writer::new();
    w.varint(window);
    w.varint(slots.len() as i32);
    for slot in slots {
        w.bool(slot.is_some());
        for coord in slot.iter().flatten() {
            w.data.extend_from_slice(&coord.to_le_bytes());
        }
    }
    w.data
}

/// Decode a bounded layout, rejecting invalid coordinates and trailing data.
pub fn decode(bytes: &[u8]) -> Result<Message> {
    let mut r = Reader::new(bytes);
    let window = r.varint()?;
    let count = r.count(MAX_SLOTS)?;
    if count > r.remaining() {
        return Err(Error::new("menu slots: truncated layout"));
    }
    let mut slots = Vec::with_capacity(count);
    for _ in 0..count {
        slots.push(match r.u8()? {
            0 => None,
            1 => {
                let x = f32::from_bits((r.i32()? as u32).swap_bytes());
                let y = f32::from_bits((r.i32()? as u32).swap_bytes());
                if !x.is_finite() || !y.is_finite() {
                    return Err(Error::new("menu slots: non-finite position"));
                }
                Some([x, y])
            }
            _ => return Err(Error::new("menu slots: invalid presence byte")),
        });
    }
    if r.remaining() != 0 {
        return Err(Error::new("menu slots: trailing bytes"));
    }
    Ok(Message { window, slots })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_slots_round_trip_and_reject_malformed_payloads() {
        let slots = vec![Some([8.25, -2.0]), None];
        let bytes = encode(4, &slots);
        assert_eq!(decode(&bytes).unwrap(), Message { window: 4, slots });
        assert!(decode(&bytes[..bytes.len() - 2]).is_err());
        assert!(decode(&[4, 1, 2]).is_err());
        assert!(decode(&[4, 0, 0]).is_err());
        assert!(decode(&encode(4, &[Some([f32::NAN, 0.0])])).is_err());
    }
}
