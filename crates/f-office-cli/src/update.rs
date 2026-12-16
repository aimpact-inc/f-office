//! `foffice update`: checks `https://f-office.org/releases/latest.json` (with automatic fallback
//! to GitHub Releases `SHA256SUMS.txt`), verifies SHA-256 and pre-swap execution, and swaps the
//! binary atomically across Unix and Windows.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};

use crate::args::{UpdateArgs, UpdateHiddenArgs};
use crate::context::Context;
use crate::failure::{ErrorKind, Failure};
use crate::files::{self, BoundedReadError};
use crate::http;
use crate::output::{Format, Out, escaped};
use crate::skill;

pub(crate) mod background;
pub(crate) mod origin;
pub(crate) mod swap;
mod version;

pub(crate) use background::maybe_trigger_background_update;
use version::Version;

/// Protocol generation of this `foffice` binary. Background auto-updates stay within the same
/// generation so a future daemon protocol change never ambushes an active session.
pub(crate) const CURRENT_GENERATION: u32 = 1;

/// GitHub repository hosting official `foffice` release archives.
const REPO: &str = "f-hq/f-office";

/// Default hosted manifest URL served by `f-office.org`.
const DEFAULT_MANIFEST_URL: &str = "https://f-office.org/releases/latest.json";

/// Supported manifest schema version.
const SUPPORTED_SCHEMA: u32 = 1;

/// The most bytes that a release archive may unpack to, and that its `foffice` entry may hold:
/// 512 MiB, about 7 times the size of `foffice` 0.4 (77 MB), so that a broken or hostile archive
/// cannot fill the memory.
const MAX_UNPACKED_BYTES: u64 = 512 * 1024 * 1024;

/// Hosted JSON manifest returned by `GET /releases/latest.json`.
#[derive(Debug, Deserialize)]
struct ReleaseManifest {
    schema: u32,
    generation: u32,
    version: String,
    #[serde(default)]
    min_updater_version: Option<String>,
    targets: BTreeMap<String, ManifestTarget>,
}

/// One platform target inside [`ReleaseManifest`].
#[derive(Debug, Deserialize)]
struct ManifestTarget {
    url: String,
    sha256: String,
}

/// Resolved release target ready for version/generation checks and download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedRelease {
    /// Target version.
    pub(crate) version: Version,
    /// What the release manifest says about the binaries that may install the release. `None`
    /// when only `SHA256SUMS.txt` answered, which says nothing of it.
    pub(crate) compatibility: Option<Compatibility>,
    /// Archive download URL.
    pub(crate) download_url: String,
    /// Archive filename (used to pick `.tar.gz` vs `.zip` extraction).
    pub(crate) filename: String,
    /// Expected lowercase 64-character hex SHA-256 digest.
    pub(crate) sha256: String,
}

/// What a release manifest says about the binaries that may install its release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Compatibility {
    /// Protocol generation advertised by the release.
    pub(crate) generation: u32,
    /// Minimum updater version required to self-update automatically.
    pub(crate) min_updater_version: Option<Version>,
}

/// Endpoint configuration for fetching release metadata (parameterized for tests).
#[derive(Debug, Clone)]
pub(crate) struct ReleaseSources {
    /// Optional primary JSON manifest URL (`latest.json`).
    pub(crate) manifest_url: Option<String>,
    /// Fallback (or explicit-tag) base URL hosting `SHA256SUMS.txt` and archives.
    pub(crate) checksums_base_url: String,
}

/// Reply of `foffice update`.
#[derive(Debug, Serialize)]
pub(crate) struct UpdateReply {
    pub(crate) current_version: String,
    pub(crate) target_version: String,
    pub(crate) target_triple: String,
    pub(crate) updated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) refreshed_skills: Vec<PathBuf>,
    /// Whether the target version is newer than the current one, which the human reply says
    /// when nothing was installed.
    #[serde(skip)]
    pub(crate) update_available: bool,
}

/// Parsed entry from `SHA256SUMS.txt` matching this platform.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ReleaseAsset {
    /// Expected lowercase 64-char hex SHA-256 digest.
    pub(crate) sha256: String,
    /// Archive filename (e.g. `foffice-v0.4.0-aarch64-unknown-linux-gnu.tar.gz`).
    pub(crate) filename: String,
    /// The version of the archive's file name (e.g. `0.4.0`).
    pub(crate) version: Version,
}

