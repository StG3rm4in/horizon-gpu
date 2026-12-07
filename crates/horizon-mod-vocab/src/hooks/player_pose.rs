//! The `player_pose` hook declaration (see `hooks/mod.rs`).

pub trait Hooks {
    /// A player's free pose was chosen by `Player.updatePlayerPose`. The server
    /// asks for each player, including the integrated owner, and the client
    /// asks for its own prediction. `player` is the UUID. `is_local_player`
    /// is true on the predicting client and false on the server.
    ///
    /// `pose` is vanilla's choice after collision fallback, or the current
    /// pose if vanilla would keep it. `forced` starts as `None`. An answer of
    /// `Standing`, `Crouching` or `Swimming` replaces that choice. Other
    /// answers keep vanilla's choice. If the forced pose does not fit, the
    /// player crouches if that fits, and takes `Swimming` otherwise.
    /// `Swimming` is always applied and makes a player on land crawl.
    ///
    /// Sleeping players, passengers, spectators, gliding players and
    /// players in a Riptide spin skip the hook. The two sides ask independently.
    #[hook(
        side = "both",
        contract = "collect",
        out = "forced",
        context = "loop",
        neoforge = "none (vanilla Player.updatePlayerPose)",
        target = "horizon_client_lib::pose::native_player_pose"
    )]
    fn player_pose();
}
