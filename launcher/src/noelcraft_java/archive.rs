//! Extract into a fresh private staging directory. Materialize links last, so no archive
//! member is ever written through an archive-supplied link.
use std::{
    fs,
    io::{self, Read, Seek},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
fn invalid() -> io::Error {
    io::Error::other("Invalid Java archive entry")
}

fn member(root: &Path, path: &Path) -> io::Result<PathBuf> {
    let mut result = root.to_owned();
    for component in path.components() {
        match component {
            Component::CurDir => continue,
            Component::Normal(name) => {
                let name = name.to_str().ok_or_else(invalid)?;
                if !crate::backend::safe_component(name) {
                    return Err(invalid());
                }
                result.push(name);
            }
            _ => return Err(invalid()),
        }
    }
    Ok(result)
}
fn unpack_file(
    path: &Path,
    mut contents: impl Read,
    size: u64,
    mode: u32,
    remaining: &mut u64,
) -> io::Result<()> {
    *remaining = remaining.checked_sub(size).ok_or_else(invalid)?;
    fs::create_dir_all(path.parent().ok_or_else(invalid)?)?;
    let mut file = fs::File::create_new(path)?;
    if io::copy(&mut (&mut contents).take(size + 1), &mut file)? != size {
        return Err(invalid());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600 | (mode & 0o155)))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}
pub(super) fn extract(archive: &Path, root: &Path, cancel: &AtomicBool) -> io::Result<PathBuf> {
    let check = || {
        if cancel.load(Ordering::Relaxed) {
            Err(io::Error::other(crate::downloads::CANCELLED))
        } else {
            Ok(())
        }
    };
    let mut remaining = 3u64 << 30;
    let mut file = fs::File::open(archive)?;
    let mut magic = [0; 4];
    file.read_exact(&mut magic)?;
    file.rewind()?;
    if magic == *b"PK\x03\x04" {
        let mut zip = zip::ZipArchive::new(file)?;
        if zip.len() > 100_000 {
            return Err(invalid());
        }
        for i in 0..zip.len() {
            check()?;
            let entry = zip.by_index(i)?;
            let mode = entry.unix_mode().unwrap_or(0);
            let path = member(root, Path::new(entry.name()?.as_ref()))?;
            if entry.is_symlink() {
                return Err(invalid());
            }
            if entry.is_dir() {
                fs::create_dir_all(path)?;
            } else {
                let size = entry.size();
                unpack_file(&path, entry, size, mode, &mut remaining)?;
            }
        }
    } else if magic.starts_with(&[0x1f, 0x8b]) {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
        let mut links = Vec::new();
        for (i, entry) in tar.entries()?.enumerate() {
            check()?;
            if i >= 100_000 {
                return Err(invalid());
            }
            let entry = entry?;
            let path = member(root, &entry.path()?)?;
            let typ = entry.header().entry_type();
            if typ.is_dir() {
                fs::create_dir_all(path)?;
            } else if typ.is_file() {
                let size = entry.size();
                let mode = entry.header().mode()?;
                unpack_file(&path, entry, size, mode, &mut remaining)?;
            } else if typ.is_symlink() {
                let target = entry.link_name()?.ok_or_else(invalid)?.into_owned();
                if target.is_absolute() {
                    return Err(invalid());
                }
                links.push((path, target));
            } else {
                return Err(invalid());
            }
        }
        for (path, target) in links {
            let parent = path.parent().ok_or_else(invalid)?;
            let top = path
                .strip_prefix(root)
                .map_err(|_| invalid())?
                .components()
                .next()
                .ok_or_else(invalid)?;
            let tree = root.join(top.as_os_str());
            let inside = parent.strip_prefix(&tree).map_err(|_| invalid())?;
            let tree = tree.canonicalize()?;
            if parent.canonicalize()? != tree.join(inside) {
                return Err(invalid());
            }
            let dest = parent.join(target).canonicalize()?;
            let within = dest.strip_prefix(&tree).map_err(|_| invalid())?;
            // Relocate links with the image. Derive their relative target only from
            // verified paths inside this tree; never preserve an external detour.
            #[cfg(unix)]
            {
                let mut relative = PathBuf::new();
                for _ in inside.components() {
                    relative.push("..");
                }
                relative.push(within);
                std::os::unix::fs::symlink(relative, path)?;
            }
            #[cfg(not(unix))]
            {
                let _ = within;
                return Err(invalid());
            }
        }
    } else {
        return Err(invalid());
    }
    let mut roots = fs::read_dir(root)?;
    let single = roots.next().transpose()?.ok_or_else(invalid)?;
    if roots.next().is_some() || !single.file_type()?.is_dir() {
        return Err(invalid());
    }
    Ok(single.path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_portable_relative_members_are_accepted() {
        let root = Path::new("stage");
        for name in [
            "../outside",
            "/absolute",
            "C:/file",
            "dir/COM1",
            "dir/LPT¹.txt",
        ] {
            assert!(member(root, Path::new(name)).is_err(), "{name}");
        }
        assert_eq!(
            member(root, Path::new("Java 25/bin/java")).unwrap(),
            root.join("Java 25/bin/java")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "official Windows and macOS Temurin archives supplied in NOELCRAFT_TEST_ARCHIVES"]
    fn released_windows_and_mac_images_extract_with_their_native_layouts() {
        let archives = PathBuf::from(std::env::var_os("NOELCRAFT_TEST_ARCHIVES").unwrap());
        for (os, executable, data) in [
            ("windows", "bin/java.exe", "lib/tzdb.dat"),
            (
                "mac",
                "Contents/Home/bin/java",
                "Contents/Home/lib/tzdb.dat",
            ),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let tree = extract(
                &archives.join(format!("{os}.archive")),
                temp.path(),
                &AtomicBool::new(false),
            )
            .unwrap();
            assert!(tree.join(executable).is_file());
            assert!(tree.join(data).is_file());
            if os == "mac" {
                use std::os::unix::fs::PermissionsExt;
                assert_ne!(
                    tree.join(executable)
                        .metadata()
                        .unwrap()
                        .permissions()
                        .mode()
                        & 0o100,
                    0
                );
            }
        }
    }
}
