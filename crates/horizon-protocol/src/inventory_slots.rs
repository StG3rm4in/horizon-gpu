//! Inventory slots: the slots mods add to the survival inventory menu (window 0) after vanilla's
//! 46 (`Registrar::inventory_slot`). Both peers must hold the same list before the first
//! `ContainerSetContent` of window 0, so they agree on it in configuration.
//!
//! **Contract** (configuration, both directions): a Horizon server whose mods add slots sends a
//! client whose `minecraft:brand` is Horizon's [`query`], its list of [`Entry`] in menu order (key,
//! accepted tag, stack size, shift-click choice). The client answers with [`answer`] and its own
//! list. Both use the slots when the two lists are the same ([`agreed`]) and vanilla's 46
//! otherwise: the client decides from the query, the server from the answer, so neither waits for
//! the other. A server whose mods add no slot sends nothing, a vanilla client is never asked, and
//! a client that answers nothing keeps vanilla's 46.
use crate::{
    Error, Result,
    buf::{Reader, Writer},
};

/// The custom payload channel.
pub const CHANNEL: &str = "horizon:inventory_slots";
/// The layout's revision: a list of another revision agrees on no slot.
pub const REVISION: u8 = 1;
/// The most slots the mods may add together (`InventorySlot::MAX_SLOTS` on the mods' side).
pub const MAX_SLOTS: usize = 64;
/// The longest key or tag, in UTF-16 units.
pub const MAX_ID: usize = 256;

const QUERY: u8 = 0;
const ANSWER: u8 = 1;

/// One slot of the contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Its namespaced key (`bodyhealth:clothing/head`).
    pub key: String,
    /// The item tag it takes, without `#`; None takes every item.
    pub accepts: Option<String>,
    /// The most items it holds, 1 to 99.
    pub max_stack: u8,
    /// Whether a shift-click from the inventory or the hotbar tries it first.
    pub quick_move: bool,
}

fn write(kind: u8, entries: &[Entry]) -> Vec<u8> {
    let mut w = Writer::new();
    w.u8(kind);
    w.u8(REVISION);
    w.varint(entries.len() as i32);
    for entry in entries {
        w.string(&entry.key);
        w.bool(entry.accepts.is_some());
        if let Some(tag) = &entry.accepts {
            w.string(tag);
        }
        w.u8(entry.max_stack);
        w.bool(entry.quick_move);
    }
    w.data
}

/// A list of `kind`: Ok(None) for another revision's, which agrees on no slot.
fn read(kind: u8, data: &[u8]) -> Result<Option<Vec<Entry>>> {
    let mut r = Reader::new(data);
    if r.u8()? != kind {
        return Err(Error::new("inventory slots: not the expected message"));
    }
    if r.u8()? != REVISION {
        return Ok(None);
    }
    let count =
        usize::try_from(r.varint()?).map_err(|_| Error::new("inventory slots: negative count"))?;
    if count > MAX_SLOTS {
        return Err(Error::new("inventory slots: too many slots"));
    }
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let key = r.string(MAX_ID)?;
        let accepts = if r.bool()? {
            Some(r.string(MAX_ID)?)
        } else {
            None
        };
        let max_stack = r.u8()?;
        if !(1..=99).contains(&max_stack) {
            return Err(Error::new("inventory slots: stack size out of range"));
        }
        let quick_move = r.bool()?;
        entries.push(Entry {
            key,
            accepts,
            max_stack,
            quick_move,
        });
    }
    if r.remaining() > 0 {
        return Err(Error::new("inventory slots: trailing bytes"));
    }
    Ok(Some(entries))
}

/// The server's query, configuration clientbound: its slots.
pub fn query(entries: &[Entry]) -> Vec<u8> {
    write(QUERY, entries)
}

/// A server's query: its slots, None for another revision's list.
pub fn read_query(data: &[u8]) -> Result<Option<Vec<Entry>>> {
    read(QUERY, data)
}

/// The client's answer, configuration serverbound: its own slots.
pub fn answer(entries: &[Entry]) -> Vec<u8> {
    write(ANSWER, entries)
}

/// A client's answer: its slots, None for another revision's list.
pub fn read_answer(data: &[u8]) -> Result<Option<Vec<Entry>>> {
    read(ANSWER, data)
}

/// How many slots two peers whose lists are `ours` and `theirs` use: all of them when the lists
/// are the same, else none (vanilla's 46).
pub fn agreed(ours: &[Entry], theirs: Option<&[Entry]>) -> u16 {
    match theirs {
        Some(theirs) if theirs == ours && ours.len() <= MAX_SLOTS => ours.len() as u16,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clothing() -> Vec<Entry> {
        ["head", "chest"]
            .map(|part| Entry {
                key: format!("test:clothing/{part}"),
                accepts: Some(format!("test:clothing/{part}")),
                max_stack: 1,
                quick_move: true,
            })
            .to_vec()
    }

    #[test]
    fn a_list_round_trips_both_ways() {
        let entries = clothing();
        assert_eq!(read_query(&query(&entries)).unwrap(), Some(entries.clone()));
        assert_eq!(
            read_answer(&answer(&entries)).unwrap(),
            Some(entries.clone())
        );
        let any = vec![Entry {
            key: "test:any".into(),
            accepts: None,
            max_stack: 64,
            quick_move: false,
        }];
        assert_eq!(read_query(&query(&any)).unwrap(), Some(any));
        assert_eq!(read_query(&query(&[])).unwrap(), Some(Vec::new()));
        // A query is no answer, nor the reverse.
        assert!(read_answer(&query(&entries)).is_err());
        assert!(read_query(&answer(&entries)).is_err());
    }

    #[test]
    fn only_the_same_list_agrees() {
        let ours = clothing();
        assert_eq!(agreed(&ours, Some(ours.as_slice())), 2);
        let mut other = ours.clone();
        other[1].max_stack = 2;
        assert_eq!(agreed(&ours, Some(other.as_slice())), 0);
        assert_eq!(agreed(&ours, Some(&ours[..1])), 0);
        assert_eq!(agreed(&ours, None), 0);
        let none: &[Entry] = &[];
        assert_eq!(agreed(none, Some(none)), 0);
    }

    #[test]
    fn another_revision_agrees_on_nothing_and_a_malformed_list_is_refused() {
        assert_eq!(read_query(&[QUERY, REVISION + 1, 9, 9]).unwrap(), None);
        let mut trailing = query(&clothing());
        trailing.push(0);
        assert!(read_query(&trailing).is_err(), "trailing bytes");
        assert!(read_query(&[]).is_err());
        let mut many = Writer::new();
        many.u8(QUERY);
        many.u8(REVISION);
        many.varint(MAX_SLOTS as i32 + 1);
        assert!(read_query(&many.data).is_err(), "too many");
        let empty = vec![Entry {
            key: "test:none".into(),
            accepts: None,
            max_stack: 0,
            quick_move: false,
        }];
        assert!(read_query(&query(&empty)).is_err(), "no room");
        let cut = query(&clothing());
        assert!(read_query(&cut[..cut.len() - 1]).is_err(), "cut");
    }
}
