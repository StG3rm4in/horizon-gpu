//! Noelcraft's own update channel: signed releases on noelcraft-horizon.duckdns.org, listed and
//! installed from the Versions page for an Ely.by account (the launcher's own copy of the game).
//!
//! Nothing here trusts the site: the catalogue (index.json) is only read when its signed checksum
//! matches, and a release's ZIP only installs when its SHA-256 is in that release's signed
//! SHA256SUMS. Tags are `vX.Y.Z`, the same shape the Prism wrapper reads.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use horizon_release_sign::{check, parse_keys, sha256_hex, signed_digest, PublicKey, Sha256};

use super::{Release, COMPLETE};

const ORIGIN: &str = "https://noelcraft-horizon.duckdns.org/releases";
const INDEX_TAG: &str = "noelcraft-prism-index";
const META_LIMIT: u64 = 1024 * 1024;
const ZIP_LIMIT: u64 = 1024 * 1024 * 1024;
const EXPANDED_LIMIT: u64 = 2 * ZIP_LIMIT;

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
    out.sort_by(|a, b| super::compare_versions(&b.tag, &a.tag));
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
    fs::write(installed.join(COMPLETE), b"").map_err(|e| e.to_string())?;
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

fn safe_component(part: &str) -> bool {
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
        .is_some_and(|n| matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"))
}

/// Replaces this launcher with the one `release` publishes, through the launcher's own staged
/// update (signed SHA-256 checked again just before the file goes in). The running window keeps
/// working; a restart starts the new one. No newer launcher in the release, or a launcher that
/// may not replace itself (a development build, `HORIZON_LAUNCHER_NO_SELF_UPDATE`), does nothing.
///
/// `Ok(true)` means a new launcher is now in place.
pub fn update_launcher(release: &Release, progress: impl Fn(f32)) -> Result<bool, String> {
    if !super::self_update_allowed() || super::cannot_replace_itself() {
        return Ok(false);
    }
    let Some((url, size)) = launcher_of(release) else {
        return Ok(false);
    };
    let published = published_tag(&release.tag)
        .ok_or_else(|| format!("{} is not a Noelcraft version.", release.tag))?;
    let asset = launcher_asset().ok_or("Noelcraft has no launcher for this system.")?;
    // The launcher in place, when it reports a version (a release build does; a development one
    // often doesn't, and is then left alone by `self_update_allowed` above). A channel release
    // carries its launcher under the same version: when the one in place is already that version
    // or newer, there is nothing to download.
    if let Some(in_place) = super::installed_launcher_version(&super::update_target()) {
        if super::compare_launcher_versions(&in_place, &release.tag).is_ge() {
            return Ok(false);
        }
    }
    let expected = {
        let agent = agent();
        signed(&agent, published, asset, &keys()?)?
    };
    let work = super::update_work_dir();
    let stage = super::new_stage_folder(&work)?;
    let staged =
        super::stage_channel_launcher(&stage, &release.tag, &url, size, &expected, &progress);
    let staged = match staged {
        Ok(staged) => staged,
        Err(e) => {
            let _ = fs::remove_dir_all(&stage);
            return Err(e);
        }
    };
    let placed = super::lock_update(&super::update_lock_file(&super::update_target()))
        .and_then(|_lock| super::place_checked(&work, &staged, super::place_staged));
    super::remove_stage(&work, &staged.payload);
    placed?;
    progress(1.0);
    Ok(true)
}

/// The game folder of a Noelcraft version: the launcher keeps it beside the version's own files.
pub fn game_dir(tag: &str) -> PathBuf {
    super::version_dir(tag).join(".local/ely-player")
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
}