/// Runs `foffice update` (interactive or silent `--background`).
///
/// # Errors
///
/// In foreground mode, returns an error when this platform has no release target, install origin
/// belongs to a package manager, manifest/download/SHA-256/pre-swap checks fail, or replacement
/// fails. In `--background` mode, all errors fail open silently and exit 0.
pub(crate) fn run(args: &UpdateArgs, context: &Context, out: &mut Out<'_>) -> Result<(), Failure> {
    if args.hidden.background {
        run_background(context.user_agent());
        return Ok(());
    }
    let target = current_target()?;
    let sources = resolve_sources(args.tag.as_deref());
    let exe_path = current_exe_path()?;
    let reply = execute_update(
        &sources,
        target,
        env!("CARGO_PKG_VERSION"),
        args,
        &exe_path,
        context.user_agent(),
    )?;
    background::record_outcome(true, Some(&reply.target_version), reply.updated);
    write_reply(&reply, out);
    Ok(())
}

fn run_background(user_agent: &str) {
    let Ok(target) = current_target() else {
        return;
    };
    let Ok(exe_path) = current_exe_path() else {
        return;
    };
    let sources = resolve_sources(None);
    let args = UpdateArgs {
        check: false,
        tag: None,
        refresh_skill: false,
        force: false,
        hidden: UpdateHiddenArgs { background: true },
    };
    match execute_update(
        &sources,
        target,
        env!("CARGO_PKG_VERSION"),
        &args,
        &exe_path,
        user_agent,
    ) {
        Ok(reply) => {
            background::record_outcome(true, Some(&reply.target_version), reply.updated);
        }
        Err(_) => {
            background::record_outcome(false, None, false);
        }
    }
}

fn current_exe_path() -> Result<PathBuf, Failure> {
    std::env::current_exe().map_err(|error| {
        Failure::new(
            ErrorKind::OutputUnwritable,
            format!("cannot locate current foffice executable: {error}"),
        )
    })
}

fn resolve_sources(tag: Option<&str>) -> ReleaseSources {
    let override_base = url_variable("FOFFICE_RELEASES_URL");
    let fallback_override = url_variable("FOFFICE_FALLBACK_RELEASES_URL");

    if let Some(raw_tag) = tag {
        let normalized = normalize_tag(raw_tag);
        let checksums_base_url = match override_base {
            Some(base) => format!("{base}/{normalized}"),
            None => format!("https://github.com/{REPO}/releases/download/{normalized}"),
        };
        return ReleaseSources {
            manifest_url: None,
            checksums_base_url,
        };
    }

    let manifest_url = Some(match &override_base {
        Some(base) => format!("{base}/releases/latest.json"),
        None => DEFAULT_MANIFEST_URL.to_owned(),
    });
    let checksums_base_url = fallback_override.unwrap_or_else(|| match override_base {
        Some(base) => base,
        None => format!("https://github.com/{REPO}/releases/latest/download"),
    });
    ReleaseSources {
        manifest_url,
        checksums_base_url,
    }
}

/// The URL in the environment variable `name` without its trailing `/`, when it is set, is
/// Unicode and is not empty.
fn url_variable(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|url| url.trim_end_matches('/').to_owned())
        .filter(|url| !url.is_empty())
}

fn normalize_tag(raw: &str) -> String {
    if raw.starts_with('v') {
        raw.to_owned()
    } else {
        format!("v{raw}")
    }
}

/// Core update routine, parameterized over `sources`, `target`, `current_version`, and `dest` so
/// unit and integration tests can exercise every path against a local HTTP server.
pub(crate) fn execute_update(
    sources: &ReleaseSources,
    target: &str,
    current_version: &str,
    args: &UpdateArgs,
    dest: &Path,
    user_agent: &str,
) -> Result<UpdateReply, Failure> {
    let current = Version::parse(current_version).map_err(|error| {
        Failure::new(
            ErrorKind::Usage,
            format!("the version of this foffice: {error}"),
        )
    })?;
    let agent = http::agent();
    let release = fetch_release(&agent, sources, target, user_agent)?;
    if let Some(early) = check_update_policy(&release, target, &current, args, dest)? {
        return Ok(early);
    }

    let archive = fetch_bytes(&agent, &release.download_url, user_agent)?;
    verify_sha256(&release.filename, &archive, &release.sha256)?;
    let binary = extract_binary(&release.filename, &archive)?;
    let target_version = release.version.to_string();
    let outcome = swap::swap_in(dest, &binary, &target_version, !args.hidden.background)?;
    let updated = outcome == swap::SwapOutcome::Swapped;

    let refreshed_skills = if updated && args.refresh_skill {
        skill::refresh_installed()?
    } else {
        Vec::new()
    };

    Ok(UpdateReply {
        current_version: current.to_string(),
        target_version,
        target_triple: target.to_owned(),
        updated,
        path: updated.then(|| dest.to_path_buf()),
        refreshed_skills,
        update_available: release.version > current,
    })
}

