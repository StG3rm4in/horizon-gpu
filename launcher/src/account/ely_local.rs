//! Local game discovery and stdin handoff for Ely.by Play.

use crate::backend::Who;
use crate::i18n::{tr, trf};
use serde_json::Value;
use std::{
    env, fs,
    net::Ipv6Addr,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const VERSION: &str = "26.3";
const JAVA_MAJOR: u64 = 25;
const STORE_RUNTIME: &str =
    "Packages/Microsoft.4297127D64EC6_8wekyb3d8bbwe/LocalCache/Local/runtime";
const MISSING_GAME: &str = "Minecraft 26.3 est introuvable sur cet ordinateur. Lancez-le une \
    fois avec le lanceur officiel ou Prism Launcher, puis appuyez sur Jouer : la préparation \
    reprend d’elle-même.";

/// Why the Ely.by Play could not start Noelcraft, so the Play panel can say what to do.
#[derive(Debug, PartialEq, Eq)]
pub enum PlayError {
    /// No copy of Minecraft 26.3 here to prepare from, and nothing prepared before.
    MissingGame,
    /// horizon-prepare failed: its own last words (`{"error": …}` of `--progress json`), or
    /// how it ended.
    Prepare(String),
    /// The stored Ely.by session is gone or refused: signing in again fixes it.
    SignIn,
    /// The Microsoft sign-in is gone or refused: signing in again fixes it.
    MicrosoftSignIn,
    /// The Microsoft account signed in does not own Minecraft: Java Edition.
    NotOwner,
    /// Anything else, in its own words.
    Other(String),
}

impl std::fmt::Display for PlayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingGame => f.write_str(tr(MISSING_GAME)),
            Self::Prepare(error) => f.write_str(&trf(
                "La préparation de Noelcraft a échoué : {error} Appuyez sur Jouer pour réessayer.",
                &[("error", error)],
            )),
            Self::SignIn => f.write_str(tr(
                "Votre session Ely.by a expiré ou n’est plus enregistrée. Reconnectez-vous, puis appuyez sur Jouer.",
            )),
            Self::MicrosoftSignIn => f.write_str(tr(
                "Votre session Microsoft a expiré ou n’est plus enregistrée. Reconnectez-vous, puis appuyez sur Jouer.",
            )),
            Self::NotOwner => f.write_str(tr(
                "Ce compte Microsoft ne possède pas Minecraft: Java Edition. Reconnectez-vous avec un compte qui le possède.",
            )),
            Self::Other(error) => f.write_str(error),
        }
    }
}

impl From<String> for PlayError {
    fn from(error: String) -> Self {
        Self::Other(error)
    }
}

impl From<&str> for PlayError {
    fn from(error: &str) -> Self {
        Self::Other(error.to_owned())
    }
}

fn metadata(path: &Path) -> Value {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(Value::Null)
}

