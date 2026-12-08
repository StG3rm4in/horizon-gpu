//! `player_sprint_start` and `PlayerRef::stop_sprinting`: the server's half of a sprint a mod
//! refuses or ends. Movement stays the client's; the server owns the flag, its speed modifier and
//! what follows from them (exhaustion, sprint-attack knockback, the sprint bit others see).
use super::*;

/// Entity.DATA_SHARED_FLAGS_ID's sprinting bit (`Entity.FLAG_SPRINTING`).
const SPRINT_BIT: i8 = 0x08;

impl Hub {
    /// The game's ruling on guest `conn`'s held start ([`HostEvent::SprintStart`]). Taken, it is
    /// handlePlayerCommand's `setSprinting(true)`. Refused, the server's player stays not
    /// sprinting, and the client, which started its sprint before it asked, is sent its own
    /// flags and its movement speed again, both without the sprint: it drops the sprint and its
    /// modifier as a server's `setSprinting(false)` would make it. The client still believes it
    /// sprints until it says otherwise (`client_sprinting`), so the anticheat's prediction keeps
    /// allowing the speed it may run at. True when the start was taken and changed the flag.
    /// A guest whose sprint a mod forbade meanwhile (`PlayerRef::set_sprint_forbidden`, from
    /// the hook itself) is refused whatever the ruling, and nothing is done for one a listener
    /// disconnected meanwhile.
    pub fn resolve_sprint_start(&mut self, conn: u32, accepted: bool) -> bool {
        let Some(i) = self.guests.connection_index(conn) else {
            return false;
        };
        if self.guests[i].disconnect_pending || self.guests[i].leaving {
            return false;
        }
        if accepted && self.guests[i].sprint_limit.is_none() {
            let changed = !self.guests[i].sprinting;
            self.set_sprinting(i, true);
            return changed;
        }
        self.guests.update(i, refuse_start);
        false
    }

    /// `ServerPlayer.setSprinting(false)` on guest `conn` outside its turn: the flag cleared,
    /// the speed modifier removed, and both sent to the player and its trackers with the next
    /// sync. What the client last said (`client_sprinting`) stays, as after a hit's knockback.
    /// False when the guest is not here or is not sprinting.
    pub fn stop_sprinting(&mut self, conn: u32) -> bool {
        self.update_guest(conn, |g| {
            if !g.sprinting {
                return false;
            }
            g.sprinting = false;
            resend_without_sprint(g);
            true
        })
        .unwrap_or(false)
    }

    /// The record of the acting guest `conn`, whose body (swapped out of the record) the game
    /// stopped (`PlayerMotion::set_sprinting`): the record's flag is cleared too, so the stop
    /// holds whether a turn's end or a view's carries the body back, and its own flags are sent
    /// again with the next sync, even to a client that never heard the start.
    pub fn stop_acting_sprint(&mut self, conn: u32) {
        self.update_guest(conn, |g| {
            g.sprinting = false;
            g.sent_shared |= SPRINT_BIT;
        });
    }
}

/// A start refused: the server's player stays not sprinting, and the client, which started before
/// it asked, is sent its flags and movement speed without the sprint.
pub(super) fn refuse_start(g: &mut Guest) {
    g.client_sprinting = true;
    resend_without_sprint(g);
}

/// Marks guest `g`'s own shared flags and movement speed for the next sync, the server's sprint
/// off in both. The sprint bit marked as sent makes the flags differ from what is sent next;
/// the modifier added and removed again marks the movement speed dirty with its modifiers as
/// they are, the sprint's not among them.
fn resend_without_sprint(g: &mut Guest) {
    g.sent_shared |= SPRINT_BIT;
    if let Some(m) = g.motion.as_mut() {
        let _ = m.set_sprint_modifier(true);
        let _ = m.set_sprint_modifier(false);
    }
}
