//! The native mods compiled into a game, and their executable-adjacent packages.
use crate::{
    Manifest,
    mod_list::NATIVE_DIR,
    packages::{self, AdjacentManifest, ReadError},
};
use std::path::{Path, PathBuf};

use mod_vocab::__private::native::BuiltMod;

/// Validated once before installing hooks. Vanilla explicitly supplies an empty inventory.
#[derive(Debug, Default)]
pub struct Runtime {
    built: &'static [BuiltMod],
    packages: Vec<AdjacentManifest>,
}

impl Runtime {
    pub fn built(&self) -> &'static [BuiltMod] {
        self.built
    }

    pub fn packages(&self) -> &[AdjacentManifest] {
        &self.packages
    }

    /// Read each compiled mod's package beside `executable`: `horizon-native-mods/<id>/` or
    /// `horizon-native-mods/<id>.hmod`, never both ([`packages::locate_native`]).
    pub fn load(executable: &Path, built: &'static [BuiltMod]) -> Result<Self, RuntimeError> {
        let root = executable.with_file_name(NATIVE_DIR);
        let mut packages = Vec::with_capacity(built.len());
        let mut refused = Vec::new();
        for expected in built {
            match packages::locate_native(&root, expected.id)
                .and_then(|path| packages::read_native(&path))
            {
                Ok(package) => {
                    let m = &package.manifest;
                    if m.id != expected.id
                        || m.version != expected.version
                        || m.side != expected.side
                    {
                        refused.push(PackageError::Identity {
                            expected: *expected,
                            path: package.path,
                            found: Box::new(package.manifest),
                        });
                    } else {
                        packages.push(package);
                    }
                }
                Err(source) => refused.push(PackageError::Read {
                    expected: *expected,
                    source,
                }),
            }
        }
        if refused.is_empty() {
            Ok(Self { built, packages })
        } else {
            Err(RuntimeError { refused })
        }
    }
}

#[derive(Debug)]
#[non_exhaustive]
pub enum PackageError {
    Read {
        expected: BuiltMod,
        source: ReadError,
    },
    Identity {
        expected: BuiltMod,
        path: PathBuf,
        found: Box<Manifest>,
    },
}

#[derive(Debug)]
pub struct RuntimeError {
    pub refused: Vec<PackageError>,
}

