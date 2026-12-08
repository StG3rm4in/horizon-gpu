//! `player_sprint_start`, `PlayerRef::stop_sprinting` and `PlayerRef::set_sprint_forbidden`: the
//! game's half of a sprint a server mod refuses, ends or forbids. The hub holds a start for the
//! ruling; a stop clears the server's sprint; a forbidden player's limit lives on its hub record.
use super::{Game, native_server::PlayerRead};
use mod_api::PlayerRef;

impl Game<'_> {
    /// The hub holds guest `conn`'s START_SPRINTING: the mods hear `player_sprint_start` with the
    /// guest's state swapped in and nothing of the hub borrowed, then the hub takes the start or
    /// refuses it. A start taken is heard by `player_sprint` as before. A start whose guest has
    /// gone is dropped.
    pub(in crate::game) fn lan_sprint_start(&mut self, conn: u32) {
        let Some((uuid, name)) = self
            .lan
            .as_ref()
            .and_then(|host| host.hub.guest(conn))
            .map(|g| (g.uuid, g.name.clone()))
        else {
            return;
        };
        let mut cancel = false;
        self.as_guest(conn, |game| {
            game.native_player_sprint_start(uuid, &name, &mut cancel);
        });
        let taken = self
            .lan
            .as_mut()
            .is_some_and(|host| host.hub.resolve_sprint_start(conn, !cancel));
        if taken {
            self.as_guest(conn, |game| game.native_player_sprint(uuid, &name, true));
        }
    }

    /// `ServerPlayer.setSprinting(false)` for a mod: the server's sprint flag cleared, the speed
    /// modifier removed, and both sent to the player and the players who see them with the next
    /// sync; the exhaustion and the sprint-attack knockback read the cleared flag. A guest outside
    /// its turn is stopped on its record. The player in place (a hook's own player, the
    /// single-player owner) is stopped on its body as a hit's knockback stops it, and a guest's
    /// record with it; their client is sent its flags even if it never heard the start. False on
    /// a client, for a stale or offline player, or one not sprinting.
    pub(super) fn player_stop_sprinting(&mut self, player: PlayerRef) -> bool {
        if !self.is_logical_server() {
            return false;
        }
        let conn = match self.player_handle_read(player) {
            None => return false,
            Some(PlayerRead::Guest(g)) => Some(g.conn),
            Some(PlayerRead::Acting { .. }) => None,
        };
        if let Some(conn) = conn {
            return self
                .lan
                .as_mut()
                .is_some_and(|host| host.hub.stop_sprinting(conn));
        }
        let Some(body) = self.player.as_mut().filter(|body| body.sprinting) else {
            return false;
        };
        let _ = body.set_sprinting(false);
        if let (Some(conn), Some(host)) = (self.lan_acting, self.lan.as_mut()) {
            host.hub.stop_acting_sprint(conn);
        }
        true
    }

    /// `PlayerRef::set_sprint_forbidden`: the hub's sprint limit set on the guest's record (a
    /// guest in its turn too), and a running sprint stopped as `stop_sprinting` does. The
    /// single-player owner is never forbidden: its client is the server. False on a client, for a
    /// stale or offline player, or when the state is already as asked.
    pub(super) fn player_set_sprint_forbidden(
        &mut self,
        player: PlayerRef,
        forbidden: bool,
    ) -> bool {
        let Some(conn) = self.sprint_limit_conn(player) else {
            return false;
        };
        let changed = self
            .lan
            .as_mut()
            .is_some_and(|host| host.hub.set_sprint_forbidden(conn, forbidden));
        if changed && forbidden {
            self.player_stop_sprinting(player);
        }
        changed
    }

    /// `PlayerRef::sprint_forbidden`: Some(false) for the single-player owner, None on a client
    /// and for a stale or offline player.
    pub(super) fn player_sprint_forbidden(&self, player: PlayerRef) -> Option<bool> {
        if !self.is_logical_server() {
            return None;
        }
        match self.player_handle_read(player)? {
            PlayerRead::Guest(g) => Some(g.sprint_limit.is_some()),
            PlayerRead::Acting { .. } => match self.lan_acting {
                Some(conn) => self.lan.as_ref()?.hub.sprint_forbidden(conn),
                None => Some(false),
            },
        }
    }

    /// The connection whose record holds `player`'s sprint limit: a guest's, or the acting
    /// guest's. None on a client, for a stale or offline player, and for the single-player owner.
    fn sprint_limit_conn(&self, player: PlayerRef) -> Option<u32> {
        if !self.is_logical_server() {
            return None;
        }
        match self.player_handle_read(player)? {
            PlayerRead::Guest(g) => Some(g.conn),
            PlayerRead::Acting { .. } => self.lan_acting,
        }
    }
}
