//! The `player_sprint_start` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A server player's client asks to start sprinting (`START_SPRINTING`:
    /// the sprint key or a double tap forward) and the server's player is not
    /// sprinting yet. Heard before the server takes it, in vanilla's
    /// `handlePlayerCommand` place. Set `cancel` to refuse it: the server's
    /// player stays not sprinting (no sprint speed modifier, no sprint
    /// exhaustion, no sprint-attack knockback, no sprint bit for the players
    /// who see them), and the player's own client is sent its flags and its
    /// movement speed again, so it drops the sprint it started. A client that
    /// holds the sprint key starts it again on its own and does not ask the
    /// server again until it lets go (vanilla's `LocalPlayer`): movement is
    /// the client's, and the server only owns the flag and what follows from
    /// it. To end a sprint that is already running, use
    /// `PlayerRef::stop_sprinting`. A player a mod forbade to sprint
    /// (`PlayerRef::set_sprint_forbidden`) is refused by the server itself,
    /// and this hook is not heard for it.
    ///
    /// When the start is taken, `player_sprint` is heard after it as before.
    /// A refused start is not reported to `player_sprint`. The player's state
    /// is swapped in (`host.players().acting_player()`, `PlayerRef::tell`).
    /// The player's later packets wait behind the ruling and go on in the
    /// same tick. With no listener the start is taken in place with no extra
    /// work: nothing is held. Once for each start, on a server.
    #[notes = r#"## Player sprint start

- **`player_sprint_start(host, event)`**: Paper's `PlayerToggleSprintEvent` for a start only, fired from `ServerGamePacketListenerImpl.handlePlayerCommand`'s `START_SPRINTING` before `setSprinting(true)`. Cancelling leaves the server's player not sprinting and resends the client its own flags and movement speed. Stopping is never refused; `PlayerRef::stop_sprinting` ends a running sprint."#]
    #[hook(
        side = "server",
        contract = "cancel",
        out = "cancel",
        neoforge = "none (NeoForge has no sprint event; Bukkit's PlayerToggleSprintEvent, for a start)",
        cancellable = true
    )]
    fn player_sprint_start();
}
