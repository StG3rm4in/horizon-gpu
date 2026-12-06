use super::*;
use crate::{Package, content::folder_files, manifest::MANIFEST};
use std::{
    os::unix::fs::PermissionsExt,
    time::{Duration, SystemTime},
};

struct Fixture {
    home: tempfile::TempDir,
    package: PathBuf,
    asset: PathBuf,
    store: PayloadReceipts,
}

impl Fixture {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let package = home.path().join("installed/mod");
        let asset = package.join("assets/ruby/asset.png");
        fs::create_dir_all(asset.parent().unwrap()).unwrap();
        fs::write(&asset, b"data").unwrap();
        fs::write(
            package.join(MANIFEST),
            "id='ruby'\nname='Ruby'\nversion='1'\napi='0.2'\ncapabilities=['registries']\n",
        )
        .unwrap();
        let store = PayloadReceipts::in_home(home.path());
        Self {
            home,
            package,
            asset,
            store,
        }
    }

    fn read(&self) -> Result<Package, String> {
        Package::read_with_receipts(&self.package, Some(&self.store))
    }

    fn receipt(&self) -> PathBuf {
        self.store.directory.join("ruby.sha256")
    }

    fn modified(&self) -> SystemTime {
        fs::metadata(&self.asset).unwrap().modified().unwrap()
    }

    fn replace(&self, bytes: &[u8], modified: SystemTime) {
        let mut file = File::create(&self.asset).unwrap();
        file.write_all(bytes).unwrap();
        file.set_modified(modified).unwrap();
        assert_eq!(self.modified(), modified);
    }
}

fn assert_executable_error(result: Result<Package, String>) {
    let error = result.err().expect("executable payload must be refused");
    assert!(
        error.contains("asset.png: unsupported executable file"),
        "{error}"
    );
}

#[test]
fn unchanged_inventory_reuses_receipt_after_relocation() {
    let f = Fixture::new();
    assert!(f.read().is_ok());
    let staged = f.home.path().join("staged");
    fs::rename(&f.package, &staged).unwrap();
    let asset = staged.join("assets/ruby/asset.png");
    fs::set_permissions(&asset, fs::Permissions::from_mode(0o000)).unwrap();

    let store = PayloadReceipts::in_home(f.home.path());
    assert!(Package::read_with_receipts(&staged, Some(&store)).is_ok());
    // chmod cannot deny reads to a privileged test runner. The same-metadata header
    // test below also proves the receipt path bypasses header reads in that case.
    if File::open(&asset).is_err() {
        let error = Package::read_with_receipts(&staged, None).err().unwrap();
        assert!(error.contains("asset.png:"), "{error}");
    }
}

#[test]
fn size_or_last_write_change_rechecks_headers() {
    for size_change in [true, false] {
        let f = Fixture::new();
        assert!(f.read().is_ok());
        let modified = f.modified();
        if size_change {
            f.replace(b"MZlonger", modified);
        } else {
            f.replace(b"MZ!!", modified - Duration::from_secs(10));
        }
        let receipt = fs::read(f.receipt()).unwrap();
        assert_executable_error(f.read());
        assert_eq!(fs::read(f.receipt()).unwrap(), receipt);
    }
}

#[test]
fn older_check_version_rechecks_headers() {
    let f = Fixture::new();
    assert!(f.read().is_ok());
    let previous = inventory_digest(&folder_files(&f.package).unwrap(), CHECK_VERSION - 1).unwrap();
    fs::write(f.receipt(), previous).unwrap();
    f.replace(b"MZ!!", f.modified());
    assert_executable_error(f.read());
}

#[test]
fn corrupt_receipt_rechecks_headers() {
    let f = Fixture::new();
    assert!(f.read().is_ok());
    let mut receipt = fs::read(f.receipt()).unwrap();
    receipt.push(0);
    fs::write(f.receipt(), &receipt).unwrap();
    f.replace(b"MZ!!", f.modified());
    assert_executable_error(f.read());
}

#[test]
fn no_store_checks_headers_even_for_a_receipted_inventory() {
    let f = Fixture::new();
    assert!(Package::read(&f.package).is_ok());
    assert!(!f.store.directory.exists());
    assert!(f.read().is_ok());
    f.replace(b"MZ!!", f.modified());
    assert!(f.read().is_ok());
    assert_executable_error(Package::read(&f.package));
}

#[test]
fn receipt_does_not_skip_unix_execute_bits() {
    let f = Fixture::new();
    assert!(f.read().is_ok());
    fs::set_permissions(&f.asset, fs::Permissions::from_mode(0o755)).unwrap();
    assert_executable_error(f.read());
}

#[test]
fn failed_receipt_write_is_ignored() {
    let f = Fixture::new();
    // A directory at the receipt path forces atomic publication to fail, including as root.
    fs::create_dir_all(f.receipt()).unwrap();
    assert!(f.read().is_ok());
    assert!(f.receipt().is_dir());
    assert_eq!(fs::read_dir(&f.store.directory).unwrap().count(), 1);
}
