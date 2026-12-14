//! End-to-end, real-binary integration tests proving `foffice` self-updates and background
//! auto-updates cannot break a local installation on Linux, macOS, or Windows.
//!
//! Every test copies the real compiled `foffice` executable into an isolated temp install folder,
//! serves real `.tar.gz` / `.zip` archives containing real native executables compiled with
//! `rustc` over a local loopback HTTP server, and verifies both disk integrity and process output.

#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use flate2::Compression;
use flate2::write::GzEncoder;
use sha2::{Digest as _, Sha256};

const FOFFICE_BIN: &str = env!("CARGO_BIN_EXE_foffice");
const NEXT_VERSION: &str = "9.9.9";

/// Native dummy binaries compiled once per test process so every test runs fast across all OSes.
struct CompiledFixtures {
    _dir: tempfile::TempDir,
    valid_v9: Vec<u8>,
    wrong_version: Vec<u8>,
    crashing: Vec<u8>,
}

fn fixtures() -> &'static CompiledFixtures {
    static FIXTURES: OnceLock<CompiledFixtures> = OnceLock::new();
    FIXTURES.get_or_init(|| {
        let dir = tempfile::tempdir().expect("tempdir for compiled dummy binaries");
        let valid_v9 = compile_dummy(dir.path(), "valid_v9", "println!(\"foffice 9.9.9\");");
        let wrong_version = compile_dummy(dir.path(), "wrong_ver", "println!(\"foffice 1.2.3\");");
        let crashing = compile_dummy(dir.path(), "crashing", "std::process::exit(42);");
        CompiledFixtures {
            _dir: dir,
            valid_v9,
            wrong_version,
            crashing,
        }
    })
}

fn compile_dummy(dir: &Path, name: &str, body: &str) -> Vec<u8> {
    let src = dir.join(format!("{name}.rs"));
    let out = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    fs::write(&src, format!("fn main() {{ {body} }}\n")).expect("write dummy rs");
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let status = Command::new(rustc)
        .args(["-C", "opt-level=0", "-o"])
        .arg(&out)
        .arg(&src)
        .status()
        .expect("spawn rustc");
    assert!(status.success(), "rustc failed compiling {name}");
    fs::read(&out).expect("read compiled dummy binary")
}

fn host_target_triple() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        ("windows", "x86_64") => "x86_64-pc-windows-msvc",
        other => panic!("unsupported test host target: {other:?}"),
    }
}

fn exe_filename() -> &'static str {
    if cfg!(windows) {
        "foffice.exe"
    } else {
        "foffice"
    }
}

fn archive_filename(version: &str, target: &str) -> String {
    let ext = if target.contains("windows") {
        "zip"
    } else {
        "tar.gz"
    };
    format!("foffice-v{version}-{target}.{ext}")
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(64);
    for b in Sha256::digest(bytes) {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn package_archive(target: &str, bin_bytes: &[u8]) -> Vec<u8> {
    if target.contains("windows") {
        package_zip("foffice.exe", bin_bytes)
    } else {
        package_tar_gz("foffice", bin_bytes)
    }
}

fn package_zip(entry_name: &str, payload: &[u8]) -> Vec<u8> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        writer.start_file(entry_name, options).expect("zip start");
        writer.write_all(payload).expect("zip write");
        writer.finish().expect("zip finish");
    }
    cursor.into_inner()
}

fn package_tar_gz(entry_name: &str, payload: &[u8]) -> Vec<u8> {
    let mut hdr = [0u8; 512];
    hdr[..entry_name.len()].copy_from_slice(entry_name.as_bytes());
    hdr[100..108].copy_from_slice(b"0000755\0");
    hdr[108..116].copy_from_slice(b"0000000\0");
    hdr[116..124].copy_from_slice(b"0000000\0");
    hdr[124..136].copy_from_slice(format!("{:011o}\0", payload.len()).as_bytes());
    hdr[136..148].copy_from_slice(b"00000000000\0");
    hdr[148..156].fill(b' ');
    hdr[156] = b'0';
    hdr[257..265].copy_from_slice(b"ustar\x0000");
    let sum: u32 = hdr.iter().map(|b| u32::from(*b)).sum();
    hdr[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());

    let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(&hdr).expect("tar header");
    enc.write_all(payload).expect("tar payload");
    let rem = payload.len() % 512;
    if rem != 0 {
        enc.write_all(&vec![0u8; 512 - rem]).expect("tar pad");
    }
    enc.write_all(&[0u8; 1024]).expect("tar eof");
    enc.finish().expect("gzip finish")
}

