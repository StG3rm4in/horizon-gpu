//! A saved player file (`players/data/<uuid>.dat`) read and written whole for native server mods,
//! for a player who is not online: the vanilla player compound `PlayerDataStorage` keeps. An
//! online player's is read as the save would write it now, for a mod that archives it.
use super::{Game, native_server::PlayerRead};
use horizon_client::{
    lan::playerdata,
    save::{read_dat, write_dat},
};
use horizon_core::nbt::{Compound, Tag};
use mod_api::{OfflinePlayerDataRefusal, PlayerRef};

impl Game<'_> {
    /// The compound a save would write to the player's file now: `playerdata::player_tag`, what
    /// the autosave and the logout save write, from the player's record in the hub. Writes
    /// nothing. None on a client or a remote world, for a stale handle, a player who is not
    /// online or a fake one, and for the acting player (a guest in their turn, the LAN host's
    /// own player), whose state is the game's, not a record's.
    pub(super) fn player_saved_data(&self, player: PlayerRef) -> Option<Compound> {
        if self.remote.is_some() {
            return None;
        }
        let PlayerRead::Guest(guest) = self.player_handle_read(player)? else {
            return None;
        };
        if !guest.participates_online() {
            return None;
        }
        match playerdata::player_tag(guest) {
            Tag::Compound(data) => Some(data),
            _ => None,
        }
    }

    /// Whether the player `uuid` is connected here: the host's own player or a guest.
    fn offline_player_online(&self, uuid: u128) -> bool {
        // The owner is not in the hub's guests, and `player` skips them while a guest is acting.
        self.level.player_uuid.map(playerdata::ints_uuid) == Some(uuid)
            || self.player(uuid).is_some()
            || self
                .lan
                .as_ref()
                .is_some_and(|host| host.hub.guests.iter().any(|g| g.uuid == uuid))
    }

    /// The player file of `uuid` as a compound, None for no file, a file that is not a compound,
    /// a client or a remote world.
    pub(super) fn offline_player_data(&self, uuid: u128) -> Option<Compound> {
        if self.remote.is_some() {
            return None;
        }
        match read_dat(&playerdata::path(&self.world_root, uuid))? {
            Tag::Compound(data) => Some(data),
            _ => None,
        }
    }

    /// Replaces the player file of `uuid` with `data`, refusing while the player is connected.
    pub(super) fn set_offline_player_data(
        &mut self,
        uuid: u128,
        data: Compound,
    ) -> Result<(), OfflinePlayerDataRefusal> {
        if self.remote.is_some() || self.lan.is_none() {
            return Err(OfflinePlayerDataRefusal::NoServer);
        }
        if self.offline_player_online(uuid) {
            return Err(OfflinePlayerDataRefusal::Online);
        }
        playerdata::directory(&self.world_root);
        let path = playerdata::path(&self.world_root, uuid);
        let written = write_dat(&path, Tag::Compound(data));
        if written.is_err() {
            // `write_dat` moves the old file to its backup before the new one goes in: a write
            // that failed in between must not leave the player with no file.
            let backup = path.with_extension("dat_old");
            if !path.exists() && backup.exists() {
                let _ = std::fs::rename(backup, &path);
            }
        }
        written.map_err(|_| OfflinePlayerDataRefusal::Write)
    }
}

#[cfg(test)]
mod tests {
    use super::super::native_entity_refs::tests::with_game;
    use super::super::native_guest_turn_tests::with_guests;
    use super::*;
    use horizon_client::items::ItemStack;
    use horizon_mod_runtime::attachments::{
        ATTACHMENTS_KEY, AttachmentCodec, AttachmentError, AttachmentType, Holder,
    };