fn check_update_policy(
    release: &ResolvedRelease,
    target: &str,
    current: &Version,
    args: &UpdateArgs,
    dest: &Path,
) -> Result<Option<UpdateReply>, Failure> {
    let skip_reply = || UpdateReply {
        current_version: current.to_string(),
        target_version: release.version.to_string(),
        target_triple: target.to_owned(),
        updated: false,
        path: None,
        refreshed_skills: Vec::new(),
        update_available: release.version > *current,
    };

    match &release.compatibility {
        Some(compatibility) => {
            if let Some(min_ver) = &compatibility.min_updater_version
                && min_ver > current
            {
                if args.hidden.background {
                    return Ok(Some(skip_reply()));
                }
                return Err(min_updater_error(min_ver, current));
            }
            if compatibility.generation != CURRENT_GENERATION && !args.force {
                if args.hidden.background {
                    return Ok(Some(skip_reply()));
                }
                return Err(generation_mismatch_error(release, compatibility.generation));
            }
        }
        // The background update keeps within the generation, which only the manifest gives.
        None if args.hidden.background => return Err(unchecked_compatibility_error()),
        // A person who runs `foffice update` takes the release that `SHA256SUMS.txt` names.
        None => {}
    }

    let needs_install = should_install(release, current, args)?;
    if args.check || !needs_install {
        return Ok(Some(skip_reply()));
    }

    check_install_origin(dest, args.hidden.background)?;
    if args.hidden.background && !origin::detect(dest).is_standalone() {
        return Ok(Some(skip_reply()));
    }
    Ok(None)
}

fn should_install(
    release: &ResolvedRelease,
    current: &Version,
    args: &UpdateArgs,
) -> Result<bool, Failure> {
    if args.tag.is_some() {
        if *current > release.version && !args.force {
            return Err(Failure::new(
                ErrorKind::Usage,
                format!(
                    "foffice {} is older than installed {current}: pass --force to downgrade",
                    release.version
                ),
            ));
        }
        return Ok(release.version != *current || args.force);
    }
    Ok(release.version > *current)
}

fn check_install_origin(dest: &Path, background: bool) -> Result<(), Failure> {
    let detected = origin::detect(dest);
    if detected.is_standalone() || background {
        return Ok(());
    }
    let hint = detected.upgrade_hint().unwrap_or("reinstall foffice");
    Err(Failure::new(
        ErrorKind::OutputUnwritable,
        format!(
            "self-update is disabled because {} is managed by {}: run `{hint}`",
            dest.display(),
            detected.label()
        ),
    ))
}

fn min_updater_error(min_ver: &Version, current_version: &Version) -> Failure {
    let reinstall = if cfg!(windows) {
        "irm https://f-office.org/install.ps1 | iex"
    } else {
        "curl -LsSf https://f-office.org/install.sh | sh"
    };
    Failure::new(
        ErrorKind::Network,
        format!(
            "foffice {current_version} is too old to self-update (requires >= {min_ver}); reinstall with `{reinstall}`"
        ),
    )
}

fn generation_mismatch_error(release: &ResolvedRelease, generation: u32) -> Failure {
    Failure::new(
        ErrorKind::Usage,
        format!(
            "foffice {} uses release generation {generation} (this binary is generation {}): pass --force to install across generations",
            release.version, CURRENT_GENERATION
        ),
    )
}

fn unchecked_compatibility_error() -> Failure {
    Failure::new(
        ErrorKind::Network,
        "the release manifest did not answer, and SHA256SUMS.txt does not give the release \
         generation or the minimum updater: a background update installs only a release that \
         it can check",
    )
}

