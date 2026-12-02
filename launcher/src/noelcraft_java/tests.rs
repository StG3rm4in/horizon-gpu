use super::*;
use std::io::{BufRead, Write};

fn ui<'a>(cancel: &'a AtomicBool) -> Interaction<'a> {
    Interaction {
        confirm: &|_| true,
        report: &|_| {},
        cancel,
    }
}
fn release() -> Release {
    serde_json::from_value(
        serde_json::json!({"version":{"major":25,"openjdk_version":"25.0.1"},
        "vendor":"eclipse","binary":{"os":"linux","architecture":"x64","image_type":"jre",
        "jvm_impl":"hotspot","package":{"size":1000,"checksum":"00","link":"unused"}}}),
    )
    .unwrap()
}

#[test]
fn unavailable_metadata_or_declining_the_offer_never_installs_anything() {
    let dir = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    let no_java = || Err("no compatible JVM".into());
    let interaction = Interaction {
        confirm: &|detail| {
            assert!(
                detail.contains("Eclipse Temurin")
                    && detail.contains("1000")
                    && detail.contains(&*dir.path().to_string_lossy())
            );
            false
        },
        ..ui(&cancel)
    };
    let offline = |_| Err("offline".into());
    assert!(
        choose(dir.path(), false, no_java, offline, Some(&interaction))
            .unwrap_err()
            .contains("offline")
    );
    assert_eq!(
        choose(
            dir.path(),
            false,
            no_java,
            |_| Ok(release()),
            Some(&interaction)
        ),
        Err(downloads::CANCELLED.into())
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[cfg(unix)]
fn package_bytes(major: u32) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    let contents = format!("#!/bin/sh\necho 'openjdk version \"{major}.0.1\"' >&2\n");
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o755);
    header.set_size(contents.len() as u64);
    header.set_cksum();
    tar.append_data(
        &mut header,
        home(Path::new("jdk")).join("bin/java"),
        contents.as_bytes(),
    )
    .unwrap();
    header.set_size(1);
    header.set_cksum();
    tar.append_data(
        &mut header,
        home(Path::new("jdk")).join("lib/tzdb.dat"),
        &b"x"[..],
    )
    .unwrap();
    let mut zip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    zip.write_all(&tar.into_inner().unwrap()).unwrap();
    zip.finish().unwrap()
}

#[cfg(unix)]
fn package(body: &[u8]) -> Package {
    Package {
        link: "http://127.0.0.1:1/unreachable".into(),
        checksum: format!("{:x}", Sha256::digest(body)),
        size: body.len() as u64,
    }
}

#[cfg(unix)]
#[test]
fn two_installs_publish_one_shared_runtime_and_ignore_incomplete_staging() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Noël craft");
    fs::create_dir_all(root.join(".staging-partial/bin")).unwrap();
    let bytes = package_bytes(25);
    let p = package(&bytes);
    fs::write(root.join(format!("{}.part", p.checksum)), bytes).unwrap();
    let install_once = || install(&root, false, &p, &ui(&AtomicBool::new(false))).unwrap();
    let (a, b) = std::thread::scope(|s| {
        let a = s.spawn(install_once);
        let b = install_once();
        (a.join().unwrap(), b)
    });
    assert_eq!(a, b);
    assert!(!root.join(".staging-partial").exists());
    assert_eq!(
        choose(
            &root,
            false,
            || panic!("system probe"),
            |_| panic!("network"),
            None
        )
        .unwrap(),
        a
    );
    assert!(java::compatible_home(&a, 25, false));
    assert!(!java::compatible_home(&a, 25, true));
    assert!(!java::compatible_home(&a, 21, false));
}

#[cfg(unix)]
#[test]
fn corrupt_download_and_wrong_java_never_publish() {
    let root = tempfile::tempdir().unwrap();
    let bytes = package_bytes(21);
    let p = package(&bytes);
    let part = root.path().join(format!("{}.part", p.checksum));
    fs::write(&part, vec![0; bytes.len()]).unwrap();
    let cancel = AtomicBool::new(false);
    assert!(install(root.path(), false, &p, &ui(&cancel))
        .unwrap_err()
        .contains("SHA-256"));
    assert!(!part.exists());
    fs::write(&part, bytes).unwrap();
    assert!(install(root.path(), false, &p, &ui(&cancel)).is_err());
    assert!(local(root.path(), false).is_none());
}