fn file_part(part: &str) -> bool {
    !part.is_empty()
        && part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

fn has_assets(root: &Path, manifest: &Value) -> bool {
    let Some(id) = manifest["assetIndex"]["id"]
        .as_str()
        .filter(|id| file_part(id))
    else {
        return false;
    };
    root.join("assets/objects").is_dir()
        && root
            .join("assets/indexes")
            .join(format!("{id}.json"))
            .is_file()
}

fn official_has_game(root: &Path) -> bool {
    let folder = root.join("versions").join(VERSION);
    let manifest = metadata(&folder.join(format!("{VERSION}.json")));
    manifest["id"] == VERSION
        && folder.join(format!("{VERSION}.jar")).is_file()
        && root.join("libraries").is_dir()
        && has_assets(root, &manifest)
}

fn prism_root(instance: &Path) -> Option<&Path> {
    let parent = instance.parent()?;
    if parent
        .file_name()?
        .to_str()?
        .eq_ignore_ascii_case("instances")
    {
        parent.parent()
    } else {
        Some(parent)
    }
}

fn maven_jar(libraries: &Path, coordinate: &str) -> Option<PathBuf> {
    let parts: Vec<_> = coordinate.split(':').collect();
    if !(3..=4).contains(&parts.len())
        || !parts
            .iter()
            .all(|part| file_part(part) && !part.contains(".."))
    {
        return None;
    }
    let mut group = libraries.to_path_buf();
    for part in parts[0].split('.') {
        group.push(part);
    }
    let artifact = parts[1];
    let version = parts[2];
    let suffix = parts
        .get(3)
        .map_or_else(String::new, |part| format!("-{part}"));
    Some(
        group
            .join(artifact)
            .join(version)
            .join(format!("{artifact}-{version}{suffix}.jar")),
    )
}

/// A usable Prism candidate and whether its pack declares a known mod loader.
fn prism_game(instance: &Path) -> Option<bool> {
    let pack = metadata(&instance.join("mmc-pack.json"));
    let components = pack["components"].as_array()?;
    if !components
        .iter()
        .any(|component| component["uid"] == "net.minecraft" && component["version"] == VERSION)
    {
        return None;
    }
    let root = prism_root(instance)?;
    let libraries = root.join("libraries");
    if !libraries.is_dir() {
        return None;
    }
    let folders = [
        instance.join("minecraft/versions").join(VERSION),
        instance.join(".minecraft/versions").join(VERSION),
        instance.join("versions").join(VERSION),
        root.join("versions").join(VERSION),
        root.join("meta/net.minecraft").join(VERSION),
    ];
    let json_name = format!("{VERSION}.json");
    let path = folders
        .iter()
        .map(|folder| folder.join(&json_name))
        .chain([root.join("meta/net.minecraft").join(&json_name)])
        .find(|path| path.is_file())?;
    let manifest = metadata(&path);
    if !has_assets(root, &manifest) {
        return None;
    }
    let jar = format!("{VERSION}.jar");
    let has_jar = [
        libraries.join(format!(
            "com/mojang/minecraft/{VERSION}/minecraft-{VERSION}-client.jar"
        )),
        folders[3].join(&jar),
        folders[0].join(&jar),
        folders[1].join(&jar),
    ]
    .iter()
    .any(|path| path.is_file())
        || manifest["mainJar"]["name"]
            .as_str()
            .and_then(|coordinate| maven_jar(&libraries, coordinate))
            .is_some_and(|path| path.is_file());
    has_jar.then(|| {
        components.iter().any(|component| {
            matches!(
                component["uid"].as_str(),
                Some(
                    "net.fabricmc.fabric-loader"
                        | "org.quiltmc.quilt-loader"
                        | "net.minecraftforge"
                        | "net.neoforged"
                        | "com.mumfrey.liteloader"
                        | "org.lwjgl.rift"
                        | "com.github.terminatornl.liteloaderrift"
                )
            )
        })
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Source {
    Prism(PathBuf),
    Official(PathBuf),
}

impl Source {
    fn prepare_arg(&self) -> (&'static str, &Path) {
        match self {
            Self::Prism(path) => ("--prism-dir", path),
            Self::Official(path) => ("--official-local", path),
        }
    }
}

fn game_sources(
    prism: Option<&Path>,
    official: Option<&Path>,
    appdata: Option<&Path>,
) -> Result<Vec<Source>, PlayError> {
    let mut sources = Vec::new();
    if let Some(path) = prism {
        sources.extend(
            path.canonicalize()
                .ok()
                .filter(|path| prism_game(path).is_some())
                .map(Source::Prism),
        );
    } else if let Some(path) = official {
        sources.extend(
            path.canonicalize()
                .ok()
                .filter(|path| official_has_game(path))
                .map(Source::Official),
        );
    } else if let Some(appdata) = appdata {
        let mut instances: Vec<_> = fs::read_dir(appdata.join("PrismLauncher/instances"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.path().canonicalize().ok())
            .filter_map(|path| Some((prism_game(&path)?, path)))
            .collect();
        instances.sort();
        instances.dedup();
        sources.extend(instances.into_iter().map(|(_, path)| Source::Prism(path)));
        sources.extend(
            appdata
                .join(".minecraft")
                .canonicalize()
                .ok()
                .filter(|path| official_has_game(path))
                .map(Source::Official),
        );
    }
    if sources.is_empty() && (prism.is_some() || official.is_some()) {
        return Err(PlayError::MissingGame);
    }
    Ok(sources)
}

fn java_version(home: &Path) -> Option<Vec<u64>> {
    let release = fs::read_to_string(home.join("release")).ok()?;
    let version = release
        .lines()
        .find_map(|line| line.strip_prefix("JAVA_VERSION=\"")?.strip_suffix('"'))?;
    if !version.as_bytes().first()?.is_ascii_digit() {
        return None;
    }
    version
        .split(|ch: char| !ch.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse().ok())
        .collect()
}

fn java_executable(home: &Path) -> PathBuf {
    home.join("bin")
        .join(format!("java{}", env::consts::EXE_SUFFIX))
}

fn managed_java(root: &Path) -> Vec<PathBuf> {
    let mut folders = vec![root.to_path_buf()];
    let mut candidates = Vec::new();
    while let Some(home) = folders.pop() {
        if java_executable(&home).is_file() {
            if let Some(version) = java_version(&home).filter(|version| version[0] == JAVA_MAJOR) {
                candidates.push((version, home.clone()));
            }
        }
        folders.extend(
            fs::read_dir(&home)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .map(|entry| entry.path()),
        );
    }
    candidates.sort_by(|a, b| b.cmp(a));
    candidates.into_iter().map(|(_, home)| home).collect()
}

fn discover_java(
    sources: &[Source],
    appdata: Option<&Path>,
    localappdata: Option<&Path>,
) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for source in sources {
        if let Source::Prism(instance) = source {
            if let Some(root) = prism_root(instance) {
                let java = root.join("java");
                if !roots.contains(&java) {
                    roots.push(java);
                }
            }
        }
    }
    for root in [
        appdata.map(|p| p.join("PrismLauncher/java")),
        appdata.map(|p| p.join(".minecraft/runtime")),
        localappdata.map(|p| p.join(STORE_RUNTIME)),
    ]
    .into_iter()
    .flatten()
    {
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    roots.iter().flat_map(|root| managed_java(root)).collect()
}

fn local_command(program: &Path, bundle: &Path, java: Option<&Path>) -> Command {
    let mut command = Command::new(program);
    command.current_dir(bundle);
    for name in [
        "HORIZON_SERVER_JAR",
        "HORIZON_MINECRAFT_DIR",
        "HORIZON_SESSION_FILE",
    ] {
        command.env_remove(name);
    }
    if let Some(java) = java {
        command.env("JAVA_HOME", java);
    }
    command
}

fn prepare_command(
    program: &Path,
    bundle: &Path,
    resources: &Path,
    source: Option<&Source>,
    java: Option<&Path>,
) -> Command {
    let mut command = local_command(program, bundle, java);
    command
        .args(["--prepare", "--complete", "--root"])
        .arg(bundle);
    if let Some(source) = source {
        let (source_flag, source_path) = source.prepare_arg();
        command.arg(source_flag).arg(source_path);
    }
    command.arg("--output").arg(resources).stdin(Stdio::null());
    if let Some(java) = java {
        command.arg("--java-home").arg(java);
    }
    command
}

fn client_command(
    program: &Path,
    bundle: &Path,
    java: Option<&Path>,
    server: &str,
    who: Who,
) -> Command {
    let mut command = local_command(program, bundle, java);
    if java.is_none() {
        command.env_remove("JAVA_HOME");
    }
    crate::backend::apply_noelcraft_client_env(&mut command, bundle, Some(server));
    command
        .env("HORIZON_COSMETICS", "0")
        .env_remove("HORIZON_COSMETICS_API")
        .env_remove("HORIZON_COSMETICS_LOCAL")
        .env_remove("HORIZON_MIXED_PROVIDERS");
    match who {
        // The mixed proxy only answers for Ely.by: a Microsoft session keeps the ordinary
        // services, so the variable an outer launcher set has to go.
        Who::Microsoft => {
            command.env_remove("HORIZON_API_DISCOVERY");
        }
        Who::Ely | Who::Nobody => {
            command.env("HORIZON_API_DISCOVERY", "ely.by");
        }
    }
    command
}

/// Prepares from the first of `sources` that works. Every one failing is a preparation error,
/// in horizon-prepare's own words: the game files are there, so they are not what is missing.
fn prepare_first<T>(
    sources: &[Source],
    mut prepare: impl FnMut(&Source) -> Result<T, String>,
) -> Result<T, PlayError> {
    let mut failures = Vec::new();
    for source in sources {
        match prepare(source) {
            Ok(result) => return Ok(result),
            Err(error) => failures.push((source.prepare_arg().1.display().to_string(), error)),
        }
    }
    Err(PlayError::Prepare(match failures.as_slice() {
        [(_, error)] => error.clone(),
        _ => failures
            .iter()
            .map(|(source, error)| format!("{source}: {error}"))
            .collect::<Vec<_>>()
            .join("\n"),
    }))
}

/// Whether `bundle`'s resources are complete and current for its preparer (`horizon-prepare
/// --check`: no Java, no game files, the freshness stamp the last preparation wrote). Then Play
/// starts the game at once; a new version has its own, empty resources and always prepares.
fn prepared(prepare: &Path, bundle: &Path, resources: &Path) -> bool {
    let mut command = local_command(prepare, bundle, None);
    command
        .args(["--check", "--root"])
        .arg(bundle)
        .arg("--output")
        .arg(resources)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    crate::process::hide_console(&mut command);
    command.status().is_ok_and(|status| status.success())
}

/// Runs horizon-prepare's `command`. With `progress` it reads `--progress json`: each fraction
/// goes to `progress`, its messages to the launcher's error output, and a failure is its last
/// `error`; without, it writes to the terminal as it is.
fn run_prepare(mut command: Command, progress: Option<&dyn Fn(f32)>) -> Result<(), String> {
    let started = |e: std::io::Error| {
        trf(
            "Could not start horizon-prepare: {error}",
            &[("error", &e.to_string())],
        )
    };
    let Some(progress) = progress else {
        let status = command.status().map_err(started)?;
        return match status.success() {
            true => Ok(()),
            false => Err(format!("horizon-prepare ({status})")),
        };
    };
    command.args(["--progress", "json"]).stdout(Stdio::piped());
    crate::process::hide_console(&mut command);
    let mut child = command.spawn().map_err(started)?;
    let mut error = None;
    if let Some(out) = child.stdout.take() {
        use std::io::BufRead;
        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            let value: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
            if let Some(fraction) = value["fraction"].as_f64() {
                progress(fraction as f32);
            } else if let Some(text) = value["error"].as_str() {
                error = Some(text.to_owned());
            } else if let Some(text) = value["message"].as_str() {
                eprintln!("horizon-prepare: {text}");
            } else {
                eprintln!("{line}");
            }
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    match status.success() {
        true => Ok(()),
        false => Err(error.unwrap_or_else(|| format!("horizon-prepare ({status})"))),
    }
}

/// Reuses ready resources or prepares them from the first working local source. With no
/// detected source, `authorize_download` decides: a Microsoft account must own the game, an
/// Ely.by one always may.
fn ensure_prepared(
    prepare: &Path,
    bundle: &Path,
    resources: &Path,
    sources: Result<Vec<Source>, PlayError>,
    java_for: impl FnOnce(&[Source]) -> Result<Option<PathBuf>, String>,
    authorize_download: impl FnOnce() -> Result<(), PlayError>,
    progress: Option<&dyn Fn(f32)>,
) -> Result<(), PlayError> {
    if prepared(prepare, bundle, resources) {
        return Ok(());
    }
    let sources = sources?;
    if sources.is_empty() {
        authorize_download()?;
    }
    let java = java_for(&sources).map_err(PlayError::Prepare)?;
    let prepare_from = |source: Option<&Source>| {
        let command = prepare_command(prepare, bundle, resources, source, java.as_deref());
        run_prepare(command, progress)
    };
    if sources.is_empty() {
        prepare_from(None).map_err(PlayError::Prepare)?;
    } else {
        prepare_first(&sources, |source| prepare_from(Some(source)))?;
    }
    Ok(())
}

pub fn server_address(text: &str) -> Result<String, String> {
    let valid = text.rsplit_once(':').is_some_and(|(host, port)| {
        let dns = host.len() <= 253
            && host
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            && file_part(host);
        let ipv6 = host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .is_some_and(|host| host.parse::<Ipv6Addr>().is_ok());
        (dns || ipv6)
            && (1..=5).contains(&port.len())
            && port.bytes().all(|b| b.is_ascii_digit())
            && port.parse::<u16>().is_ok_and(|port| port != 0)
    });
    valid
        .then(|| text.to_owned())
        .ok_or_else(|| tr("Indiquez HOST:PORT ou [IPv6]:PORT.").into())
}

pub fn play(
    bundle: &Path,
    prism_instance: Option<&Path>,
    minecraft: Option<&Path>,
    java_override: Option<&Path>,
    server: &str,
) -> Result<i32, String> {
    let bundle = bundle
        .canonicalize()
        .map_err(|_| tr("Indiquez le dossier extrait du client Noelcraft avec --bundle DIR."))?;
    let game_dir = bundle.join(".local/ely-player");
    play_in(
        &bundle,
        prism_instance,
        minecraft,
        java_override,
        server,
        &game_dir,
        Who::Ely,
        None,
    )
    .map_err(|error| error.to_string())
}

/// Whether `dir` holds a Noelcraft client [`play_in`] can start: its two programs and its
/// research lock.
pub fn is_client_folder(dir: &Path) -> bool {
    let suffix = env::consts::EXE_SUFFIX;
    dir.join(format!("horizon-prepare{suffix}")).is_file()
        && dir.join(format!("horizon-client{suffix}")).is_file()
        && dir.join("research-lock.json").is_file()
}

/// [`play`] on an already resolved folder: a Noelcraft version the launcher installed
/// (`noelcraft-vX.Y.Z`), played with the same handoff, its game files in `game_dir`. With
/// `progress`, a preparation reports how far it is, and its failure in its own words.
#[allow(clippy::too_many_arguments)]
pub fn play_in(
    bundle: &Path,
    prism_instance: Option<&Path>,
    minecraft: Option<&Path>,
    java_override: Option<&Path>,
    server: &str,
    game_dir: &Path,
    who: Who,
    progress: Option<&dyn Fn(f32)>,
) -> Result<i32, PlayError> {
    play_in_with_java(
        bundle,
        prism_instance,
        minecraft,
        java_override,
        server,
        game_dir,
        who,
        progress,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn play_in_with_java(
    bundle: &Path,
    prism_instance: Option<&Path>,
    minecraft: Option<&Path>,
    java_override: Option<&Path>,
    server: &str,
    game_dir: &Path,
    who: Who,
    progress: Option<&dyn Fn(f32)>,
    runtime: Option<&crate::noelcraft_java::Interaction>,
) -> Result<i32, PlayError> {
    play_with_session(
        bundle,
        prism_instance,
        minecraft,
        java_override,
        server,
        game_dir,
        who,
        progress,
        runtime,
        handoff,
    )
}

#[allow(clippy::too_many_arguments)]
fn play_with_session(
    bundle: &Path,
    prism_instance: Option<&Path>,
    minecraft: Option<&Path>,
    java_override: Option<&Path>,
    server: &str,
    game_dir: &Path,
    who: Who,
    progress: Option<&dyn Fn(f32)>,
    runtime: Option<&crate::noelcraft_java::Interaction>,
    session_for: impl Fn(Who) -> Result<Value, PlayError>,
) -> Result<i32, PlayError> {
    let suffix = env::consts::EXE_SUFFIX;
    let prepare = bundle.join(format!("horizon-prepare{suffix}"));
    let client = bundle.join(format!("horizon-client{suffix}"));
    let lock = metadata(&bundle.join("research-lock.json"));
    if !is_client_folder(bundle) {
        return Err(
            tr("Indiquez le dossier extrait du client Noelcraft avec --bundle DIR.").into(),
        );
    }
    let pinned = &lock["minecraft"];
    if pinned["version"] != VERSION || pinned["java_major"].as_u64() != Some(JAVA_MAJOR) {
        return Err(tr("Cette archive Noelcraft doit cibler Minecraft 26.3 et Java 25.").into());
    }
    let appdata = env::var_os("APPDATA")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let localappdata = env::var_os("LOCALAPPDATA")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let sources = game_sources(prism_instance, minecraft, appdata.as_deref());

    let resources = bundle.join(".local/ely-resources");
    ensure_prepared(
        &prepare,
        bundle,
        &resources,
        sources,
        |sources| {
            let candidates = || {
                let mut candidates = Vec::new();
                if let Some(home) = java_override {
                    candidates.push(home.to_path_buf());
                }
                candidates.extend(
                    env::var_os("JAVA_HOME")
                        .filter(|p| !p.is_empty())
                        .map(PathBuf::from),
                );
                candidates.extend(discover_java(
                    sources,
                    appdata.as_deref(),
                    localappdata.as_deref(),
                ));
                candidates.extend(
                    crate::java::mojang_runtimes(&crate::java::runtimes_dir())
                        .into_iter()
                        .map(|r| r.home),
                );
                candidates
            };
            let home = crate::noelcraft_java::resolve(bundle, candidates, runtime)?;
            if let Some(ui) = runtime {
                (ui.report)(crate::noelcraft_java::Stage::Prepare);
            }
            Ok(Some(home))
        },
        || match who {
            // The owner gate still refuses a Microsoft account that does not own the game, in
            // its own words; it is the only identity that can prove ownership.
            Who::Microsoft => session_for(who).map(drop),
            // An Ely.by account proves no ownership of its own: the game is downloaded for it
            // all the same, and a dead session is reported by the handoff that follows.
            Who::Ely | Who::Nobody => Ok(()),
        },
        progress,
    )?;
    fs::create_dir_all(game_dir).map_err(|e| e.to_string())?;

    // Renew the session for handoff after a potentially long preparation.
    let session = session_for(who)?;
    if let Some(ui) = runtime {
        (ui.report)(crate::noelcraft_java::Stage::Launch);
    }
    let mut command = client_command(&client, bundle, None, server, who);
    command
        .arg("--session-stdin")
        .arg("--resources")
        .arg(resources)
        .arg("--game-dir")
        .arg(game_dir)
        .arg("--home")
        .arg(game_dir)
        .arg("--server")
        .arg(server);
    Ok(run_client(command, bundle, &session)?)
}

/// The session the game starts with, for the identity that plays: Ely.by's own credential, or
/// the Microsoft account the owner gate just renewed. Both go on the game's input
/// (`--session-stdin`), so no file with a token is left behind.
pub fn handoff(who: Who) -> Result<serde_json::Value, PlayError> {
    match who {
        Who::Ely | Who::Nobody => super::refresh()
            .map_err(|error| match super::needs_sign_in(&error) {
                true => PlayError::SignIn,
                false => PlayError::Other(error),
            })
            .map(|credential| credential.game_session()),
        Who::Microsoft => crate::account::session_for_game_as_microsoft(),
    }
}

/// Whether the game in `dir` can lease its own folder where it is. On Unix the holder leases a
/// game folder outside the launcher's data only once it is marked complete (`.installed`, which
/// an install writes); Windows starts the game from a staged copy instead.
pub fn leasable_in_place(dir: &Path) -> bool {
    cfg!(not(unix)) || dir.join(".installed").is_file()
}

/// `command`, Horizon's own game from `bundle`, made ready the way the ordinary Play makes it
/// (`backend::client_command`, `launch::wrap`, `backend::spawn`): marked as Horizon's, its own
/// command recorded before anything wraps it (`run_leases::snapshot`), and its folders leased.
/// Without the record `run_leases::spawn` starts it outside the holder, unregistered, and the
/// game refuses with exit 78 (`holder::acquire`). The guard has to live until the game ends.
fn launchable(
    mut command: Command,
    bundle: &Path,
) -> Result<(Command, crate::backend::RuntimeGuard), String> {
    crate::run_leases::mark(&mut command, bundle);
    let command = crate::launch::wrap(command, &crate::launch::Launch::default())?;
    let (mut command, leases) = crate::backend::prepare_command(command)?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    crate::process::hide_console(&mut command);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Ok((command, leases))
}

/// What a refusing game printed last (`Horizon: …` on its error output, `holder::acquire`).
const REFUSAL_PREFIX: &str = "Horizon: ";

/// Starts the client `command` from `bundle` (see [`launchable`]), hands it `session` on its
/// input and waits for it. Its output goes to the launcher's error output; when it refuses its
/// folders (exit 78) the error is the refusal it printed, which says what to do.
fn run_client(
    command: Command,
    bundle: &Path,
    session: &impl serde::Serialize,
) -> Result<i32, String> {
    let (mut command, _leases) = launchable(command, bundle)?;
    let direct = crate::refusals::runs_horizon_directly(&command);
    let mut game = crate::backend::spawn_piped(&mut command)?;
    let refusal = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
    let readers: Vec<_> = [
        game.stdout
            .take()
            .map(|out| Box::new(out) as Box<dyn std::io::Read + Send>),
        game.stderr
            .take()
            .map(|err| Box::new(err) as Box<dyn std::io::Read + Send>),
    ]
    .into_iter()
    .flatten()
    .map(|stream| {
        let refusal = refusal.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(stream)
                .lines()
                .map_while(Result::ok)
            {
                eprintln!("{line}");
                if let Some(text) = line.strip_prefix(REFUSAL_PREFIX) {
                    if let Ok(mut last) = refusal.lock() {
                        *last = Some(text.to_owned());
                    }
                }
            }
        })
    })
    .collect();
    let sent = game
        .stdin
        .take()
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::BrokenPipe))
        .and_then(|mut stdin| serde_json::to_writer(&mut stdin, session).map_err(Into::into));
    if sent.is_err() {
        let _ = game.kill();
        let _ = game.wait();
        return Err(tr("Could not send the Ely.by session to Noelcraft").into());
    }
    let status = game.wait().map_err(|e| e.to_string())?;
    for reader in readers {
        let _ = reader.join();
    }
    if !status.success() {
        let exit = crate::refusals::exit_error(direct, status);
        if exit.leases_refused {
            let printed = refusal.lock().ok().and_then(|mut last| last.take());
            return Err(printed.unwrap_or(exit.text));
        }
    }
    #[cfg(unix)]
    {
        crate::process::supervisor::exit_code(status).map_err(|e| e.to_string())
    }
    #[cfg(not(unix))]
    {
        Ok(status.code().unwrap_or(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    fn put(root: &Path, name: &str, data: &str) {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    fn game_fixture(appdata: &Path) -> (PathBuf, PathBuf, PathBuf) {
        let official = appdata.join(".minecraft");
        let prism = appdata.join("PrismLauncher");
        let instance = prism.join("instances/Vanilla");
        for root in [&official, &prism] {
            fs::create_dir_all(root.join("libraries")).unwrap();
            fs::create_dir_all(root.join("assets/objects")).unwrap();
            put(root, "assets/indexes/test.json", "{}");
        }
        put(
            &official,
            "versions/26.3/26.3.json",
            r#"{"id":"26.3","assetIndex":{"id":"test"}}"#,
        );
        put(&official, "versions/26.3/26.3.jar", "");
        put(
            &instance,
            "mmc-pack.json",
            r#"{"components":[{"uid":"net.minecraft","version":"26.3"}]}"#,
        );
        put(
            &prism,
            "meta/net.minecraft/26.3.json",
            r#"{"assetIndex":{"id":"test"},"mainJar":{"name":"com.mojang:minecraft:26.3:client"}}"#,
        );
        put(
            &prism,
            "libraries/com/mojang/minecraft/26.3/minecraft-26.3-client.jar",
            "",
        );
        (official, prism, instance)
    }

    fn java_fixture(home: &Path, release: &str) {
        put(home, &format!("bin/java{}", env::consts::EXE_SUFFIX), "");
        put(home, "release", &format!("JAVA_VERSION=\"{release}\"\n"));
    }

    #[test]
    fn prism_wins_then_official_and_an_invalid_override_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let appdata = tmp.path().canonicalize().unwrap();
        let (official, prism, instance) = game_fixture(&appdata);
        assert_eq!(
            game_sources(None, None, Some(&appdata)).unwrap(),
            vec![
                Source::Prism(instance.clone()),
                Source::Official(official.clone())
            ]
        );
        assert_eq!(
            game_sources(None, Some(&official), Some(&appdata)).unwrap(),
            vec![Source::Official(official.clone())]
        );

        fs::remove_file(prism.join("assets/indexes/test.json")).unwrap();
        assert_eq!(
            game_sources(None, None, Some(&appdata)).unwrap(),
            vec![Source::Official(official)]
        );
        assert_eq!(
            game_sources(Some(&instance), None, Some(&appdata)),
            Err(PlayError::MissingGame)
        );
    }

    #[test]
    fn java_prefers_the_pinned_major_then_the_newest_build() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for (name, release) in [("a", "25.0.2"), ("b", "25.0.10"), ("c", "26"), ("d", "21")] {
            java_fixture(&root.join(name), release);
        }
        assert_eq!(managed_java(&root), vec![root.join("b"), root.join("a")]);
    }

    #[test]
    fn ely_client_disables_cosmetics_and_clears_overrides() {
        let bundle = tempfile::tempdir().unwrap();
        fs::write(
            bundle.path().join("noelcraft.json"),
            r#"{"server":"play.example:25565","mixed_servers":["lan.example:25576"]}"#,
        )
        .unwrap();
        let command = client_command(
            Path::new("horizon-client"),
            bundle.path(),
            None,
            "play.example:25565",
            Who::Ely,
        );
        let overrides: std::collections::BTreeMap<_, _> = command.get_envs().collect();
        assert_eq!(
            overrides.get(OsStr::new("HORIZON_API_DISCOVERY")),
            Some(&Some(OsStr::new("ely.by")))
        );
        assert_eq!(
            overrides.get(OsStr::new("HORIZON_COSMETICS")),
            Some(&Some(OsStr::new("0")))
        );
        assert_eq!(
            overrides.get(OsStr::new("HORIZON_MIXED_CLIENT")),
            Some(&Some(OsStr::new("play.example:25565,lan.example:25576")))
        );
        for name in [
            "HORIZON_COSMETICS_API",
            "HORIZON_COSMETICS_LOCAL",
            "HORIZON_SESSION_FILE",
            "HORIZON_MIXED_PROVIDERS",
        ] {
            assert_eq!(overrides.get(OsStr::new(name)), Some(&None), "{name}");
        }
    }

    /// An Ely.by session keeps the mixed proxy. A Microsoft one goes to the ordinary services:
    /// the proxy would refuse its join, and an `HORIZON_API_DISCOVERY` inherited from an outer
    /// launcher would keep it pointed there, so it is cleared for that identity only.
    #[test]
    fn a_microsoft_session_leaves_the_ely_by_proxy() {
        let build = |who| {
            let command = client_command(
                Path::new("horizon-client"),
                Path::new("."),
                None,
                "play.example:25565",
                who,
            );
            let envs: std::collections::HashMap<_, _> = command.get_envs().collect();
            envs.get(OsStr::new("HORIZON_API_DISCOVERY"))
                .copied()
                .flatten()
                .map(|v| v.to_string_lossy().into_owned())
        };
        assert_eq!(build(Who::Ely).as_deref(), Some("ely.by"));
        assert_eq!(build(Who::Microsoft), None);
    }

    #[test]
    fn official_java_roots_and_preparer_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let appdata = root.join("Roaming");
        let localappdata = root.join("Local");
        let source = Source::Official(appdata.join(".minecraft"));
        let discover = || {
            discover_java(
                std::slice::from_ref(&source),
                Some(&appdata),
                Some(&localappdata),
            )
        };
        assert!(discover().is_empty());
        let program = Path::new("horizon-prepare");
        let resources = root.join("resources");
        let command = prepare_command(program, &root, &resources, Some(&source), None);
        assert!(!command.get_args().any(|arg| arg == "--java-home"));
        assert_eq!(
            command.get_envs().find(|(name, _)| *name == "JAVA_HOME"),
            None
        );

        let store = localappdata
            .join(STORE_RUNTIME)
            .join("component/windows-x64/component");
        java_fixture(&store, "25.0.1");
        assert_eq!(
            discover_java(&[], Some(&appdata), Some(&localappdata)),
            vec![store.clone()]
        );
        assert_eq!(discover(), vec![store.clone()]);
        let official = appdata.join(".minecraft/runtime/component/windows-x64/component");
        java_fixture(&official, "25.0.2");
        assert_eq!(discover(), vec![official.clone(), store]);
        let command = prepare_command(program, &root, &resources, Some(&source), Some(&official));
        assert!(command
            .get_args()
            .collect::<Vec<_>>()
            .windows(2)
            .any(|pair| pair[0] == "--java-home" && pair[1] == official.as_os_str()));
        assert_eq!(
            command.get_envs().find(|(name, _)| *name == "JAVA_HOME"),
            Some((OsStr::new("JAVA_HOME"), Some(official.as_os_str())))
        );
    }

    #[test]
    fn preparation_prefers_vanilla_and_retries_through_official() {
        let tmp = tempfile::tempdir().unwrap();
        let appdata = tmp.path().canonicalize().unwrap();
        let (official, prism, vanilla) = game_fixture(&appdata);
        let modded = prism.join("instances/A Fabric");
        put(
            &modded,
            "mmc-pack.json",
            r#"{"components":[{"uid":"net.minecraft","version":"26.3"},{"uid":"net.fabricmc.fabric-loader"}]}"#,
        );

        let sources = game_sources(None, None, Some(&appdata)).unwrap();
        assert_eq!(
            sources,
            vec![
                Source::Prism(vanilla.clone()),
                Source::Prism(modded.clone()),
                Source::Official(official.clone()),
            ]
        );
        let mut attempted = Vec::new();
        let prepared = prepare_first(&sources, |source| {
            attempted.push(source.prepare_arg().1.to_path_buf());
            match source {
                Source::Prism(_) => Err("fixture preparation failed".into()),
                Source::Official(_) => Ok("official"),
            }
        })
        .unwrap();
        assert_eq!(prepared, "official");
        assert_eq!(attempted, vec![vanilla, modded.clone(), official]);

        let explicit = game_sources(Some(&modded), None, Some(&appdata)).unwrap();
        assert_eq!(explicit, vec![Source::Prism(modded)]);
        let error = prepare_first(&explicit, |_| {
            Err::<(), _>("fixture preparation failed".into())
        })
        .unwrap_err();
        assert_eq!(
            error,
            PlayError::Prepare("fixture preparation failed".into())
        );
    }

    /// A stand-in for `horizon-client` in `bundle`: a script that exits `code` after printing
    /// `printed` on its error output, or 3 when it was not started as Horizon's own game from its
    /// folder, or did not get the session on its input.
    #[cfg(unix)]
    fn fake_client(bundle: &Path, code: i32, printed: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let client = bundle.join("horizon-client");
        let script = format!(
            "#!/bin/sh\n\
             [ \"$HORIZON_RUNTIME_SOURCE\" = \"{bundle}\" ] || exit 3\n\
             [ \"$(pwd -P)\" = \"{bundle}\" ] || exit 3\n\
             grep -q '\"fixture-session\"' || exit 3\n\
             printf '%s\\n' '{printed}' >&2\n\
             exit {code}\n",
            bundle = bundle.display()
        );
        fs::write(&client, script).unwrap();
        fs::set_permissions(&client, fs::Permissions::from_mode(0o755)).unwrap();
        client
    }

    /// A stand-in for `horizon-prepare` in `bundle`: `--check` passes once `ready` is there;
    /// a preparation writes `ready` and reports its progress, or fails as `failure` says.
    #[cfg(unix)]
    fn fake_preparer(bundle: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let prepare = bundle.join("horizon-prepare");
        let script = format!(
            "#!/bin/sh\n\
             dir=\"{bundle}\"\n\
             if [ \"$1\" = --check ]; then [ -f \"$dir/ready\" ]; exit $?; fi\n\
             echo prepared >> \"$dir/runs\"\n\
             printf '%s\\n' \"$@\" > \"$dir/args\"\n\
             if [ -f \"$dir/failure\" ]; then printf '{{\"error\": \"%s\"}}\\n' \"$(cat \"$dir/failure\")\"; exit 1; fi\n\
             echo '{{\"message\": \"Exporting\"}}'\n\
             echo '{{\"fraction\": 0.500}}'\n\
             touch \"$dir/ready\"\n\
             echo '{{\"fraction\": 1.000}}'\n",
            bundle = bundle.display()
        );
        fs::write(&prepare, script).unwrap();
        fs::set_permissions(&prepare, fs::Permissions::from_mode(0o755)).unwrap();
        prepare
    }

    /// Play prepares only when `--check` says the resources are not ready, shows how far the
    /// preparation is, and says why it failed in the preparer's words. An explicitly requested local source must be usable.
    #[cfg(unix)]
    #[test]
    fn play_prepares_only_when_the_check_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let bundle = tmp.path().canonicalize().unwrap();
        let prepare = fake_preparer(&bundle);
        let resources = bundle.join(".local/ely-resources");
        let source = || Ok(vec![Source::Official(bundle.join(".minecraft"))]);
        let runs = || {
            fs::read_to_string(bundle.join("runs"))
                .unwrap_or_default()
                .lines()
                .count()
        };
        let fractions = std::cell::RefCell::new(Vec::new());
        let progress = |done: f32| fractions.borrow_mut().push(done);

        assert_eq!(
            ensure_prepared(
                &prepare,
                &bundle,
                &resources,
                game_sources(Some(&bundle.join("missing")), None, None),
                |_| Ok(None),
                || panic!("local or already prepared"),
                Some(&progress)
            ),
            Err(PlayError::MissingGame)
        );
        fs::write(bundle.join("failure"), "no Java 25").unwrap();
        assert_eq!(
            ensure_prepared(
                &prepare,
                &bundle,
                &resources,
                source(),
                |_| Ok(None),
                || panic!("local or already prepared"),
                Some(&progress)
            ),
            Err(PlayError::Prepare("no Java 25".into()))
        );
        fs::remove_file(bundle.join("failure")).unwrap();
        assert_eq!(
            ensure_prepared(
                &prepare,
                &bundle,
                &resources,
                source(),
                |_| Ok(None),
                || panic!("local or already prepared"),
                Some(&progress)
            ),
            Ok(())
        );
        assert_eq!(runs(), 2);
        assert_eq!(*fractions.borrow(), [0.5, 1.0]);

        // Ready: the next Play starts without preparing, even with the game gone from here.
        assert_eq!(
            ensure_prepared(
                &prepare,
                &bundle,
                &resources,
                Err(PlayError::MissingGame),
                |_| panic!("ready resources need no Java"),
                || panic!("local or already prepared"),
                Some(&progress)
            ),
            Ok(())
        );
        assert_eq!(runs(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_fresh_install_downloads_once_its_identity_may() {
        let tmp = tempfile::tempdir().unwrap();
        let bundle = tmp.path().canonicalize().unwrap();
        let prepare = fake_preparer(&bundle);
        let run = |permission: Result<(), PlayError>| {
            ensure_prepared(
                &prepare,
                &bundle,
                &bundle.join(".local/ely-resources"),
                game_sources(None, None, Some(&bundle)),
                |_| Ok(None),
                || permission,
                Some(&|_| {}),
            )
        };

        assert_eq!(run(Err(PlayError::NotOwner)), Err(PlayError::NotOwner));
        assert!(!bundle.join("runs").exists());

        fs::write(bundle.join("failure"), "no Java 25").unwrap();
        assert_eq!(run(Ok(())), Err(PlayError::Prepare("no Java 25".into())));
        fs::remove_file(bundle.join("failure")).unwrap();
        assert_eq!(run(Ok(())), Ok(()));
        let args = fs::read_to_string(bundle.join("args")).unwrap();
        assert!(args.lines().any(|arg| arg == "--prepare"));
        assert!(args.lines().any(|arg| arg == "--complete"));
        assert!(!args
            .lines()
            .any(|arg| matches!(arg, "--prism-dir" | "--official-local" | "--no-download")));
        assert!(bundle.join("ready").is_file());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn both_accounts_prepare_then_start_again_without_java() {
        use crate::noelcraft_java::{Interaction, Stage};
        use std::{cell::Cell, os::unix::fs::PermissionsExt, sync::atomic::AtomicBool};
        for who in [Who::Microsoft, Who::Ely] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            let bundle = root.join("bundle");
            put(
                &bundle,
                "research-lock.json",
                r#"{"minecraft":{"version":"26.3","java_major":25}}"#,
            );
            fake_client(&bundle, 0, "started");
            fake_preparer(&bundle);
            fs::create_dir_all(bundle.join(".local/ely-resources")).unwrap();
            let jdk = root.join("Java 25");
            put(&jdk, "lib/tzdb.dat", "fixture");
            for (name, version) in [("java", "openjdk version 25"), ("javac", "javac 25")] {
                put(
                    &jdk,
                    &format!("bin/{name}"),
                    &format!("#!/bin/sh\necho '{version}'\n"),
                );
                fs::set_permissions(
                    jdk.join("bin").join(name),
                    fs::Permissions::from_mode(0o755),
                )
                .unwrap();
            }
            let source = (who == Who::Ely).then(|| game_fixture(&root).0);
            let sessions = Cell::new(0);
            let searches = Cell::new(0);
            let ui = Interaction {
                confirm: &|_| panic!("compatible runtime already configured"),
                report: &|step| {
                    if matches!(step, Stage::Search) {
                        searches.set(searches.get() + 1)
                    }
                },
                cancel: &AtomicBool::new(false),
            };
            let play = || {
                play_with_session(
                    &bundle,
                    None,
                    source.as_deref(),
                    Some(&jdk),
                    "localhost:25565",
                    &root.join("player"),
                    who,
                    None,
                    Some(&ui),
                    |identity| {
                        assert_eq!(identity, who);
                        sessions.set(sessions.get() + 1);
                        Ok(serde_json::json!({"accessToken":"fixture-session"}))
                    },
                )
            };
            assert_eq!(play(), Ok(0));
            let args = fs::read_to_string(bundle.join("args")).unwrap();
            assert!(args.lines().any(|arg| arg == jdk.to_str().unwrap()));
            assert_eq!(
                args.lines().any(|arg| arg == "--official-local"),
                who == Who::Ely
            );
            assert_eq!(sessions.get(), if who == Who::Microsoft { 2 } else { 1 });
            fs::remove_dir_all(&jdk).unwrap();
            assert_eq!(play(), Ok(0));
            assert_eq!(searches.get(), 1);
            assert_eq!(
                fs::read_to_string(bundle.join("runs")).unwrap(),
                "prepared\n"
            );
        }
    }

    /// The Ely.by Play starts the client as the ordinary Play does: marked as Horizon's own game
    /// from its folder, its command recorded for the holder, the session on its input. A lease
    /// refusal (exit 78) reads as what the game printed, which says what to do.
    #[cfg(unix)]
    #[test]
    fn the_client_starts_as_horizon_and_a_refusal_reads_as_printed() {
        let tmp = tempfile::tempdir().unwrap();
        let bundle = tmp.path().canonicalize().unwrap().join("bundle");
        fs::create_dir(&bundle).unwrap();
        let command = |client: &Path| {
            let mut command = local_command(client, &bundle, None);
            command.arg("--home").arg(&bundle);
            command
        };
        let session = serde_json::json!({"accessToken": "fixture-session"});

        let client = fake_client(&bundle, 0, "started");
        let (prepared, _leases) = launchable(command(&client), &bundle).unwrap();
        assert!(crate::refusals::runs_horizon_directly(&prepared));
        assert_eq!(run_client(command(&client), &bundle, &session), Ok(0));

        let refusal = "/data/noelcraft-player is being cleaned up by the launcher. Wait for it to finish, then start Horizon again.";
        let client = fake_client(&bundle, 78, &format!("Horizon: {refusal}"));
        assert_eq!(
            run_client(command(&client), &bundle, &session),
            Err(refusal.to_owned())
        );
    }
}