/// Reads the version `text` that `source` gives.
fn release_version(source: &str, text: &str) -> Result<Version, Failure> {
    Version::parse(text)
        .map_err(|error| Failure::new(ErrorKind::Network, format!("{source}: {error}")))
}

fn fetch_release(
    agent: &ureq::Agent,
    sources: &ReleaseSources,
    target: &str,
    user_agent: &str,
) -> Result<ResolvedRelease, Failure> {
    if let Some(manifest_url) = &sources.manifest_url
        && let Ok(resolved) = fetch_manifest_release(agent, manifest_url, target, user_agent)
    {
        return Ok(resolved);
    }
    fetch_checksums_release(agent, &sources.checksums_base_url, target, user_agent)
}

fn fetch_manifest_release(
    agent: &ureq::Agent,
    manifest_url: &str,
    target: &str,
    user_agent: &str,
) -> Result<ResolvedRelease, Failure> {
    let text = fetch_text(agent, manifest_url, user_agent)?;
    let manifest: ReleaseManifest = serde_json::from_str(&text).map_err(|error| {
        Failure::new(
            ErrorKind::Network,
            format!("{manifest_url}: invalid release manifest JSON: {error}"),
        )
    })?;
    if manifest.schema != SUPPORTED_SCHEMA {
        return Err(Failure::new(
            ErrorKind::Network,
            format!(
                "{manifest_url}: unsupported manifest schema {}",
                manifest.schema
            ),
        ));
    }
    let entry = manifest.targets.get(target).ok_or_else(|| {
        Failure::new(
            ErrorKind::Network,
            format!("{manifest_url}: no release entry for {target}"),
        )
    })?;
    let filename = entry
        .url
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("foffice-archive")
        .to_owned();
    let min_updater_version = (manifest.min_updater_version.as_deref())
        .map(|text| release_version(manifest_url, text))
        .transpose()?;
    Ok(ResolvedRelease {
        version: release_version(manifest_url, &manifest.version)?,
        compatibility: Some(Compatibility {
            generation: manifest.generation,
            min_updater_version,
        }),
        download_url: entry.url.clone(),
        filename,
        sha256: entry.sha256.to_ascii_lowercase(),
    })
}

fn fetch_checksums_release(
    agent: &ureq::Agent,
    base_url: &str,
    target: &str,
    user_agent: &str,
) -> Result<ResolvedRelease, Failure> {
    let sums = fetch_text(agent, &format!("{base_url}/SHA256SUMS.txt"), user_agent)?;
    let asset = find_asset(&sums, target)?;
    Ok(ResolvedRelease {
        version: asset.version,
        compatibility: None,
        download_url: format!("{base_url}/{}", asset.filename),
        filename: asset.filename,
        sha256: asset.sha256,
    })
}

/// Returns the supported release target triple for the current compile target.
pub(crate) fn current_target() -> Result<&'static str, Failure> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Ok("aarch64-apple-darwin"),
        ("macos", "x86_64") => Ok("x86_64-apple-darwin"),
        ("linux", "aarch64") => Ok("aarch64-unknown-linux-gnu"),
        ("linux", "x86_64") => Ok("x86_64-unknown-linux-gnu"),
        ("windows", "x86_64") => Ok("x86_64-pc-windows-msvc"),
        (os, arch) => Err(Failure::new(
            ErrorKind::Target,
            format!(
                "no prebuilt release binary for {arch}-{os}: install via cargo install f-office-cli"
            ),
        )),
    }
}

/// Parses `SHA256SUMS.txt` and finds the release archive matching `target`.
pub(crate) fn find_asset(sums: &str, target: &str) -> Result<ReleaseAsset, Failure> {
    let ext = if target.contains("windows") {
        ".zip"
    } else {
        ".tar.gz"
    };
    let suffix = format!("-{target}{ext}");
    for line in sums.lines() {
        let mut parts = line.split_whitespace();
        let (Some(sha), Some(raw_name)) = (parts.next(), parts.next()) else {
            continue;
        };
        let filename = raw_name.trim_start_matches('*');
        if let Some(stem) = filename
            .strip_prefix("foffice-v")
            .and_then(|rest| rest.strip_suffix(&suffix))
        {
            return Ok(ReleaseAsset {
                sha256: sha.to_ascii_lowercase(),
                filename: filename.to_owned(),
                version: release_version("SHA256SUMS.txt", stem)?,
            });
        }
    }
    Err(Failure::new(
        ErrorKind::Network,
        format!("no release archive for {target} found in SHA256SUMS.txt"),
    ))
}

