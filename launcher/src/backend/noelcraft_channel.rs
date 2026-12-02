//! Noelcraft's own update channel: signed releases on noelcraft-horizon.duckdns.org, listed and
//! installed from the Versions page for an Ely.by account (the launcher's own copy of the game).
//!
//! Nothing here trusts the site: the catalogue (index.json) is only read when its signed checksum
//! matches, and a release's ZIP only installs when its SHA-256 is in that release's signed
//! SHA256SUMS. Tags are `vX.Y.Z`, the same shape the Prism wrapper reads.
//!
//! Horizon's own order ([`super::compare_versions`]) reads every `noelcraft-` tag as the same,
//! lowest version, which keeps these builds out of Horizon's updates and selection; only
//! [`compare`] orders them among themselves.

use std::cmp::Ordering;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use horizon_release_sign::{check, parse_keys, sha256_hex, signed_digest, PublicKey, Sha256};

use super::{Release, COMPLETE};

const ORIGIN: &str = "https://noelcraft-horizon.duckdns.org/releases";
const INDEX_TAG: &str = "noelcraft-prism-index";
const META_LIMIT: u64 = 1024 * 1024;
const ZIP_LIMIT: u64 = 1024 * 1024 * 1024;
const EXPANDED_LIMIT: u64 = 2 * ZIP_LIMIT;

/// The file naming which release the served catalogue was published for.
const SEQ_FILE: &str = "index.seq";

/// The prefix a Noelcraft version folder starts with, so it is never read as a Horizon Nightly.
pub const TAG_PREFIX: &str = "noelcraft-";

/// Whether `tag` is a Noelcraft version (`noelcraft-v1.0.0`).
pub fn is_channel_tag(tag: &str) -> bool {
    tag.starts_with(TAG_PREFIX)
}

/// The published tag a channel tag stands for (`v1.0.0`), or None.
fn published_tag(tag: &str) -> Option<&str> {
    let rest = tag.strip_prefix(TAG_PREFIX)?;
    let version = rest.strip_prefix('v')?;
    let parts: Vec<&str> = version.split('.').collect();
    let numbered = parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && parts[0].parse::<u32>().is_ok_and(|major| major != 0);
    numbered.then_some(rest)
}

/// The version a channel tag publishes (`noelcraft-v1.0.10` → `1.0.10`), or None.
pub fn version_of(tag: &str) -> Option<&str> {
    published_tag(tag)?.strip_prefix('v')
}

/// Orders two Noelcraft tags by their version: `noelcraft-v1.0.10` after `noelcraft-v1.0.9`. A
/// tag that is not a channel version comes before every one that is.
pub fn compare(a: &str, b: &str) -> Ordering {
    let order = |tag| published_tag(tag).map(super::release_order);
    order(a).cmp(&order(b))
}

/// The newest Noelcraft version among `installed`.
pub fn newest(installed: &[String]) -> Option<&str> {
    installed
        .iter()
        .map(String::as_str)
        .filter(|tag| published_tag(tag).is_some())
        .max_by(|a, b| compare(a, b))
}

/// Whether this launcher is a Noelcraft build (it carries the channel's release key): it then
/// updates from this channel only, never from Horizon's launcher releases, which would replace
/// it with a launcher that has no Noelcraft in it.
pub fn owns_launcher() -> bool {
    option_env!("NOELCRAFT_RELEASE_PUBLIC_KEY").is_some_and(|key| !key.trim().is_empty())
}

fn platform() -> Option<(&'static str, &'static str)> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some(("horizon-windows-x64.zip", "noelcraft-client-win-x64")),
        ("linux", "x86_64") => Some(("horizon-linux-x86_64.zip", "noelcraft-client-linux-x86_64")),
        _ => None,
    }
}

/// The launcher archive of this platform, published beside the game in each release: the whole
/// launcher, which replaces this one in place (the game ZIP's own copy is not needed for that).
fn launcher_asset() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("horizon-launcher-windows-x64.zip"),
        ("linux", "x86_64") => Some("horizon-launcher-linux-x86_64.tar.gz"),
        _ => None,
    }
}

/// A release's launcher archive, once the catalogue found one.
pub fn launcher_of(release: &Release) -> Option<(String, u64)> {
    release.launcher.clone()
}

fn keys() -> Result<Vec<PublicKey>, String> {
    let keys = parse_keys(option_env!("NOELCRAFT_RELEASE_PUBLIC_KEY").unwrap_or(""))?;
    if keys.is_empty() {
        return Err("this launcher has no Noelcraft release key".into());
    }
    Ok(keys)
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(4))
        .timeout(Duration::from_secs(45))
        .build()
}

fn get(agent: &ureq::Agent, suffix: &str) -> Result<ureq::Response, String> {
    let response = agent
        .get(&format!("{ORIGIN}/{suffix}"))
        .set("Accept-Encoding", "identity")
        .call()
        .map_err(|e| match e {
            ureq::Error::Transport(t) => format!("No connection: {t}"),
            e => e.to_string(),
        })?;
    if response.status() != 200 {
        return Err("the Noelcraft update server did not answer 200".into());
    }
    Ok(response)
}