    /// A file that is not there reads None; a refused write leaves no file behind, and a file
    /// written as the save does reads back whole, with its values as they were.
    #[test]
    #[ignore = "daily"]
    fn an_offline_player_file_is_read_whole_and_refused_without_a_server() {
        with_game(|game| {
            let dir = tempfile::tempdir().unwrap();
            game.world_root = dir.path().into();
            let mut data = Compound::new();
            data.insert("Score".into(), Tag::Int(7));
            assert_eq!(game.offline_player_data(42), None, "no file yet");
            assert_eq!(
                game.set_offline_player_data(42, data.clone()),
                Err(OfflinePlayerDataRefusal::NoServer),
                "no server open",
            );
            assert!(!playerdata::path(dir.path(), 42).exists());
            playerdata::directory(dir.path());
            write_dat(&playerdata::path(dir.path(), 42), Tag::Compound(data)).unwrap();
            let read = game.offline_player_data(42).unwrap();
            assert_eq!(read.get(&"Score".into()), Some(&Tag::Int(7)));
            assert_eq!(game.offline_player_data(43), None, "another UUID");
        });
    }

    /// A connected guest and the host's own player (while a guest is acting) are refused with
    /// `Online` and their files are untouched; another UUID is written and reads back, and a
    /// second write replaces it whole.
    #[test]
    #[ignore = "daily"]
    fn an_offline_player_file_is_refused_for_the_guest_and_the_owner_and_written_for_others() {
        use super::super::native_entity_refs::tests::bind_acting_guest;
        const OWNER: u128 = 11;
        const GUEST: u128 = 77;
        let score = |n| {
            let mut data = Compound::new();
            data.insert("Score".into(), Tag::Int(n));
            data
        };
        with_game(|game| {
            let dir = tempfile::tempdir().unwrap();
            game.world_root = dir.path().into();
            game.lan_acting = Some(5);
            game.lan_acting_entity = Some(30);
            game.lan_acting_uuid = Some(GUEST);
            game.lan_acting_name = Some("Guest".into());
            game.level.player_uuid = Some(playerdata::uuid_ints(OWNER));
            bind_acting_guest(game);
            for uuid in [OWNER, GUEST] {
                assert_eq!(
                    game.set_offline_player_data(uuid, score(1)),
                    Err(OfflinePlayerDataRefusal::Online),
                    "{uuid} is connected",
                );
                assert!(!playerdata::path(dir.path(), uuid).exists());
            }
            game.set_offline_player_data(42, score(1)).unwrap();
            game.set_offline_player_data(42, score(2)).unwrap();
            let read = game.offline_player_data(42).unwrap();
            assert_eq!(read.get(&"Score".into()), Some(&Tag::Int(2)));
        });
    }

    /// The codec of the test's attachments: an int in a compound.
    const CODEC: AttachmentCodec<i32> = AttachmentCodec {
        encode: |n| Ok(Compound::from([("n".into(), Tag::Int(*n))])),
        decode: |data| match data.get(&"n".into()) {
            Some(Tag::Int(n)) => Ok(*n),
            _ => Err(AttachmentError::Decode),
        },
    };
    /// An attachment a death respawn carries over.
    const KEPT: AttachmentType<i32> = AttachmentType {
        namespace: "saved_data",
        name: "kept",
        default: || 0,
        codec: Some(CODEC),
        copy_on_death: true,
        sync: false,
    };
    /// An attachment a death respawn loses.
    const LOST: AttachmentType<i32> = AttachmentType {
        namespace: "saved_data",
        name: "lost",
        default: || 0,
        codec: Some(CODEC),
        copy_on_death: false,
        sync: false,
    };

    /// Guest 12 of `with_guests` with a stack and both attachments, in a world at `dir`.
    fn equipped_guest(game: &mut Game<'_>, dir: &std::path::Path) {
        game.world_root = dir.into();
        let guests = &mut game.lan.as_mut().unwrap().hub.guests;
        guests.update(0, |g| {
            g.inventory[0] = Some(ItemStack::new("minecraft:diamond", 3));
        });
        let store = guests.attachments_mut(12).unwrap();
        KEPT.set(store, Holder::Level, 31).unwrap();
        LOST.set(store, Holder::Level, 17).unwrap();
    }