/// Verifies `bytes` against `expected_sha`.
pub(crate) fn verify_sha256(name: &str, bytes: &[u8], expected_sha: &str) -> Result<(), Failure> {
    let actual = http::sha256_hex(bytes);
    if actual == expected_sha.to_ascii_lowercase() {
        Ok(())
    } else {
        Err(Failure::new(
            ErrorKind::Network,
            format!("SHA-256 mismatch for {name}: expected {expected_sha}, got {actual}"),
        ))
    }
}

/// Extracts `foffice` / `foffice.exe` bytes from a `.tar.gz` or `.zip` release archive, which
/// may unpack to at most [`MAX_UNPACKED_BYTES`].
pub(crate) fn extract_binary(filename: &str, archive: &[u8]) -> Result<Vec<u8>, Failure> {
    extract_binary_with_limit(filename, archive, MAX_UNPACKED_BYTES)
}

/// Extracts `foffice` / `foffice.exe` bytes from a `.tar.gz` or `.zip` release archive, which
/// may unpack to at most `max_unpacked_bytes`.
pub(crate) fn extract_binary_with_limit(
    filename: &str,
    archive: &[u8],
    max_unpacked_bytes: u64,
) -> Result<Vec<u8>, Failure> {
    if Path::new(filename)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
    {
        extract_from_zip(archive, max_unpacked_bytes)
    } else if filename.to_ascii_lowercase().ends_with(".tar.gz") {
        extract_from_tar_gz(archive, max_unpacked_bytes)
    } else {
        Err(Failure::new(
            ErrorKind::Network,
            format!("unsupported release archive format: {filename}"),
        ))
    }
}

/// The failure of an archive that unpacks to more than `max_unpacked_bytes`.
fn unpacked_too_large(what: &str, max_unpacked_bytes: u64) -> Failure {
    Failure::new(
        ErrorKind::Network,
        format!(
            "{what} unpacks to more than {max_unpacked_bytes} bytes: the release archive is broken"
        ),
    )
}

/// Extracts `foffice.exe` from a Windows release ZIP archive.
fn extract_from_zip(archive: &[u8], max_unpacked_bytes: u64) -> Result<Vec<u8>, Failure> {
    let mut zip = zip::ZipArchive::new(Cursor::new(archive)).map_err(|error| {
        Failure::new(ErrorKind::Network, format!("invalid zip archive: {error}"))
    })?;
    for index in 0..zip.len() {
        let entry = zip.by_index(index).map_err(|error| {
            Failure::new(ErrorKind::Network, format!("reading zip entry: {error}"))
        })?;
        let raw_name = entry.name().map_err(|error| {
            Failure::new(
                ErrorKind::Network,
                format!("reading zip entry name: {error}"),
            )
        })?;
        let name = raw_name.trim_start_matches("./");
        if name == "foffice.exe" || name.ends_with("/foffice.exe") {
            return files::read_bounded(entry, max_unpacked_bytes).map_err(|error| match error {
                BoundedReadError::TooLarge => {
                    unpacked_too_large("foffice.exe of the zip archive", max_unpacked_bytes)
                }
                BoundedReadError::Read(error) => Failure::new(
                    ErrorKind::Network,
                    format!("extracting foffice.exe: {error}"),
                ),
            });
        }
    }
    Err(Failure::new(
        ErrorKind::Network,
        "release zip archive does not contain foffice.exe",
    ))
}