fn metadata(agent: &ureq::Agent, suffix: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    get(agent, suffix)?
        .into_reader()
        .take(META_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Download interrupted: {e}"))?;
    if bytes.len() as u64 > META_LIMIT {
        return Err("Noelcraft release metadata is too large".into());
    }
    Ok(bytes)
}

fn signed(
    agent: &ureq::Agent,
    tag: &str,
    file: &str,
    keys: &[PublicKey],
) -> Result<String, String> {
    let sums = metadata(agent, &format!("download/{tag}/SHA256SUMS"))?;
    let signature = metadata(agent, &format!("download/{tag}/SHA256SUMS.sig"))?;
    let expected = signed_digest(
        tag,
        file,
        Some(&sums),
        Some(&String::from_utf8_lossy(&signature)),
        keys,
    )?;
    Ok(expected)
}

/// The signed sequence of the catalogue just read: the release tag it was published for, signed
/// with the catalogue. None for a channel that publishes none (before 2026-11-29).
fn catalogue_sequence(agent: &ureq::Agent, keys: &[PublicKey]) -> Result<Option<String>, String> {
    let sequence = match metadata(agent, SEQ_FILE) {
        Ok(bytes) => bytes,
        Err(_) => return Ok(None),
    };
    let sums = metadata(agent, "index.seq.sha256")?;
    let signature = metadata(agent, "index.seq.sha256.sig")?;
    let expected = signed_digest(
        INDEX_TAG,
        SEQ_FILE,
        Some(&sums),
        Some(&String::from_utf8_lossy(&signature)),
        keys,
    )?;
    check(SEQ_FILE, &expected, &sha256_hex(&sequence))?;
    let text = String::from_utf8(sequence)
        .map_err(|_| "The Noelcraft catalogue sequence is malformed.".to_string())?;
    let text = text.trim().to_owned();
    if published_tag(&format!("{TAG_PREFIX}{text}")).is_none() {
        return Err("The Noelcraft catalogue sequence is malformed.".into());
    }
    Ok(Some(text))
}

/// Where the highest sequence this computer saw is kept.
fn sequence_file() -> PathBuf {
    super::data_dir().join("noelcraft-catalogue-sequence")
}

/// Refuses a catalogue older than one already seen here: a server replaying an old signed
/// catalogue would otherwise go unnoticed (versions never go back, so nothing else says so).
fn guard_replay(sequence: Option<String>) -> Result<(), String> {
    guard_replay_at(&sequence_file(), sequence)
}

fn guard_replay_at(file: &Path, sequence: Option<String>) -> Result<(), String> {
    let Some(sequence) = sequence else {
        return Ok(());
    };
    let seen = fs::read_to_string(file)
        .ok()
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty());
    if let Some(seen) = &seen {
        let served = format!("{TAG_PREFIX}{sequence}");
        let already = format!("{TAG_PREFIX}{seen}");
        if compare(&served, &already).is_lt() {
            return Err(format!(
                "The Noelcraft catalogue went back from {seen} to {sequence}: it may be an old copy."
            ));
        }
    }
    if seen.as_deref() != Some(sequence.as_str()) {
        let _ = fs::write(file, &sequence);
    }
    Ok(())
}