#[test]
fn interrupted_and_cancelled_package_requests_resume_the_saved_bytes() {
    let temp = tempfile::tempdir().unwrap();
    let part = temp.path().join("java.part");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let link = format!("http://{}/runtime", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        for (start, body) in [(0, "ab"), (2, "cd"), (4, "ef")] {
            let (mut stream, _) = listener.accept().unwrap();
            let headers = io::BufReader::new(&stream)
                .lines()
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
                .to_lowercase();
            if start > 0 {
                assert!(headers.contains(&format!("range: bytes={start}-5")));
                write!(
                    stream,
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-5/6\r\n"
                )
                .unwrap();
            } else {
                write!(stream, "HTTP/1.1 200 OK\r\n").unwrap();
            }
            write!(
                stream,
                "Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                6 - start
            )
            .unwrap();
            stream.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    });
    let cancel = AtomicBool::new(false);
    let engine = downloads::shared().unwrap();
    assert!(downloads::run(engine.package(&link, &part, 6, &cancel, &|_| {})).is_err());
    assert_eq!(fs::read(&part).unwrap(), b"ab");
    assert_eq!(
        downloads::run(engine.package(&link, &part, 6, &cancel, &|n| {
            if n == 4 {
                cancel.store(true, Ordering::Relaxed);
            }
        })),
        Err(downloads::CANCELLED.into())
    );
    assert_eq!(fs::read(&part).unwrap(), b"abcd");
    cancel.store(false, Ordering::Relaxed);
    downloads::run(engine.package(&link, &part, 6, &cancel, &|_| {})).unwrap();
    assert_eq!(fs::read(&part).unwrap(), b"abcdef");
    server.join().unwrap();
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "real Adoptium JRE, release bundle and isolated host without system Java"]
fn fresh_release_prepares_with_only_the_downloaded_jre() {
    let bundle = PathBuf::from(std::env::var_os("NOELCRAFT_TEST_BUNDLE").unwrap());
    assert!(exporters::available(&bundle), "shipped exporter integrity");
    let cancel = AtomicBool::new(false);
    let accepted = std::cell::Cell::new(0);
    let interaction = Interaction {
        confirm: &|detail| {
            assert!(detail.contains("jre"));
            accepted.set(accepted.get() + 1);
            true
        },
        ..ui(&cancel)
    };
    // A configured but older runtime must still leave the installation offer available.
    let older = tempfile::tempdir_in(&bundle).unwrap();
    let archive_path = older.path().join("java21.tar.gz");
    fs::write(&archive_path, package_bytes(21)).unwrap();
    let extraction = older.path().join("extracted");
    fs::create_dir(&extraction).unwrap();
    let java21 = archive::extract(&archive_path, &extraction, &cancel).unwrap();
    assert!(java::compatible_home(&java21, 21, false));
    assert!(java::find_exact(25, &[java21], false).is_err());
    drop(older);
    let jre = resolve(&bundle, Vec::new, Some(&interaction)).unwrap();
    assert_eq!(accepted.get(), 1);
    assert!(!jre.join("bin/javac").exists());
    let prepare = bundle.join("horizon-prepare");
    let output = bundle.join(".local/ely-resources");
    let run = |mode: &[&str]| {
        std::process::Command::new(&prepare)
            .args(mode)
            .arg("--root")
            .arg(&bundle)
            .arg("--output")
            .arg(&output)
            .current_dir(&bundle)
            .env("JAVA_HOME", &jre)
            .status()
            .unwrap()
    };
    assert!(!run(&["--check"]).success());
    assert!(run(&[
        "--prepare",
        "--complete",
        "--java-home",
        jre.to_str().unwrap()
    ])
    .success());
    assert!(run(&["--check"]).success());
    assert_eq!(resolve(&bundle, Vec::new, None).unwrap(), jre);
    let detached = tempfile::tempdir_in(&bundle).unwrap();
    let configured = detached.path().join("configured JRE");
    fs::rename(&jre, &configured).unwrap();
    assert_eq!(
        resolve(&bundle, || vec![configured.clone()], None).unwrap(),
        configured
    );
    drop(detached);
    assert!(!jre.exists());
    assert!(run(&["--check"]).success());
}