/// Extracts `foffice` from a POSIX ustar `.tar.gz` archive without extra crate dependencies.
fn extract_from_tar_gz(archive: &[u8], max_unpacked_bytes: u64) -> Result<Vec<u8>, Failure> {
    let decoder = GzDecoder::new(Cursor::new(archive));
    let tar = files::read_bounded(decoder, max_unpacked_bytes).map_err(|error| match error {
        BoundedReadError::TooLarge => unpacked_too_large("the tar.gz archive", max_unpacked_bytes),
        BoundedReadError::Read(error) => Failure::new(
            ErrorKind::Network,
            format!("decompressing tar.gz archive: {error}"),
        ),
    })?;
    let mut offset = 0usize;
    while let Some(header) = tar.get(offset..offset + 512) {
        if header.iter().all(|b| *b == 0) {
            break;
        }
        let name = tar_header_name(header);
        let size = tar_header_size(header)?;
        let data_start = offset + 512;
        let data_end = data_start
            .checked_add(size)
            .ok_or_else(|| Failure::new(ErrorKind::Network, "tar entry size overflow"))?;
        let payload = tar
            .get(data_start..data_end)
            .ok_or_else(|| Failure::new(ErrorKind::Network, "truncated tar archive"))?;
        let clean = name.trim_start_matches("./");
        if clean == "foffice" || clean.ends_with("/foffice") {
            return Ok(payload.to_vec());
        }
        let padded = size.div_ceil(512) * 512;
        offset = data_start.saturating_add(padded);
    }
    Err(Failure::new(
        ErrorKind::Network,
        "release tar.gz archive does not contain foffice",
    ))
}

fn tar_header_name(header: &[u8]) -> String {
    let raw = header.get(..100).unwrap_or_default();
    let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
    String::from_utf8_lossy(raw.get(..end).unwrap_or_default()).into_owned()
}

fn tar_header_size(header: &[u8]) -> Result<usize, Failure> {
    let raw = header.get(124..136).unwrap_or_default();
    let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
    let text = std::str::from_utf8(raw.get(..end).unwrap_or_default())
        .unwrap_or("")
        .trim();
    if text.is_empty() {
        return Ok(0);
    }
    usize::from_str_radix(text, 8).map_err(|error| {
        Failure::new(
            ErrorKind::Network,
            format!("invalid tar entry size `{text}`: {error}"),
        )
    })
}

fn fetch_text(agent: &ureq::Agent, url: &str, user_agent: &str) -> Result<String, Failure> {
    let bytes = fetch_bytes(agent, url, user_agent)?;
    String::from_utf8(bytes).map_err(|error| {
        Failure::new(
            ErrorKind::Network,
            format!("{url}: reply is not UTF-8: {error}"),
        )
    })
}

fn fetch_bytes(agent: &ureq::Agent, url: &str, user_agent: &str) -> Result<Vec<u8>, Failure> {
    let mut response = agent
        .get(url)
        .header("User-Agent", user_agent)
        .call()
        .map_err(|error| http::network_error(&format!("GET {url}"), &error))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(Failure::new(
            ErrorKind::Network,
            format!("GET {url} returned HTTP {status}"),
        ));
    }
    response
        .body_mut()
        .with_config()
        .limit(100 * 1024 * 1024)
        .read_to_vec()
        .map_err(|error| http::network_error(&format!("reading {url}"), &error))
}

pub(crate) fn write_reply(reply: &UpdateReply, out: &mut Out<'_>) {
    match out.format {
        Format::Json => {
            if let Ok(value) = serde_json::to_value(reply) {
                out.json(&value);
            }
        }
        Format::Quiet => out.data(&reply.target_version),
        Format::Agent => {
            out.data("current_version\ttarget_version\tupdated\tpath");
            let path = reply
                .path
                .as_deref()
                .map_or(String::new(), |p| p.display().to_string());
            out.data(format!(
                "{}\t{}\t{}\t{}",
                escaped(&reply.current_version),
                escaped(&reply.target_version),
                reply.updated,
                escaped(&path),
            ));
        }
        Format::Human => {
            let p = out.palette();
            if reply.updated {
                out.data(format!(
                    "{} foffice {} -> {} {}",
                    p.success("Updated"),
                    reply.current_version,
                    p.success(&reply.target_version),
                    p.dim(format_args!(
                        "({})",
                        reply
                            .path
                            .as_deref()
                            .map_or_else(|| String::from("foffice"), |p| p.display().to_string())
                    ))
                ));
            } else if reply.update_available {
                out.data(format!(
                    "{} foffice {} -> {} {}",
                    p.warning("Update available:"),
                    reply.current_version,
                    p.bold(&reply.target_version),
                    p.dim("(run `foffice update` to install)")
                ));
            } else {
                out.data(format!(
                    "{}",
                    p.success(format_args!(
                        "foffice {} is already up to date",
                        reply.current_version
                    ))
                ));
            }
        }
    }
}
