//! Java provisioned for the resource exporters on the Noelcraft Play worker.
use crate::{
    downloads,
    i18n::{tr, trf},
};
use horizon_platform::prepare::{exporters, java};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

mod archive;

pub enum Stage {
    Search,
    Download {
        bytes: u64,
        total: u64,
        bytes_per_second: f64,
    },
    Verify,
    Extract,
    Probe,
    Prepare,
    Launch,
}
pub struct Interaction<'a> {
    pub confirm: &'a dyn Fn(&str) -> bool,
    pub report: &'a dyn Fn(Stage),
    pub cancel: &'a AtomicBool,
}

#[derive(Deserialize)]
struct Release {
    binary: Binary,
    version: Version,
    vendor: String,
}
#[derive(Deserialize)]
struct Version {
    major: u32,
    openjdk_version: String,
}
#[derive(Deserialize)]
struct Binary {
    os: String,
    architecture: String,
    image_type: String,
    jvm_impl: String,
    package: Package,
}
#[derive(Deserialize)]
struct Package {
    link: String,
    checksum: String,
    size: u64,
}

fn metadata(compiler: bool) -> Result<Release, String> {
    let os = match std::env::consts::OS {
        "macos" => "mac",
        "linux" => "linux",
        "windows" => "windows",
        _ => return Err(tr("Temurin does not support this operating system.").into()),
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "x86" => "x32",
        "aarch64" => "aarch64",
        "arm" => "arm",
        "s390x" => "s390x",
        "riscv64" => "riscv64",
        _ => return Err(tr("Temurin does not support this CPU architecture.").into()),
    };
    let image = if compiler { "jdk" } else { "jre" };
    let url = format!("https://api.adoptium.net/v3/assets/latest/25/hotspot?architecture={arch}&os={os}&image_type={image}&vendor=eclipse");
    let bytes = downloads::get_bytes(&url)?;
    let releases: Vec<Release> = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    releases
        .into_iter()
        .find(|r| {
            let p = &r.binary.package;
            r.vendor == "eclipse"
                && r.version.major == 25
                && r.binary.os == os
                && r.binary.architecture == arch
                && r.binary.image_type == image
                && r.binary.jvm_impl == "hotspot"
                && (1..=1024 * 1024 * 1024).contains(&p.size)
                && p.checksum.len() == 64
                && p.checksum.bytes().all(|c| c.is_ascii_hexdigit())
                && p.link.starts_with("https://")
        })
        .ok_or_else(|| {
            trf(
                "No compatible Temurin 25 archive is available for {os}/{arch}.",
                &[("os", os), ("arch", arch)],
            )
        })
}
fn home(tree: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        tree.join("Contents/Home")
    } else {
        tree.to_owned()
    }
}
fn local(root: &Path, compiler: bool) -> Option<PathBuf> {
    fs::read_dir(root)
        .ok()?
        .flatten()
        .filter(|e| {
            e.file_name().to_string_lossy().starts_with("installed-")
                && e.file_type().is_ok_and(|t| t.is_dir())
        })
        .map(|e| home(&e.path()))
        .find(|h| java::compatible_home(h, 25, compiler))
}
pub(crate) fn resolve(
    bundle: &Path,
    preferred: impl FnOnce() -> Vec<PathBuf>,
    ui: Option<&Interaction>,
) -> Result<PathBuf, String> {
    let root = crate::backend::data_dir().join("runtime/java-25");
    if let Some(ui) = ui {
        (ui.report)(Stage::Search);
    }
    let compiler = !exporters::available(bundle);
    choose(
        &root,
        compiler,
        || java::find_exact(25, &preferred(), compiler).map(|jdk| jdk.home()),
        metadata,
        ui,
    )
}