impl std::fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "Compiled native mods cannot be loaded:")?;
        for problem in &self.refused {
            match problem {
                PackageError::Read { expected, source } => {
                    writeln!(f, "{} {}: {source}", expected.id, expected.version)?;
                }
                PackageError::Identity {
                    expected,
                    path,
                    found,
                } => {
                    writeln!(
                        f,
                        "{} {} ({:?}) requires its code package at {}; found {} {} ({:?})",
                        expected.id,
                        expected.version,
                        expected.side,
                        path.display(),
                        found.id,
                        found.version,
                        found.side
                    )?;
                }
            }
        }
        write!(
            f,
            "Restore the packages exported with this executable, or rebuild it."
        )
    }
}
impl std::error::Error for RuntimeError {}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_vocab::Side;

    const BUILT: &[BuiltMod] = &[
        BuiltMod {
            id: "machines",
            version: "1.2.3",
            side: Side::Both,
        },
        BuiltMod {
            id: "local",
            version: "2.0.0",
            side: Side::Client,
        },
    ];

    struct Fixture(PathBuf);
    impl Fixture {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "horizon-native-runtime-{}-{label}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn package(&self, expected: BuiltMod, native: bool) -> PathBuf {
            let path = self.0.join(NATIVE_DIR).join(expected.id);
            std::fs::create_dir_all(&path).unwrap();
            let mut text = format!(
                "id = '{}'\nname = 'A mod'\nversion = '{}'\napi = '0.2'\nside = '{}'\ncapabilities = ['registries']\n",
                expected.id,
                expected.version,
                match expected.side {
                    Side::Both => "both",
                    Side::Server => "server",
                    _ => "client",
                }
            );
            if native {
                text += &format!(
                    "[native]\ngame = '26.3'\nhorizon = '{}'\nmixins = '{}'\n",
                    "a".repeat(40),
                    "b".repeat(40)
                );
                std::fs::write(
                    path.join("Cargo.toml"),
                    "[package]\nname = 'different_name'\nversion = '9.9.9'\n",
                )
                .unwrap();
                std::fs::create_dir_all(path.join("src")).unwrap();
                std::fs::write(path.join("src/lib.rs"), "// native code").unwrap();
            }
            std::fs::write(path.join("horizon-mod.toml"), text).unwrap();
            path
        }
        fn load(&self) -> Result<Runtime, RuntimeError> {
            Runtime::load(&self.0.join("horizon-engine"), BUILT)
        }
        /// A native package with one texture, as a folder.
        fn package_with_asset(&self, expected: BuiltMod) -> PathBuf {
            let path = self.package(expected, true);
            let asset = path.join(format!("assets/{}/textures/block/gear.png", expected.id));
            std::fs::create_dir_all(asset.parent().unwrap()).unwrap();
            std::fs::write(asset, format!("{} texture", expected.id)).unwrap();
            path
        }
        /// `folder` packed by the engine's packer as `<id>.hmod` beside it.
        fn pack(folder: &Path) -> PathBuf {
            let archive = folder.with_extension("hmod");
            std::fs::write(&archive, crate::Package::pack_directory(folder).unwrap()).unwrap();
            archive
        }
    }

    /// Every content file of `package`, with its bytes.
    fn contents(package: &AdjacentManifest) -> Vec<(String, Vec<u8>)> {
        let content =
            crate::Content::read_declaring(&package.path, &package.manifest, &[]).unwrap();
        let mut reader = content.reader().unwrap();
        let mut files = Vec::new();
        for name in &content.files {
            files.push((name.clone(), reader.read(name).unwrap()));
        }
        files
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn packages_follow_the_executable_and_manifest_not_cargo_identity() {
        let f = Fixture::new("identity");
        for expected in BUILT {
            f.package(*expected, true);
        }
        let runtime = f.load().unwrap();
        assert_eq!(runtime.packages.len(), 2);
        assert_eq!(runtime.packages[0].manifest.id, "machines");
        assert_eq!(runtime.packages[0].manifest.version, "1.2.3");
        assert_eq!(
            runtime.packages[0].path,
            f.0.join(NATIVE_DIR).join("machines")
        );
    }

    #[test]
    fn every_missing_package_is_named_in_one_refusal() {
        let f = Fixture::new("missing");
        let error = f.load().unwrap_err();
        assert_eq!(error.refused.len(), 2);
        let message = error.to_string();
        for expected in BUILT {
            assert!(message.contains(expected.id), "{message}");
        }
        assert!(message.contains("Restore the packages"));
    }

    #[test]
    fn changing_an_identity_version_or_side_refuses_startup() {
        for (label, changed) in [
            (
                "id",
                BuiltMod {
                    id: "other",
                    ..BUILT[0]
                },
            ),
            (
                "version",
                BuiltMod {
                    version: "1.2.4",
                    ..BUILT[0]
                },
            ),
            (
                "side",
                BuiltMod {
                    side: Side::Client,
                    ..BUILT[0]
                },
            ),
        ] {
            let f = Fixture::new(label);
            let changed_path = f.package(changed, true);
            if changed.id != BUILT[0].id {
                std::fs::rename(changed_path, f.0.join(NATIVE_DIR).join(BUILT[0].id)).unwrap();
            }
            f.package(BUILT[1], true);
            let error = f.load().unwrap_err();
            assert!(
                matches!(&error.refused[..], [PackageError::Identity { expected, .. }] if expected.id == "machines")
            );
        }
    }

    #[test]
    fn a_content_package_cannot_replace_a_compiled_code_mod() {
        let f = Fixture::new("content");
        f.package(BUILT[0], false);
        f.package(BUILT[1], true);
        assert!(matches!(
            &f.load().unwrap_err().refused[..],
            [PackageError::Read { source: ReadError::NotNative { id, .. }, .. }] if id == "machines"
        ));
    }

    #[test]
    fn a_corrupt_manifest_is_not_treated_as_an_unmodded_build() {
        let f = Fixture::new("corrupt");
        let path = f.package(BUILT[0], true);
        std::fs::write(path.join("horizon-mod.toml"), "not a manifest").unwrap();
        f.package(BUILT[1], true);
        assert!(matches!(
            &f.load().unwrap_err().refused[..],
            [PackageError::Read { .. }]
        ));
    }

    #[test]
    fn an_archive_loads_as_its_folder_does() {
        let folders = Fixture::new("form-folder");
        let archives = Fixture::new("form-archive");
        for expected in BUILT {
            folders.package_with_asset(*expected);
            let folder = archives.package_with_asset(*expected);
            Fixture::pack(&folder);
            std::fs::remove_dir_all(folder).unwrap();
        }
        let from_folders = folders.load().unwrap();
        let from_archives = archives.load().unwrap();
        assert_eq!(from_archives.packages().len(), BUILT.len());
        let archived = from_archives.packages();
        for (folder, archive) in from_folders.packages().iter().zip(archived) {
            assert!(folder.path.is_dir(), "{}", folder.path.display());
            let id = &folder.manifest.id;
            assert_eq!(
                archive.path,
                archives.0.join(NATIVE_DIR).join(format!("{id}.hmod"))
            );
            assert_eq!(archive.manifest, folder.manifest);
            assert_eq!(archive.has_icon, folder.has_icon);
            let files = contents(folder);
            assert_eq!(files.len(), 1, "{files:?}");
            assert_eq!(contents(archive), files);
        }
    }

    #[test]
    fn a_folder_and_an_archive_of_one_mod_are_refused_by_name() {
        let f = Fixture::new("both-forms");
        let folder = f.package(BUILT[0], true);
        let archive = Fixture::pack(&folder);
        f.package(BUILT[1], true);
        let error = f.load().unwrap_err();
        assert!(matches!(
            &error.refused[..],
            [PackageError::Read { source: ReadError::Ambiguous { folder: a, archive: b }, .. }]
                if *a == folder && *b == archive
        ));
        let message = error.to_string();
        assert!(message.contains("remove one"), "{message}");
        // Either form alone loads.
        std::fs::remove_dir_all(folder).unwrap();
        assert!(f.load().is_ok());
    }

    #[test]
    fn a_corrupt_archive_is_refused_with_its_path() {
        let f = Fixture::new("corrupt-archive");
        let folder = f.package(BUILT[0], true);
        let archive = Fixture::pack(&folder);
        std::fs::remove_dir_all(folder).unwrap();
        f.package(BUILT[1], true);
        let whole = std::fs::read(&archive).unwrap();
        let truncated = whole[..whole.len() / 2].to_vec();
        for broken in [b"not a zip".to_vec(), truncated] {
            std::fs::write(&archive, broken).unwrap();
            let error = f.load().unwrap_err();
            assert!(matches!(
                &error.refused[..],
                [PackageError::Read { source: ReadError::Package { path, .. }, .. }]
                    if *path == archive
            ));
            let message = error.to_string();
            assert!(message.contains("not a readable zip archive"), "{message}");
            assert!(message.contains("machines.hmod"), "{message}");
        }
    }
}