/// The signed catalogue, newest first, as [`Release`]s under their channel tag
/// (`noelcraft-v1.0.0`).
pub fn releases() -> Result<Vec<Release>, String> {
    let keys = keys()?;
    let (asset, _) = platform().ok_or("Noelcraft has no build for this system.")?;
    let agent = agent();
    let index = metadata(&agent, "index.json")?;
    let expected = {
        let sums = metadata(&agent, "index.sha256")?;
        let signature = metadata(&agent, "index.sha256.sig")?;
        signed_digest(
            INDEX_TAG,
            "index.json",
            Some(&sums),
            Some(&String::from_utf8_lossy(&signature)),
            &keys,
        )?
    };
    check("index.json", &expected, &sha256_hex(&index))?;
    // A signed catalogue carries no date of its own: the sequence beside it, and the highest
    // one this computer already saw, tell a replayed old copy from the current one.
    guard_replay(catalogue_sequence(&agent, &keys)?)?;
    let list: serde_json::Value = serde_json::from_slice(&index)
        .map_err(|e| format!("The Noelcraft catalogue is malformed: {e}"))?;
    let mut out = Vec::new();
    for r in list.as_array().into_iter().flatten() {
        if r["draft"].as_bool().unwrap_or(false) || r["prerelease"].as_bool().unwrap_or(false) {
            continue;
        }
        let tag = r["tag_name"].as_str().unwrap_or_default();
        let channel_tag = format!("{TAG_PREFIX}{tag}");
        if published_tag(&channel_tag).is_none() {
            continue;
        }
        let sizes: std::collections::HashMap<&str, u64> = r["assets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| Some((a["name"].as_str()?, a["size"].as_u64()?)))
            .collect();
        let found = sizes
            .get(asset)
            .map(|size| (format!("{ORIGIN}/download/{tag}/{asset}"), *size));
        let launcher = launcher_asset().and_then(|name| {
            sizes
                .get(name)
                .map(|size| (format!("{ORIGIN}/download/{tag}/{name}"), *size))
        });
        out.push(Release {
            tag: channel_tag,
            name: r["name"].as_str().unwrap_or(tag).to_owned(),
            body: r["body"].as_str().unwrap_or_default().replace("\r\n", "\n"),
            date: r["published_at"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .take(10)
                .collect(),
            time: r["published_at"]
                .as_str()
                .and_then(|d| d.get(11..16))
                .unwrap_or_default()
                .into(),
            asset: found,
            launcher,
            prerelease: false,
            nightly: None,
        });
    }
    out.sort_by(|a, b| compare(&b.tag, &a.tag));
    Ok(out)
}

/// Downloads and unpacks release `release` as version `release.tag`, under `versions`.
pub fn install(release: &Release, versions: &Path, progress: impl Fn(f32)) -> Result<(), String> {
    let tag = release.tag.as_str();
    let published =
        published_tag(tag).ok_or_else(|| format!("{tag} is not a Noelcraft version."))?;
    let (asset, prefix) = platform().ok_or("Noelcraft has no build for this system.")?;
    let (_, size) = release
        .asset
        .clone()
        .ok_or_else(|| format!("{tag} has no build for this system."))?;
    if !(1..=ZIP_LIMIT).contains(&size) {
        return Err("The release ZIP is too large.".into());
    }
    let keys = keys()?;
    let agent = agent();
    let expected = signed(&agent, published, asset, &keys)?;

    fs::create_dir_all(versions).map_err(|e| e.to_string())?;
    let staging = tempfile::Builder::new()
        .prefix(".incoming-")
        .tempdir_in(versions)
        .map_err(|e| e.to_string())?;
    let mut zip = tempfile::tempfile_in(staging.path()).map_err(|e| e.to_string())?;
    let mut incoming = get(&agent, &format!("download/{published}/{asset}"))?
        .into_reader()
        .take(size + 1);
    let mut hash = Sha256::default();
    let mut buffer = [0; 64 * 1024];
    let mut len = 0u64;
    loop {
        let read = incoming
            .read(&mut buffer)
            .map_err(|e| format!("Download interrupted: {e}"))?;
        if read == 0 {
            break;
        }
        len += read as u64;
        if len > size {
            return Err("The release ZIP is larger than advertised.".into());
        }
        zip.write_all(&buffer[..read]).map_err(|e| e.to_string())?;
        hash.update(&buffer[..read]);
        progress((len as f32 / size as f32).min(1.0) * 0.9);
    }
    if len != size {
        return Err("The release ZIP is shorter than advertised.".into());
    }
    check(asset, &expected, &hash.hex())?;
    std::io::Seek::rewind(&mut zip).map_err(|e| e.to_string())?;
    let unpacked = staging.path().join("unpacked");
    unpack(zip, prefix, &unpacked)?;
    let prepared = unpacked.join(prefix);
    let prepare = format!("horizon-prepare{}", std::env::consts::EXE_SUFFIX);
    if !prepared.join(super::CLIENT).is_file() || !prepared.join(&prepare).is_file() {
        return Err("The release ZIP is missing its programs.".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for name in [super::CLIENT, prepare.as_str()] {
            let _ = fs::set_permissions(prepared.join(name), fs::Permissions::from_mode(0o755));
        }
    }
    let installed = versions.join(tag);
    if installed.exists() {
        return Err(format!("{tag} is already on this computer."));
    }
    fs::rename(&prepared, &installed).map_err(|e| e.to_string())?;
    progress(0.99);
    // As a Horizon install does: the version's lock files exist before it counts as installed,
    // so the game can lease it (`run_leases::publish`).
    crate::run_leases::publish(&installed).map_err(crate::native_mods::cache_error)?;
    fs::write(installed.join(COMPLETE), b"").map_err(|e| e.to_string())?;
    // A version just installed, by Play or by Install, is the one Play uses from now on.
    if let Err(e) = choose(tag) {
        eprintln!("Could not record {tag} as the Noelcraft version to play: {e}");
    }
    progress(1.0);
    Ok(())
}

fn unpack(file: fs::File, prefix: &str, dest: &Path) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut expanded = 0u64;
    let mut seen = std::collections::HashSet::new();
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?.into_owned();
        let raw = name.trim_end_matches('/');
        let mut parts = raw.split('/');
        if parts.next() != Some(prefix)
            || parts.any(|p| !safe_component(p))
            || entry.enclosed_name().is_none()
            || !seen.insert(raw.to_lowercase())
            || entry
                .unix_mode()
                .is_some_and(|mode| !matches!(mode & 0o170000, 0 | 0o100000 | 0o040000))
        {
            return Err("The signed ZIP holds an invalid path.".into());
        }
        expanded = expanded
            .checked_add(entry.size())
            .ok_or("Invalid ZIP size")?;
        if expanded > EXPANDED_LIMIT {
            return Err("The expanded ZIP is too large.".into());
        }
    }
    fs::create_dir(dest).map_err(|e| e.to_string())?;
    zip.extract(dest).map_err(|e| e.to_string())
}

pub(crate) fn safe_component(part: &str) -> bool {
    if part.is_empty()
        || part == "."
        || part == ".."
        || part.ends_with(['.', ' '])
        || part
            .chars()
            .any(|c| c.is_control() || "\\:<>\"|?*".contains(c))
    {
        return false;
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

/// Whether the launcher in place, which reports version `in_place` (`horizon-launcher
/// --version`), is already the one release `tag` publishes or a newer one. The channel builds
/// each release's launcher under the release's version (`noelcraft-v1.0.1` → `1.0.1`). A version
/// that couldn't be read is not current: in doubt, the launcher updates.
fn launcher_is_current(in_place: Option<&str>, tag: &str) -> bool {
    version_of(tag).is_none_or(|version| {
        in_place.is_some_and(|in_place| super::compare_launcher_versions(in_place, version).is_ge())
    })
}

/// Where a launcher stands against a Noelcraft release, for Settings' Launcher card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LauncherState {
    /// The release's launcher or a newer one is in place.
    Current,
    /// The release publishes a newer launcher (its version), or the one in place couldn't say.
    Behind(String),
}

/// Where the launcher reporting `in_place` stands against release `tag` ([`launcher_is_current`]).
pub fn launcher_state(in_place: Option<&str>, tag: &str) -> LauncherState {
    match launcher_is_current(in_place, tag) {
        true => LauncherState::Current,
        false => LauncherState::Behind(version_of(tag).unwrap_or_default().to_owned()),
    }
}

/// Whether a launcher may replace itself from this channel: not a development build, not with
/// `HORIZON_LAUNCHER_NO_SELF_UPDATE` set, not one a package manager owns. `HORIZON_LAUNCHER_PINNED`
/// doesn't stop it: that flag keeps Horizon's own launcher releases from replacing a fork's build
/// (`backend::self_update_allowed`), and this channel is the one that built it.
pub(super) fn update_allowed(development: bool, switched_off: bool, managed: bool) -> bool {
    !development && !switched_off && !managed
}

fn channel_update_allowed() -> bool {
    update_allowed(
        cfg!(debug_assertions),
        std::env::var_os("HORIZON_LAUNCHER_NO_SELF_UPDATE").is_some(),
        super::package_managed_launcher(),
    )
}

/// Where the update of the launcher at `running` goes: that file when it can be replaced, else a
/// copy of the launcher in its own data folder (`<data>/launcher/`), which the update then
/// starts, and which later starts take over from it ([`copy_to_start`]).
fn destination(running: &Path, replaceable: bool, data: &Path) -> PathBuf {
    match replaceable {
        true => running.to_owned(),
        false => data.join("launcher").join(
            running
                .file_name()
                .unwrap_or(std::ffi::OsStr::new(super::LAUNCHER_BINARY)),
        ),
    }
}

/// Where this launcher's updates go and its restart starts ([`destination`]): the file it runs
/// from, or, where that can't be replaced (a read-only folder, the temporary folder Windows runs a
/// program opened inside a ZIP from), its copy in the launcher's data folder.
pub fn launcher_target() -> PathBuf {
    destination(
        &super::update_target(),
        !super::cannot_replace_itself(),
        &super::data_dir(),
    )
}

/// The data folder's copy to start instead of this launcher: when this one can't be replaced
/// where it runs, and the copy there is at least as new as this one. A Noelcraft build only.
pub fn copy_to_start() -> Option<PathBuf> {
    if !owns_launcher() || !super::cannot_replace_itself() {
        return None;
    }
    let copy = launcher_target();
    let version = super::installed_launcher_version(&copy);
    copy_to_start_from(
        &super::update_target(),
        &copy,
        !super::cannot_replace_itself(),
        copy.is_file(),
        version.as_deref(),
        super::VERSION,
    )
}

/// [`copy_to_start`] without the disk: the copy to start from `running`, or `None`. The copy is
/// left alone when it is `running` itself (a launcher already started from the data folder can't
/// be replaced there either, so restarting it would chain the same process forever), when the
/// running file can be replaced in place, when there is no copy, and when `copy_version` is
/// unreadable or older than `this_version`.
fn copy_to_start_from(
    running: &Path,
    copy: &Path,
    replaceable: bool,
    copy_exists: bool,
    copy_version: Option<&str>,
    this_version: &str,
) -> Option<PathBuf> {
    if replaceable || !copy_exists || same_file(running, copy) {
        return None;
    }
    let newer =
        copy_version.is_some_and(|v| super::compare_launcher_versions(v, this_version).is_ge());
    newer.then(|| copy.to_owned())
}

/// Whether `a` and `b` name the same file, however each is spelled: canonical where the file
/// exists (Windows gives a verbatim prefix there, dropped by `plain`), the plain paths otherwise.
fn same_file(a: &Path, b: &Path) -> bool {
    let resolved =
        |path: &Path| super::plain(path.canonicalize().unwrap_or_else(|_| path.to_path_buf()));
    resolved(a) == resolved(b)
}

/// Puts the checked launcher in `staged` at `target`: in place of this one as any update does
/// (`place_staged`), or as the data folder's copy.
fn place_at(staged: &super::Staged, target: &Path) -> Result<(), String> {
    if target == super::update_target() {
        return super::place_staged(staged);
    }
    if let Some(folder) = target.parent() {
        fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    super::replace_binary(&staged.payload, target)
        .map_err(|e| format!("Could not put the launcher at {}: {e}", target.display()))
}

/// Brings this launcher up to the one `release` publishes, through the launcher's own staged
/// update (signed SHA-256 checked again just before the file goes in), at [`launcher_target`]:
/// this file, or its copy in the data folder when this one can't be replaced where it runs. The
/// running window keeps working; a restart starts the new one. A launcher that may not update
/// from this channel ([`update_allowed`]), an AppImage (the channel publishes none) or a release
/// without a launcher does nothing.
///
/// `Ok(true)` means a launcher newer than this process is in place and the window has to
/// restart into it: one this call put there, or one another window or the command line did.
pub fn update_launcher(release: &Release, progress: impl Fn(f32)) -> Result<bool, String> {
    if !channel_update_allowed() || super::appimage_path().is_some() {
        return Ok(false);
    }
    let Some((url, size)) = launcher_of(release) else {
        return Ok(false);
    };
    let tag = release.tag.as_str();
    let (Some(published), Some(version)) = (published_tag(tag), version_of(tag)) else {
        return Err(format!("{tag} is not a Noelcraft version."));
    };
    let asset = launcher_asset().ok_or("Noelcraft has no launcher for this system.")?;
    let target = launcher_target();
    // The version of the file there, which another window or the command line may have replaced
    // since this one started; None when it couldn't be read, which updates.
    let in_place = || super::installed_launcher_version(&target);
    // This process, from its own version: behind it restarts into what is there.
    let restart = || !launcher_is_current(Some(super::VERSION), tag);
    if launcher_is_current(in_place().as_deref(), tag) {
        return Ok(restart());
    }
    let expected = signed(&agent(), published, asset, &keys()?)?;
    let work = super::update_work_dir();
    let stage = super::new_stage_folder(&work)?;
    let staged = super::stage_channel_launcher(&stage, tag, &url, size, &expected, &progress)
        .and_then(|staged| {
            // A launcher built under another version would look out of date at every start: it
            // would be downloaded again each time, and the restart into it would update again.
            match super::installed_launcher_version(&staged.payload) {
                Some(reported) if launcher_is_current(Some(&reported), tag) => Ok(staged),
                reported => Err(format!(
                    "The launcher in {tag} reports version {}, not {version}: it was not installed.",
                    reported.as_deref().unwrap_or("?")
                )),
            }
        });
    let staged = match staged {
        Ok(staged) => staged,
        Err(e) => {
            let _ = fs::remove_dir_all(&stage);
            return Err(e);
        }
    };
    if let Some(folder) = target.parent() {
        let _ = fs::create_dir_all(folder);
    }
    let placed = super::lock_update(&super::update_lock_file(&target)).and_then(|_lock| {
        // Another window may have put this release in while this one downloaded it.
        if launcher_is_current(in_place().as_deref(), tag) {
            return Ok(());
        }
        super::place_checked(&work, &staged, |checked| place_at(checked, &target))
    });
    super::remove_stage(&work, &staged.payload);
    placed?;
    progress(1.0);
    Ok(restart())
}

/// Where a Noelcraft folder keeps the player's files when it plays them itself: an extracted
/// client, or a version installed by a launcher from before [`player_dir`].
const OWN_PLAYER_DIR: &str = ".local/ely-player";

/// The game folder every Noelcraft version plays in (options, servers, screenshots, packs), so an
/// update keeps them. The first time, it takes over the folder the player used last: a version's
/// own (earlier launchers gave each version one, and an update started from an empty one) or the
/// extracted client's in `bundle`.
pub fn player_dir(bundle: Option<&Path>) -> PathBuf {
    let shared = super::data_dir().join("noelcraft-player");
    if shared.exists() {
        return shared;
    }
    let mut candidates: Vec<PathBuf> = super::installed()
        .iter()
        .filter(|tag| published_tag(tag).is_some())
        .map(|tag| super::version_dir(tag).join(OWN_PLAYER_DIR))
        .collect();
    candidates.extend(bundle.map(|bundle| bundle.join(OWN_PLAYER_DIR)));
    adopt_player_dir(&shared, candidates)
}

/// Moves the most recently used of `candidates` to `shared` and returns where the game plays: in
/// `shared`, or where that folder still is when it can't move (a game open from it on Windows),
/// to be taken over at the next start.
fn adopt_player_dir(shared: &Path, candidates: Vec<PathBuf>) -> PathBuf {
    let Some(last) = candidates
        .into_iter()
        .filter(|dir| dir.is_dir())
        .max_by_key(|dir| last_used(dir))
    else {
        return shared.to_owned();
    };
    if let Some(parent) = shared.parent() {
        let _ = fs::create_dir_all(parent);
    }
    match fs::rename(&last, shared) {
        Ok(()) => shared.to_owned(),
        Err(_) => last,
    }
}

/// When the game last wrote its options in `dir` (it does at every start), else the folder's time.
fn last_used(dir: &Path) -> Option<SystemTime> {
    [dir.join("options.txt"), dir.to_owned()]
        .iter()
        .filter_map(|path| fs::metadata(path).and_then(|m| m.modified()).ok())
        .max()
}

/// The file that records which Noelcraft version Play uses, in the launcher's data folder: an
/// install writes it, and so does Use on the Versions page.
const CHOICE: &str = "noelcraft-version";

/// The Noelcraft version recorded as the one Play uses, if any (it may since have been removed:
/// [`in_use`] resolves it against what is installed).
pub fn choice() -> Option<String> {
    choice_in(&super::data_dir())
}

fn choice_in(data: &Path) -> Option<String> {
    let text = fs::read_to_string(data.join(CHOICE)).ok()?;
    let tag = text.trim();
    published_tag(tag).is_some().then(|| tag.to_owned())
}

/// Records `tag` as the Noelcraft version Play uses, kept across restarts.
pub fn choose(tag: &str) -> Result<(), String> {
    choose_in(&super::data_dir(), tag)
}

fn choose_in(data: &Path, tag: &str) -> Result<(), String> {
    if published_tag(tag).is_none() {
        return Err(format!("{tag} is not a Noelcraft version."));
    }
    fs::create_dir_all(data).map_err(|e| e.to_string())?;
    // Written whole beside it, then put in place: a crash never leaves half a tag.
    let temporary = data.join(format!(".{CHOICE}-{}", std::process::id()));
    fs::write(&temporary, tag)
        .and_then(|()| fs::rename(&temporary, data.join(CHOICE)))
        .map_err(|e| {
            let _ = fs::remove_file(&temporary);
            e.to_string()
        })
}

/// The Noelcraft version Play uses among `installed`: the one `choice` records while it is
/// installed, else the newest one.
pub fn in_use<'a>(choice: Option<&str>, installed: &'a [String]) -> Option<&'a str> {
    installed
        .iter()
        .map(String::as_str)
        .find(|tag| Some(*tag) == choice && published_tag(tag).is_some())
        .or_else(|| newest(installed))
}

/// How many Noelcraft versions stay installed after an update: the new one, and the one before
/// it to go back to from the Versions page.
const KEEP: usize = 2;

/// The Noelcraft versions to remove once `kept` is installed: all but the [`KEEP`] newest, never
/// `kept` nor the one Play uses (`used`), and never a Horizon build.
fn stale(installed: &[String], kept: &str, used: Option<&str>) -> Vec<String> {
    let mut channel: Vec<&String> = installed
        .iter()
        .filter(|tag| published_tag(tag).is_some())
        .collect();
    channel.sort_by(|a, b| compare(b, a));
    channel
        .into_iter()
        .skip(KEEP)
        .filter(|tag| *tag != kept && Some(tag.as_str()) != used)
        .cloned()
        .collect()
}

/// Removes the Noelcraft versions an install of `kept` left out of date, unless the player turned
/// automatic removal off, keeping those a game still runs from. A version that still holds its
/// own player files has them moved to `noelcraft-player-old/<tag>` first, never deleted. Returns
/// the versions removed.
pub fn prune(kept: &str) -> Vec<String> {
    if !super::Settings::load().auto_prune() {
        return Vec::new();
    }
    let mut gone = Vec::new();
    let installed = super::installed();
    let choice = choice();
    let used = in_use(choice.as_deref(), &installed).map(str::to_owned);
    for tag in stale(&installed, kept, used.as_deref()) {
        if super::in_use(&tag) {
            eprintln!("Keeping old Noelcraft version {tag}: the game is running from it.");
            continue;
        }
        let own = super::version_dir(&tag).join(OWN_PLAYER_DIR);
        if own.is_dir() {
            let aside = super::data_dir().join("noelcraft-player-old").join(&tag);
            let moved = aside
                .parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| fs::rename(&own, &aside));
            if let Err(e) = moved {
                eprintln!("Keeping old Noelcraft version {tag}: its player files stay ({e}).");
                continue;
            }
        }
        match super::remove(&tag) {
            Ok(()) => gone.push(tag),
            Err(e) => eprintln!("Could not remove old Noelcraft version {tag}: {e}"),
        }
    }
    gone
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only `noelcraft-vX.Y.Z` is a channel version: a Horizon Nightly or release never is.
    #[test]
    fn only_numbered_noelcraft_tags_are_channel_versions() {
        assert!(is_channel_tag("noelcraft-v1.0.0"));
        assert_eq!(published_tag("noelcraft-v1.0.1"), Some("v1.0.1"));
        assert_eq!(published_tag("noelcraft-v1.0.0"), Some("v1.0.0"));
        for tag in [
            "nightly-2026-11-28-0c02067",
            "v2026.10.13",
            "noelcraft",
            "noelcraft-v1",
            "noelcraft-v1.0",
            "noelcraft-1.0.0",
            "noelcraft-v0.9.0",
            "noelcraft-v1.0.0-rc.1",
        ] {
            assert!(published_tag(tag).is_none(), "{tag}");
        }
        assert!(!is_channel_tag("nightly-2026-11-28-0c02067"));
    }

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|t| t.to_string()).collect()
    }

    /// A catalogue older than the highest sequence already seen is refused, and a newer one is
    /// remembered, so a replayed old catalogue is noticed.
    #[test]
    fn an_older_catalogue_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let seen = dir.path().join("noelcraft-catalogue-sequence");
        // Nothing seen yet, and a channel that publishes no sequence: anything goes.
        assert!(guard_replay_at(&seen, None).is_ok());
        assert!(!seen.exists());
        assert!(guard_replay_at(&seen, Some("v1.0.2".into())).is_ok());
        assert_eq!(fs::read_to_string(&seen).unwrap(), "v1.0.2");
        // The same, or a newer one, passes and is remembered.
        assert!(guard_replay_at(&seen, Some("v1.0.2".into())).is_ok());
        assert!(guard_replay_at(&seen, Some("v1.0.10".into())).is_ok());
        assert_eq!(fs::read_to_string(&seen).unwrap(), "v1.0.10");
        // An older one is refused, by number and not as text.
        assert!(guard_replay_at(&seen, Some("v1.0.9".into())).is_err());
        assert_eq!(fs::read_to_string(&seen).unwrap(), "v1.0.10");
    }

    /// Versions order by number, not as text, so the newest build is installed and played.
    #[test]
    fn channel_versions_order_by_number() {
        assert_eq!(
            compare("noelcraft-v1.0.10", "noelcraft-v1.0.9"),
            Ordering::Greater
        );
        assert_eq!(
            compare("noelcraft-v2.0.0", "noelcraft-v10.0.0"),
            Ordering::Less
        );
        assert_eq!(
            compare("noelcraft-v1.2.0", "noelcraft-v1.2.0"),
            Ordering::Equal
        );
        let installed = tags(&[
            "v0.2.97",
            "noelcraft-v1.0.9",
            "nightly-2026-11-28-0c02067",
            "noelcraft-v1.0.10",
            "noelcraft-v1.0.2",
        ]);
        assert_eq!(newest(&installed), Some("noelcraft-v1.0.10"));
        assert_eq!(newest(&tags(&["v0.2.97"])), None);
    }

    /// A player on launcher 1.0.5 with 1.0.7 published is not up to date: Settings says 1.0.7 is
    /// available, and Update or Play bring it; 1.0.7 and newer are current.
    #[test]
    fn a_launcher_behind_the_release_is_not_up_to_date() {
        assert_eq!(
            launcher_state(Some("1.0.5"), "noelcraft-v1.0.7"),
            LauncherState::Behind("1.0.7".into())
        );
        assert_eq!(
            launcher_state(Some("1.0.7"), "noelcraft-v1.0.7"),
            LauncherState::Current
        );
        assert_eq!(
            launcher_state(Some("1.0.8"), "noelcraft-v1.0.7"),
            LauncherState::Current
        );
    }

    /// A launcher whose version can't be read (`--version` refused, an answer not understood)
    /// is not taken as current: in doubt it updates.
    #[test]
    fn an_unreadable_launcher_version_updates() {
        assert!(!launcher_is_current(None, "noelcraft-v1.0.7"));
        assert_eq!(
            launcher_state(None, "noelcraft-v1.0.7"),
            LauncherState::Behind("1.0.7".into())
        );
    }

    /// A launcher that can't be replaced where it runs (a read-only folder, a ZIP's temporary
    /// folder) updates into its copy in the data folder, under its own name; one that can is
    /// replaced in place.
    #[test]
    fn a_launcher_that_cannot_be_replaced_updates_into_the_data_folder() {
        let running = Path::new("/tmp/Temp1_noelcraft.zip/horizon-launcher.exe");
        let data = Path::new("/home/player/.local/share/horizon-launcher");
        assert_eq!(
            destination(running, false, data),
            data.join("launcher/horizon-launcher.exe")
        );
        assert_eq!(destination(running, true, data), running);
    }

    /// A launcher already running from its copy in the data folder doesn't start that copy again
    /// (it can't be replaced there either, so it would chain itself); a copy of another file that
    /// is at least as new is started, and nothing is when the running file can be replaced.
    #[test]
    fn the_copy_is_not_started_when_it_is_the_running_file() {
        let data = Path::new("/home/player/.local/share/horizon-launcher");
        let copy = data.join("launcher/horizon-launcher.exe");
        let running = Path::new("/tmp/Temp1_noelcraft.zip/horizon-launcher.exe");
        let here = "1.0.7";
        assert_eq!(
            copy_to_start_from(&copy, &copy, false, true, Some(here), here),
            None
        );
        assert_eq!(
            copy_to_start_from(running, &copy, true, true, Some(here), here),
            None
        );
        assert_eq!(
            copy_to_start_from(running, &copy, false, false, Some(here), here),
            None
        );
        assert_eq!(
            copy_to_start_from(running, &copy, false, true, Some("1.0.6"), here),
            None
        );
        assert_eq!(
            copy_to_start_from(running, &copy, false, true, None, here),
            None
        );
        assert_eq!(
            copy_to_start_from(running, &copy, false, true, Some(here), here),
            Some(copy.clone())
        );
        assert_eq!(
            copy_to_start_from(running, &copy, false, true, Some("1.0.8"), here),
            Some(copy.clone())
        );
    }

    /// A build made with `HORIZON_LAUNCHER_PINNED` refuses Horizon's own launcher releases but
    /// updates from this channel, which built it; development builds, the switch and a package
    /// manager still stop both.
    #[test]
    fn a_pinned_build_updates_from_the_noelcraft_channel() {
        assert!(!super::super::self_update_allowed_with(false, true, false));
        assert!(update_allowed(false, false, false));
        assert!(!update_allowed(true, false, false));
        assert!(!update_allowed(false, true, false));
        assert!(!update_allowed(false, false, true));
    }

    /// The launcher in place is compared with the release's own version: one built as 0.2.0 is
    /// replaced by release 1.0.1's, which then counts as current.
    #[test]
    fn a_launcher_is_current_from_the_release_version_on() {
        assert!(!launcher_is_current(Some("0.2.0"), "noelcraft-v1.0.1"));
        assert!(!launcher_is_current(Some("1.0.0"), "noelcraft-v1.0.1"));
        assert!(launcher_is_current(Some("1.0.1"), "noelcraft-v1.0.1"));
        assert!(launcher_is_current(Some("1.0.2"), "noelcraft-v1.0.1"));
        assert!(!launcher_is_current(Some("1.0.9"), "noelcraft-v1.0.10"));
    }

    /// After an update the two newest Noelcraft builds stay, whatever the folder order, and no
    /// Horizon build is touched.
    #[test]
    fn an_update_keeps_the_two_newest_noelcraft_builds() {
        let installed = tags(&[
            "noelcraft-v1.0.2",
            "v0.2.97",
            "noelcraft-v1.0.10",
            "noelcraft-v1.0.9",
            "noelcraft-v1.0.1",
        ]);
        assert_eq!(
            stale(&installed, "noelcraft-v1.0.10", None),
            tags(&["noelcraft-v1.0.2", "noelcraft-v1.0.1"])
        );
        // A build installed by hand stays even when it is older, and so does the one Play uses.
        assert_eq!(
            stale(&installed, "noelcraft-v1.0.1", None),
            tags(&["noelcraft-v1.0.2"])
        );
        assert_eq!(
            stale(&installed, "noelcraft-v1.0.10", Some("noelcraft-v1.0.1")),
            tags(&["noelcraft-v1.0.2"])
        );
    }

    /// The version Play uses is the one last installed or chosen, read back from disk after a
    /// restart; once it is gone, the newest installed one.
    #[test]
    fn the_version_play_uses_is_kept_across_restarts() {
        let data = tempfile::tempdir().unwrap();
        let installed = tags(&["noelcraft-v1.0.2", "noelcraft-v1.0.1", "v0.2.97"]);
        assert_eq!(choice_in(data.path()), None);
        assert_eq!(in_use(None, &installed), Some("noelcraft-v1.0.2"));

        choose_in(data.path(), "noelcraft-v1.0.1").unwrap();
        let chosen = choice_in(data.path());
        assert_eq!(chosen.as_deref(), Some("noelcraft-v1.0.1"));
        assert_eq!(
            in_use(chosen.as_deref(), &installed),
            Some("noelcraft-v1.0.1")
        );

        let removed = tags(&["noelcraft-v1.0.2", "v0.2.97"]);
        assert_eq!(
            in_use(chosen.as_deref(), &removed),
            Some("noelcraft-v1.0.2")
        );
        // Never a Horizon build, from the file or as a choice.
        assert!(choose_in(data.path(), "v0.2.97").is_err());
        fs::write(data.path().join(CHOICE), "v0.2.97").unwrap();
        assert_eq!(choice_in(data.path()), None);
    }

    /// The shared player folder takes over the one the player used last, files and all.
    #[test]
    fn the_shared_player_folder_takes_over_the_last_used_one() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("noelcraft-v1.0.0/.local/ely-player");
        let last = root.path().join("noelcraft-v1.0.1/.local/ely-player");
        for (dir, age) in [(&old, 3600), (&last, 60)] {
            fs::create_dir_all(dir).unwrap();
            let options = fs::File::create(dir.join("options.txt")).unwrap();
            options
                .set_modified(SystemTime::now() - Duration::from_secs(age))
                .unwrap();
        }
        let shared = root.path().join("data/noelcraft-player");
        let missing = root.path().join("bundle/.local/ely-player");
        let played = adopt_player_dir(&shared, vec![old.clone(), last.clone(), missing]);
        assert_eq!(played, shared);
        assert!(shared.join("options.txt").is_file());
        assert!(!last.exists());
        assert!(old.join("options.txt").is_file());
        // Nothing to take over: the shared folder is used as it is.
        let fresh = root.path().join("fresh");
        assert_eq!(adopt_player_dir(&fresh, Vec::new()), fresh);
    }
}