    /// The item and count in a guest's first inventory slot.
    fn first_slot(guest: &horizon_client::lan::guest::Guest) -> Option<(String, u32)> {
        guest.inventory[0]
            .as_ref()
            .map(|s| (s.item.to_string(), s.count))
    }

    /// An online player's saved data is the compound the save path writes to their file, both
    /// attachments in it (kept across death or not), and reading it writes no file.
    #[test]
    #[ignore = "daily"]
    fn saved_data_is_what_a_save_writes_with_every_attachment() {
        with_guests(|game| {
            let dir = tempfile::tempdir().unwrap();
            equipped_guest(game, dir.path());
            let player = game.player(12).unwrap();
            let data = game.player_saved_data(player).unwrap();
            assert!(
                !playerdata::path(dir.path(), 12).exists(),
                "a read writes nothing"
            );
            let guests = &game.lan.as_ref().unwrap().hub.guests;
            assert!(playerdata::save(&guests[0], dir.path()));
            assert_eq!(game.offline_player_data(12), Some(data.clone()));
            let Some(Tag::Compound(attachments)) = data.get(&ATTACHMENTS_KEY.into()) else {
                panic!("no attachments in {data:?}")
            };
            let Some(Tag::Compound(ours)) = attachments.get(&"saved_data".into()) else {
                panic!("no saved_data namespace in {attachments:?}")
            };
            assert!(ours.contains_key(&"kept".into()), "copy_on_death");
            assert!(ours.contains_key(&"lost".into()), "not copy_on_death");
            assert!(data.contains_key(&"Inventory".into()));
        });
    }

    /// A player who is not online has no saved data to read: the handle of a player who left
    /// reads None, as no handle is given for a UUID nobody plays.
    #[test]
    #[ignore = "daily"]
    fn saved_data_is_none_for_a_player_who_is_not_online() {
        with_guests(|game| {
            let dir = tempfile::tempdir().unwrap();
            equipped_guest(game, dir.path());
            let player = game.player(12).unwrap();
            assert!(game.player_saved_data(player).is_some());
            assert!(game.player(42).is_none());
            let _gone = game.lan.as_mut().unwrap().hub.guests.remove(0);
            assert_eq!(game.player_saved_data(player), None, "left");
        });
    }

    /// The archived compound goes back whole through `set_offline_player_data` once the player
    /// has left, over the file their logout saved since, and a rejoin loads it: the stack and
    /// both attachments come back.
    #[test]
    #[ignore = "daily"]
    fn saved_data_is_restored_whole_through_the_offline_write() {
        with_guests(|game| {
            let dir = tempfile::tempdir().unwrap();
            equipped_guest(game, dir.path());
            let player = game.player(12).unwrap();
            let archived = game.player_saved_data(player).unwrap();
            assert!(
                game.set_offline_player_data(12, archived.clone()).is_err(),
                "refused while online"
            );
            // The player loses the stack and their attachments, then leaves: their logout
            // save is the newer file.
            let mut gone = game.lan.as_mut().unwrap().hub.guests.remove(0);
            gone.inventory[0] = None;
            gone.attachments.replace_contents(Default::default());
            assert!(playerdata::save(&gone, dir.path()));
            assert_ne!(game.offline_player_data(12), Some(archived.clone()));
            game.set_offline_player_data(12, archived.clone()).unwrap();
            assert_eq!(game.offline_player_data(12), Some(archived.clone()));
            // A rejoin reads the restored file.
            assert!(playerdata::load(&mut gone, dir.path()));
            assert_eq!(first_slot(&gone), Some(("minecraft:diamond".into(), 3)));
            let rejoined = playerdata::player_tag(&gone);
            assert_eq!(
                rejoined.get(ATTACHMENTS_KEY),
                archived.get(&ATTACHMENTS_KEY.into())
            );
        });
    }
}