fn choose(
    root: &Path,
    compiler: bool,
    system: impl FnOnce() -> Result<PathBuf, String>,
    lookup: impl FnOnce(bool) -> Result<Release, String>,
    ui: Option<&Interaction>,
) -> Result<PathBuf, String> {
    if let Some(home) = local(root, compiler) {
        return Ok(home);
    }
    if let Ok(home) = system() {
        return Ok(home);
    }
    let ui = ui.ok_or_else(|| {
        tr("Java 25 is required. Open Noelcraft to install Java or specify --java-home.").to_owned()
    })?;
    let release = lookup(compiler).map_err(|why| {
        trf(
            "Could not look up Java 25 at Adoptium: {error}",
            &[("error", &why)],
        )
    })?;
    let package = &release.binary.package;
    let detail = trf(
        "Horizon needs Java 25 to prepare game resources.\n\nNo compatible Java runtime was found on your computer.\n\nDownload and install Java 25 in Noelcraft's local folder?\n\nThis installation requires no administrator privileges, does not change your system, and will be used only by Noelcraft.\n\nJava is not needed while the game is running.\n\nDistribution: Eclipse Temurin — OpenJDK 25 ({version}, {image})\nDownload size: {size} bytes\nLocation: {path}",
        &[
            ("version", &release.version.openjdk_version),
            ("image", &release.binary.image_type),
            ("size", &package.size.to_string()),
            ("path", &root.display().to_string()),
        ],
    );
    if !(ui.confirm)(&detail) {
        ui.cancel.store(true, Ordering::Relaxed);
        return Err(downloads::CANCELLED.into());
    }
    install(root, compiler, package, ui)
}
fn install(
    root: &Path,
    compiler: bool,
    package: &Package,
    ui: &Interaction,
) -> Result<PathBuf, String> {
    let io_err = |e: io::Error| e.to_string();
    fs::create_dir_all(root).map_err(io_err)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("install.lock"))
        .map_err(io_err)?;
    lock.lock().map_err(io_err)?;
    if ui.cancel.load(Ordering::Relaxed) {
        return Err(downloads::CANCELLED.into());
    }
    if let Some(home) = local(root, compiler) {
        return Ok(home);
    }
    // A killed process may leave a staging tree behind. Only the lock holder owns these.
    for entry in fs::read_dir(root).map_err(io_err)? {
        let entry = entry.map_err(io_err)?;
        if entry.file_name().to_string_lossy().starts_with(".staging-")
            && entry.file_type().map_err(io_err)?.is_dir()
        {
            fs::remove_dir_all(entry.path()).map_err(io_err)?;
        }
    }
    let part = root.join(format!("{}.part", package.checksum));
    (ui.report)(Stage::Download {
        bytes: part.metadata().map_or(0, |m| m.len().min(package.size)),
        total: package.size,
        bytes_per_second: 0.0,
    });
    let start = Instant::now();
    let first = std::cell::Cell::new(None);
    let last = std::cell::Cell::new(None::<Instant>);
    downloads::run(downloads::shared()?.package(
        &package.link,
        &part,
        package.size,
        ui.cancel,
        &|bytes| {
            if bytes != package.size
                && last
                    .get()
                    .is_some_and(|last| last.elapsed().as_millis() < 150)
            {
                return;
            }
            last.set(Some(Instant::now()));
            let offset = first.get().unwrap_or(bytes);
            first.set(Some(offset));
            (ui.report)(Stage::Download {
                bytes,
                total: package.size,
                bytes_per_second: (bytes - offset) as f64
                    / start.elapsed().as_secs_f64().max(0.001),
            });
        },
    ))?;
    (ui.report)(Stage::Verify);
    let mut sha = Sha256::new();
    io::copy(&mut fs::File::open(&part).map_err(io_err)?, &mut sha).map_err(io_err)?;
    if !format!("{:x}", sha.finalize()).eq_ignore_ascii_case(&package.checksum) {
        fs::remove_file(&part).map_err(io_err)?;
        return Err(tr("The Java download failed its SHA-256 check. Please try again.").into());
    }
    (ui.report)(Stage::Extract);
    let staging = tempfile::Builder::new()
        .prefix(".staging-")
        .tempdir_in(root)
        .map_err(io_err)?;
    let tree = archive::extract(&part, staging.path(), ui.cancel).map_err(io_err)?;
    (ui.report)(Stage::Probe);
    if !java::compatible_home(&home(&tree), 25, compiler) {
        return Err(tr("The extracted archive does not contain a working Java 25 runtime.").into());
    }
    if ui.cancel.load(Ordering::Relaxed) {
        return Err(downloads::CANCELLED.into());
    }
    let name = staging.path().file_name().unwrap().to_string_lossy();
    let dest = root.join(format!(
        "installed-{}",
        name.trim_start_matches(".staging-")
    ));
    fs::rename(tree, &dest).map_err(io_err)?;
    fs::remove_file(part).map_err(io_err)?;
    Ok(home(&dest))
}

#[cfg(test)]
mod tests;