#[derive(Clone)]
enum MockReply {
    Static {
        status: u16,
        content_type: &'static str,
        body: Vec<u8>,
        delay: Duration,
    },
    DropMidBody {
        declared_len: usize,
        partial: Vec<u8>,
    },
}

struct MockReleaseServer {
    base_url: String,
    requests: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockReleaseServer {
    fn start(routes: HashMap<String, MockReply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let routes = Arc::new(routes);
        let requests = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let handle = spawn_accept_loop(
            listener,
            Arc::clone(&routes),
            Arc::clone(&requests),
            Arc::clone(&stop),
        );
        Self {
            base_url: format!("http://{addr}"),
            requests,
            stop,
            handle: Some(handle),
        }
    }

    fn request_count(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }
}

impl Drop for MockReleaseServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn spawn_accept_loop(
    listener: TcpListener,
    routes: Arc<HashMap<String, MockReply>>,
    requests: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let routes = Arc::clone(&routes);
                    let requests = Arc::clone(&requests);
                    thread::spawn(move || handle_conn(stream, &routes, &requests));
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    })
}

fn handle_conn(mut stream: TcpStream, routes: &HashMap<String, MockReply>, requests: &AtomicUsize) {
    // Winsock inherits non-blocking mode from the listener; switch accepted sockets back to
    // blocking before reading the HTTP request.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = [0u8; 4096];
    let Ok(n) = stream.read(&mut buf) else {
        return;
    };
    if n == 0 {
        return;
    }
    requests.fetch_add(1, Ordering::SeqCst);
    let head = String::from_utf8_lossy(&buf[..n]);
    let path = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/");
    match routes.get(path) {
        Some(MockReply::Static {
            status,
            content_type,
            body,
            delay,
        }) => {
            if !delay.is_zero() {
                thread::sleep(*delay);
            }
            let header = format!(
                "HTTP/1.1 {status} OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(body);
        }
        Some(MockReply::DropMidBody {
            declared_len,
            partial,
        }) => {
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {declared_len}\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(partial);
        }
        None => {
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    }
}

fn make_manifest_json(
    version: &str,
    generation: u32,
    min_updater_version: Option<&str>,
    target: &str,
    archive_url: &str,
    sha256: &str,
) -> Vec<u8> {
    let mut value = serde_json::json!({
        "schema": 1,
        "generation": generation,
        "version": version,
        "tag": format!("v{version}"),
        "targets": {
            target: { "url": archive_url, "sha256": sha256 }
        }
    });
    if let Some(min_ver) = min_updater_version {
        value["min_updater_version"] = serde_json::Value::String(min_ver.to_owned());
    }
    serde_json::to_vec(&value).expect("serialize manifest")
}

/// Copies `src` to `dst` without keeping `dst` open for writing in this multi-threaded test
/// process on Unix, so a sibling test thread's `fork()` cannot inherit the writable descriptor
/// and trigger `ETXTBSY` ("Text file busy") when `dst` is executed immediately afterward.
#[cfg(unix)]
fn copy_executable(src: &Path, dst: &Path) {
    use std::os::unix::fs::PermissionsExt as _;

    let status = Command::new("cp")
        .arg(src)
        .arg(dst)
        .status()
        .expect("spawn cp to install foffice binary");
    assert!(status.success(), "cp failed installing foffice binary");
    fs::set_permissions(dst, fs::Permissions::from_mode(0o755))
        .expect("mark installed foffice executable");
}

#[cfg(not(unix))]
fn copy_executable(src: &Path, dst: &Path) {
    fs::copy(src, dst).expect("copy foffice binary");
}

/// Copies the real `foffice` executable into `install_dir` and returns its path and original bytes.
fn install_real_foffice(install_dir: &Path) -> (PathBuf, Vec<u8>) {
    fs::create_dir_all(install_dir).expect("create install dir");
    let exe = install_dir.join(exe_filename());
    copy_executable(Path::new(FOFFICE_BIN), &exe);
    let original = fs::read(&exe).expect("read original binary");
    (exe, original)
}

fn run_installed(
    exe: &Path,
    args: &[&str],
    releases_url: &str,
    cache_dir: &Path,
    extra_env: &[(&str, &str)],
) -> Output {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .env("FOFFICE_RELEASES_URL", releases_url)
        .env("FOFFICE_CACHE_DIR", cache_dir)
        .env_remove("FOFFICE_NO_AUTO_UPDATE")
        .env_remove("FOFFICE_FALLBACK_RELEASES_URL")
        .env_remove("CI")
        .stdin(Stdio::null());
    for (key, value) in extra_env {
        cmd.env(key, value);
    }
    cmd.output().expect("run installed foffice")
}

fn binary_version(exe: &Path) -> String {
    let out = Command::new(exe)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .expect("run --version");
    assert!(
        out.status.success(),
        "--version failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn assert_no_temp_leftovers(dir: &Path) {
    let entries: Vec<String> = fs::read_dir(dir)
        .expect("read dir")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    for name in &entries {
        assert!(
            !name.starts_with(".foffice-new-"),
            "unexpected leftover staged file `{name}` in {entries:?}"
        );
    }
}

fn start_standard_server(
    version: &str,
    generation: u32,
    min_updater: Option<&str>,
    archive: Vec<u8>,
    sha_override: Option<String>,
    delay: Duration,
) -> MockReleaseServer {
    let target = host_target_triple();
    let filename = archive_filename(version, target);
    let sha = sha_override.unwrap_or_else(|| sha256_hex(&archive));

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let base_url = format!("http://{addr}");
    listener.set_nonblocking(true).expect("nonblocking");

    let archive_url = format!("{base_url}/{filename}");
    let manifest = make_manifest_json(version, generation, min_updater, target, &archive_url, &sha);
    let sums = format!("{sha}  {filename}\n").into_bytes();

    let mut routes = HashMap::new();
    routes.insert(
        "/releases/latest.json".to_owned(),
        MockReply::Static {
            status: 200,
            content_type: "application/json",
            body: manifest,
            delay,
        },
    );
    routes.insert(
        "/SHA256SUMS.txt".to_owned(),
        MockReply::Static {
            status: 200,
            content_type: "text/plain",
            body: sums,
            delay: Duration::ZERO,
        },
    );
    routes.insert(
        format!("/{filename}"),
        MockReply::Static {
            status: 200,
            content_type: "application/octet-stream",
            body: archive,
            delay,
        },
    );

    let routes = Arc::new(routes);
    let requests = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let handle = spawn_accept_loop(
        listener,
        Arc::clone(&routes),
        Arc::clone(&requests),
        Arc::clone(&stop),
    );
    MockReleaseServer {
        base_url,
        requests,
        stop,
        handle: Some(handle),
    }
}

#[test]
fn real_binary_self_upgrades_in_place_via_latest_json() {
    let work = tempfile::tempdir().expect("work dir");
    let install_dir = work.path().join("bin");
    let cache_dir = work.path().join("cache");
    let (exe, _orig) = install_real_foffice(&install_dir);

    let stale_old = install_dir.join(format!("{}.old-1234-0123456789abcdef", exe_filename()));
    fs::write(&stale_old, b"stale").expect("write stale leftover");

    let archive = package_archive(host_target_triple(), &fixtures().valid_v9);
    let server = start_standard_server(NEXT_VERSION, 1, None, archive, None, Duration::ZERO);

    let out = run_installed(
        &exe,
        &["update", "--format", "json"],
        &server.base_url,
        &cache_dir,
        &[],
    );
    assert!(
        out.status.success(),
        "update failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let reply: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid json");
    assert_eq!(reply["updated"].as_bool(), Some(true));
    assert_eq!(reply["target_version"].as_str(), Some(NEXT_VERSION));
    assert_eq!(binary_version(&exe), format!("foffice {NEXT_VERSION}"));
    assert!(!stale_old.exists(), "stale .old-* file should be swept");
    assert_no_temp_leftovers(&install_dir);
}

fn assert_rejected_preserves_install(payload: &[u8], expected_err_fragment: &str) {
    let work = tempfile::tempdir().expect("work dir");
    let install_dir = work.path().join("bin");
    let cache_dir = work.path().join("cache");
    let (exe, original_bytes) = install_real_foffice(&install_dir);
    let original_version = binary_version(&exe);

    let archive = package_archive(host_target_triple(), payload);
    let server = start_standard_server(NEXT_VERSION, 1, None, archive, None, Duration::ZERO);

    let out = run_installed(&exe, &["update"], &server.base_url, &cache_dir, &[]);
    assert!(!out.status.success(), "expected failure for bad binary");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(expected_err_fragment),
        "expected `{expected_err_fragment}` in stderr: {stderr}"
    );
    assert_eq!(fs::read(&exe).expect("read exe"), original_bytes);
    assert_eq!(binary_version(&exe), original_version);
    assert_no_temp_leftovers(&install_dir);
}

#[test]
fn rejects_corrupt_crashing_and_wrong_version_binaries_even_with_valid_sha256() {
    assert_rejected_preserves_install(
        b"definitely-not-a-valid-native-executable-0123456789",
        "keeping current installation",
    );
    assert_rejected_preserves_install(&fixtures().crashing, "keeping current installation");
    assert_rejected_preserves_install(&fixtures().wrong_version, "foffice 1.2.3");
}

#[test]
fn rejects_sha256_mismatch_http_500_truncated_and_dropped_connection() {
    let work = tempfile::tempdir().expect("work dir");
    let install_dir = work.path().join("bin");
    let cache_dir = work.path().join("cache");
    let (exe, original_bytes) = install_real_foffice(&install_dir);
    let target = host_target_triple();
    let filename = archive_filename(NEXT_VERSION, target);

    // 1. SHA-256 mismatch
    let archive = package_archive(target, &fixtures().valid_v9);
    let bad_sha = start_standard_server(
        NEXT_VERSION,
        1,
        None,
        archive.clone(),
        Some("0".repeat(64)),
        Duration::ZERO,
    );
    let out = run_installed(&exe, &["update"], &bad_sha.base_url, &cache_dir, &[]);
    assert!(!out.status.success());
    assert_eq!(fs::read(&exe).expect("read"), original_bytes);

    // 2. HTTP 500 on both primary and fallback
    let mut err_routes = HashMap::new();
    err_routes.insert(
        "/releases/latest.json".to_owned(),
        MockReply::Static {
            status: 500,
            content_type: "text/plain",
            body: b"boom".to_vec(),
            delay: Duration::ZERO,
        },
    );
    err_routes.insert(
        "/SHA256SUMS.txt".to_owned(),
        MockReply::Static {
            status: 500,
            content_type: "text/plain",
            body: b"boom".to_vec(),
            delay: Duration::ZERO,
        },
    );
    let srv_500 = MockReleaseServer::start(err_routes);
    let out = run_installed(&exe, &["update"], &srv_500.base_url, &cache_dir, &[]);
    assert!(!out.status.success());
    assert_eq!(fs::read(&exe).expect("read"), original_bytes);

    // 3. Dropped TCP connection mid-archive
    let mut drop_routes = HashMap::new();
    let sha = sha256_hex(&archive);
    drop_routes.insert(
        "/SHA256SUMS.txt".to_owned(),
        MockReply::Static {
            status: 200,
            content_type: "text/plain",
            body: format!("{sha}  {filename}\n").into_bytes(),
            delay: Duration::ZERO,
        },
    );
    drop_routes.insert(
        format!("/{filename}"),
        MockReply::DropMidBody {
            declared_len: archive.len(),
            partial: archive[..archive.len().min(64)].to_vec(),
        },
    );
    let srv_drop = MockReleaseServer::start(drop_routes);
    let out = run_installed(&exe, &["update"], &srv_drop.base_url, &cache_dir, &[]);
    assert!(!out.status.success());
    assert_eq!(fs::read(&exe).expect("read"), original_bytes);
    assert_no_temp_leftovers(&install_dir);
}

#[test]
fn falls_back_to_sha256sums_when_latest_json_fails_or_is_invalid() {
    let target = host_target_triple();
    let filename = archive_filename(NEXT_VERSION, target);
    let archive = package_archive(target, &fixtures().valid_v9);

    for bad_primary in [
        MockReply::Static {
            status: 502,
            content_type: "text/plain",
            body: b"bad gateway".to_vec(),
            delay: Duration::ZERO,
        },
        MockReply::Static {
            status: 200,
            content_type: "application/json",
            body: b"{not-json".to_vec(),
            delay: Duration::ZERO,
        },
    ] {
        let work = tempfile::tempdir().expect("work dir");
        let install_dir = work.path().join("bin");
        let cache_dir = work.path().join("cache");
        let (exe, _orig) = install_real_foffice(&install_dir);
        let server = MockReleaseServer::start(sha256sums_routes(bad_primary, &filename, &archive));

        let out = run_installed(&exe, &["update"], &server.base_url, &cache_dir, &[]);
        assert!(
            out.status.success(),
            "fallback update failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(binary_version(&exe), format!("foffice {NEXT_VERSION}"));
    }
}

/// The routes of a server whose manifest answers `primary`, and whose `SHA256SUMS.txt` names
/// `archive` as `filename`.
fn sha256sums_routes(
    primary: MockReply,
    filename: &str,
    archive: &[u8],
) -> HashMap<String, MockReply> {
    let sha = sha256_hex(archive);
    let mut routes = HashMap::new();
    routes.insert("/releases/latest.json".to_owned(), primary);
    routes.insert(
        "/SHA256SUMS.txt".to_owned(),
        MockReply::Static {
            status: 200,
            content_type: "text/plain",
            body: format!("{sha}  {filename}\n").into_bytes(),
            delay: Duration::ZERO,
        },
    );
    routes.insert(
        format!("/{filename}"),
        MockReply::Static {
            status: 200,
            content_type: "application/octet-stream",
            body: archive.to_vec(),
            delay: Duration::ZERO,
        },
    );
    routes
}

#[test]
fn background_update_installs_nothing_when_only_sha256sums_answers() {
    let target = host_target_triple();
    let filename = archive_filename(NEXT_VERSION, target);
    let archive = package_archive(target, &fixtures().valid_v9);
    let work = tempfile::tempdir().expect("work dir");
    let install_dir = work.path().join("bin");
    let cache_dir = work.path().join("cache");
    let (exe, original_bytes) = install_real_foffice(&install_dir);
    let unavailable = MockReply::Static {
        status: 502,
        content_type: "text/plain",
        body: b"bad gateway".to_vec(),
        delay: Duration::ZERO,
    };
    let server = MockReleaseServer::start(sha256sums_routes(unavailable, &filename, &archive));

    let background = run_installed(
        &exe,
        &["update", "--background"],
        &server.base_url,
        &cache_dir,
        &[],
    );
    assert!(background.status.success());
    assert_eq!(fs::read(&exe).expect("read"), original_bytes);
    // The check counts as failed, so the next one comes after the short wait of a failure.
    let state: serde_json::Value =
        serde_json::from_slice(&fs::read(cache_dir.join("update-state.json")).expect("state"))
            .expect("state JSON");
    assert!(state["last_error_unix"].is_u64(), "{state}");
}

#[test]
fn enforces_generation_guard_and_force_override() {
    let work = tempfile::tempdir().expect("work dir");
    let install_dir = work.path().join("bin");
    let cache_dir = work.path().join("cache");
    let (exe, original_bytes) = install_real_foffice(&install_dir);
    let archive = package_archive(host_target_triple(), &fixtures().valid_v9);
    let gen2 = start_standard_server(NEXT_VERSION, 2, None, archive, None, Duration::ZERO);

    let bg = run_installed(
        &exe,
        &["update", "--background"],
        &gen2.base_url,
        &cache_dir,
        &[],
    );
    assert!(bg.status.success());
    assert_eq!(fs::read(&exe).expect("read"), original_bytes);

    let refused = run_installed(&exe, &["update"], &gen2.base_url, &cache_dir, &[]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("generation 2"));
    assert_eq!(fs::read(&exe).expect("read"), original_bytes);

    let forced = run_installed(
        &exe,
        &["update", "--force"],
        &gen2.base_url,
        &cache_dir,
        &[],
    );
    assert!(
        forced.status.success(),
        "forced update failed: {}",
        String::from_utf8_lossy(&forced.stderr)
    );
    assert_eq!(binary_version(&exe), format!("foffice {NEXT_VERSION}"));
}

#[test]
fn enforces_min_updater_version_and_points_to_installer() {
    let work = tempfile::tempdir().expect("work dir");
    let install_dir = work.path().join("bin");
    let cache_dir = work.path().join("cache");
    let (exe, original_bytes) = install_real_foffice(&install_dir);
    let archive = package_archive(host_target_triple(), &fixtures().valid_v9);
    let min_ver = start_standard_server(
        NEXT_VERSION,
        1,
        Some("8.0.0"),
        archive,
        None,
        Duration::ZERO,
    );

    let too_old = run_installed(&exe, &["update"], &min_ver.base_url, &cache_dir, &[]);
    assert!(!too_old.status.success());
    assert!(String::from_utf8_lossy(&too_old.stderr).contains("f-office.org/install."));
    assert_eq!(fs::read(&exe).expect("read"), original_bytes);
}

#[test]
fn refuses_package_manager_install_paths_without_modifying_binary() {
    let archive = package_archive(host_target_triple(), &fixtures().valid_v9);
    let server = start_standard_server(NEXT_VERSION, 1, None, archive, None, Duration::ZERO);

    let managed_cases = [
        ("Cellar/foffice/0.4.1/bin", "brew upgrade foffice"),
        (".cargo/bin", "cargo install f-office-cli --force"),
        ("installs/foffice/0.4.1/bin", "mise upgrade foffice"),
        ("scoop/apps/foffice/current", "scoop update foffice"),
        ("WinGet/Packages/foffice", "winget upgrade foffice"),
    ];
    for (rel_dir, expected_hint) in managed_cases {
        let work = tempfile::tempdir().expect("work dir");
        let install_dir = work.path().join(rel_dir);
        let cache_dir = work.path().join("cache");
        let (exe, original_bytes) = install_real_foffice(&install_dir);

        let out = run_installed(&exe, &["update"], &server.base_url, &cache_dir, &[]);
        assert!(!out.status.success(), "{rel_dir} should refuse self-update");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(expected_hint),
            "{rel_dir}: expected `{expected_hint}` in `{stderr}`"
        );
        assert_eq!(fs::read(&exe).expect("read"), original_bytes);
    }
}

#[cfg(unix)]
#[test]
fn refuses_readonly_install_directory_without_modifying_binary() {
    use std::os::unix::fs::PermissionsExt as _;

    let work = tempfile::tempdir().expect("work dir");
    let install_dir = work.path().join("ro-bin");
    let cache_dir = work.path().join("cache");
    let (exe, original_bytes) = install_real_foffice(&install_dir);
    let archive = package_archive(host_target_triple(), &fixtures().valid_v9);
    let server = start_standard_server(NEXT_VERSION, 1, None, archive, None, Duration::ZERO);

    fs::set_permissions(&install_dir, fs::Permissions::from_mode(0o555)).expect("chmod 555");
    let out = run_installed(&exe, &["update"], &server.base_url, &cache_dir, &[]);
    let _ = fs::set_permissions(&install_dir, fs::Permissions::from_mode(0o755));

    assert!(!out.status.success());
    assert_eq!(fs::read(&exe).expect("read"), original_bytes);
}

#[test]
fn concurrent_updates_serialize_without_corrupting_installation() {
    let work = tempfile::tempdir().expect("work dir");
    let install_dir = work.path().join("bin");
    let cache_dir = work.path().join("cache");
    let (exe, _orig) = install_real_foffice(&install_dir);

    let archive = package_archive(host_target_triple(), &fixtures().valid_v9);
    let server = start_standard_server(
        NEXT_VERSION,
        1,
        None,
        archive,
        None,
        Duration::from_millis(120),
    );

    let mut handles = Vec::new();
    for _ in 0..4 {
        let exe_clone = exe.clone();
        let url_clone = server.base_url.clone();
        let cache_clone = cache_dir.clone();
        handles.push(thread::spawn(move || {
            run_installed(&exe_clone, &["update"], &url_clone, &cache_clone, &[])
        }));
    }
    let outputs: Vec<Output> = handles
        .into_iter()
        .map(|h| h.join().expect("join"))
        .collect();
    assert!(
        outputs.iter().any(|o| o.status.success()),
        "at least one concurrent updater must succeed"
    );
    assert_eq!(binary_version(&exe), format!("foffice {NEXT_VERSION}"));
    assert_no_temp_leftovers(&install_dir);
}

#[test]
fn background_auto_update_respects_opt_outs_and_never_blocks_foreground() {
    let work = tempfile::tempdir().expect("work dir");
    let install_dir = work.path().join("bin");
    let cache_dir = work.path().join("cache");
    let (exe, original_bytes) = install_real_foffice(&install_dir);
    let archive = package_archive(host_target_triple(), &fixtures().valid_v9);

    let opt_out_srv =
        start_standard_server(NEXT_VERSION, 1, None, archive.clone(), None, Duration::ZERO);
    for env_pair in [("FOFFICE_NO_AUTO_UPDATE", "1"), ("CI", "true")] {
        let out = run_installed(
            &exe,
            &["config", "--format", "json"],
            &opt_out_srv.base_url,
            &cache_dir,
            &[env_pair],
        );
        assert!(out.status.success());
        let _: serde_json::Value = serde_json::from_slice(&out.stdout).expect("pure json");
    }
    thread::sleep(Duration::from_millis(200));
    assert_eq!(opt_out_srv.request_count(), 0);
    assert_eq!(fs::read(&exe).expect("read"), original_bytes);

    let slow_cache = work.path().join("slow-cache");
    let slow_srv =
        start_standard_server(NEXT_VERSION, 1, None, archive, None, Duration::from_secs(5));
    let started = Instant::now();
    let out = run_installed(
        &exe,
        &["config", "--format", "json"],
        &slow_srv.base_url,
        &slow_cache,
        &[],
    );
    let elapsed = started.elapsed();
    assert!(out.status.success());
    assert!(
        elapsed < Duration::from_secs(3),
        "foreground command waited for background update ({elapsed:?})"
    );
    let _: serde_json::Value = serde_json::from_slice(&out.stdout).expect("pure json");
}

#[test]
fn background_auto_update_swaps_silently_for_next_invocation() {
    let work = tempfile::tempdir().expect("work dir");
    let install_dir = work.path().join("fast-bin");
    let cache_dir = work.path().join("fast-cache");
    let (exe, _orig) = install_real_foffice(&install_dir);
    let archive = package_archive(host_target_triple(), &fixtures().valid_v9);
    let server = start_standard_server(NEXT_VERSION, 1, None, archive, None, Duration::ZERO);

    if cfg!(windows) {
        // Piped Windows invocations skip spawning a background child until Rust stabilizes
        // CommandExt::inherit_handles(false); exercise the background updater path directly.
        let out = run_installed(
            &exe,
            &["update", "--background"],
            &server.base_url,
            &cache_dir,
            &[],
        );
        assert!(out.status.success());
        assert!(out.stdout.is_empty(), "background update must be silent");
        assert!(out.stderr.is_empty(), "background update must be silent");
        assert_eq!(binary_version(&exe), format!("foffice {NEXT_VERSION}"));
        return;
    }

    let out = run_installed(
        &exe,
        &["config", "--format", "json"],
        &server.base_url,
        &cache_dir,
        &[],
    );
    assert!(out.status.success());
    let _: serde_json::Value = serde_json::from_slice(&out.stdout).expect("pure json");

    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if binary_version(&exe) == format!("foffice {NEXT_VERSION}") {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!(
        "background auto-update did not swap binary within 10s (still {})",
        binary_version(&exe)
    );
}

#[test]
fn background_auto_update_skips_mcp_and_throttles_within_ttl() {
    let work = tempfile::tempdir().expect("work dir");
    let install_dir = work.path().join("bin");
    let cache_dir = work.path().join("cache");
    let (exe, original_bytes) = install_real_foffice(&install_dir);
    let archive = package_archive(host_target_triple(), &fixtures().valid_v9);
    let server = start_standard_server(NEXT_VERSION, 1, None, archive, None, Duration::ZERO);

    // `foffice mcp` with immediate EOF on stdin must never trigger background update checks.
    let mcp = run_installed(
        &exe,
        &["mcp", "--standalone"],
        &server.base_url,
        &cache_dir,
        &[],
    );
    let _ = mcp.status;
    thread::sleep(Duration::from_millis(200));
    assert_eq!(server.request_count(), 0);
    assert_eq!(fs::read(&exe).expect("read"), original_bytes);

    // Pre-populate a fresh update-state.json (checked 10s ago) and confirm TTL suppresses checks.
    fs::create_dir_all(&cache_dir).expect("cache dir");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    let state = serde_json::json!({
        "last_checked_unix": now.saturating_sub(10),
        "last_error_unix": null,
        "last_seen_version": NEXT_VERSION,
        "needs_cleanup": false
    });
    fs::write(
        cache_dir.join("update-state.json"),
        serde_json::to_vec(&state).expect("json"),
    )
    .expect("write state");

    let out = run_installed(
        &exe,
        &["config", "--format", "json"],
        &server.base_url,
        &cache_dir,
        &[],
    );
    assert!(out.status.success());
    thread::sleep(Duration::from_millis(200));
    assert_eq!(server.request_count(), 0);
    assert_eq!(fs::read(&exe).expect("read"), original_bytes);
}

#[test]
fn downgrade_via_tag_refuses_without_force_and_succeeds_with_force() {
    let work = tempfile::tempdir().expect("work dir");
    let install_dir = work.path().join("bin");
    let cache_dir = work.path().join("cache");
    let (exe, original_bytes) = install_real_foffice(&install_dir);

    let older_bin = compile_dummy(work.path(), "older_v0", "println!(\"foffice 0.0.1\");");
    let target = host_target_triple();
    let filename = archive_filename("0.0.1", target);
    let archive = package_archive(target, &older_bin);
    let sha = sha256_hex(&archive);

    let mut routes = HashMap::new();
    routes.insert(
        "/v0.0.1/SHA256SUMS.txt".to_owned(),
        MockReply::Static {
            status: 200,
            content_type: "text/plain",
            body: format!("{sha}  {filename}\n").into_bytes(),
            delay: Duration::ZERO,
        },
    );
    routes.insert(
        format!("/v0.0.1/{filename}"),
        MockReply::Static {
            status: 200,
            content_type: "application/octet-stream",
            body: archive,
            delay: Duration::ZERO,
        },
    );
    let server = MockReleaseServer::start(routes);

    let refused = run_installed(
        &exe,
        &["update", "--tag", "v0.0.1"],
        &server.base_url,
        &cache_dir,
        &[],
    );
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--force"));
    assert_eq!(fs::read(&exe).expect("read"), original_bytes);

    let forced = run_installed(
        &exe,
        &["update", "--tag", "v0.0.1", "--force"],
        &server.base_url,
        &cache_dir,
        &[],
    );
    assert!(
        forced.status.success(),
        "forced downgrade failed: {}",
        String::from_utf8_lossy(&forced.stderr)
    );
    assert_eq!(binary_version(&exe), "foffice 0.0.1");
}
