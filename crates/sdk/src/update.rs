//! `beep-companion update`: replaces this binary with a verified release from
//! `https://releases.flashmind.com/beep/companion`, checked against `SHA256SUMS`.

use reqwest::{Client, StatusCode, Url};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    env, fmt,
    fs::{self, File, OpenOptions},
    io::{self, Cursor, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    str::FromStr,
    time::Duration,
};
use tokio::task::{JoinError, spawn_blocking};

/// This binary's version.
const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// Default release location; `BEEP_COMPANION_BASE` overrides it, matching `install.sh`.
const BASE: &str = "https://releases.flashmind.com/beep/companion";

/// Outcome of `beep-companion update`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum UpdateOutcome {
    UpToDate {
        current: String,
        latest: String,
    },
    Ahead {
        current: String,
        latest: String,
    },
    Available {
        current: String,
        latest: String,
    },
    Updated {
        current: String,
        latest: String,
        path: PathBuf,
    },
}

/// Why the update stopped.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("bad version {0:?}")]
    BadVersion(String),
    #[error("bad download location {text:?}")]
    BadBase {
        text: String,
        #[source]
        source: <Url as FromStr>::Err,
    },
    #[error("could not set up downloads")]
    Client(#[source] reqwest::Error),
    #[error("could not reach {url}; is this machine online?")]
    Network {
        url: Url,
        #[source]
        source: reqwest::Error,
    },
    #[error("{url} answered {status}")]
    Status { url: Url, status: StatusCode },
    #[error("there is no beep-companion build for {os} on {arch}")]
    Platform {
        os: &'static str,
        arch: &'static str,
    },
    #[error("{archive} is not listed in SHA256SUMS")]
    NotListed { archive: String },
    #[error(
        "checksum mismatch for {archive} (expected {expected}, got {actual}); nothing was installed"
    )]
    Checksum {
        archive: String,
        expected: String,
        actual: String,
    },
    #[error("could not unpack {archive}")]
    Unpack {
        archive: String,
        #[source]
        source: io::Error,
    },
    #[error("{archive} holds no {binary}")]
    Missing {
        archive: String,
        binary: &'static str,
    },
    #[error(
        "cannot write to {}; rerun `beep-companion update` with sudo or update via your package manager",
        dir.display()
    )]
    NoPermission { dir: PathBuf },
    #[error("{action} {}", path.display())]
    Io {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("the update stopped")]
    Join(#[from] JoinError),
}

/// A release version: dot-separated numbers compared numerically.
#[derive(Debug, Clone)]
pub struct Version {
    text: String,
    parts: Vec<u64>,
}

impl FromStr for Version {
    type Err = UpdateError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bad = || UpdateError::BadVersion(text.to_owned());
        let trimmed = text.trim();
        let trimmed = trimmed.strip_prefix('v').unwrap_or(trimmed);
        let mut parts = trimmed
            .split('.')
            .map(|part| {
                if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(bad());
                }
                part.parse::<u64>().map_err(|_| bad())
            })
            .collect::<Result<Vec<_>, _>>()?;
        while parts.last() == Some(&0) {
            parts.pop();
        }
        Ok(Self {
            text: trimmed.to_owned(),
            parts,
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl PartialEq for Version {
    fn eq(&self, other: &Self) -> bool {
        self.parts == other.parts
    }
}

impl Eq for Version {}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.parts.cmp(&other.parts)
    }
}

/// Platforms that publish a `beep-companion` release binary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, strum::AsRefStr, strum::Display)]
pub enum Target {
    #[strum(serialize = "x86_64-unknown-linux-musl")]
    LinuxX86_64,
    #[strum(serialize = "aarch64-unknown-linux-musl")]
    LinuxAarch64,
    #[strum(serialize = "aarch64-apple-darwin")]
    MacAarch64,
    #[strum(serialize = "x86_64-apple-darwin")]
    MacX86_64,
    #[strum(serialize = "x86_64-pc-windows-msvc")]
    WindowsX86_64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, strum::AsRefStr)]
enum Format {
    #[strum(serialize = "tar.gz")]
    TarGz,
    #[strum(serialize = "zip")]
    Zip,
}

impl From<Target> for Format {
    fn from(target: Target) -> Self {
        match target {
            Target::WindowsX86_64 => Self::Zip,
            Target::LinuxX86_64 | Target::LinuxAarch64 | Target::MacAarch64 | Target::MacX86_64 => {
                Self::TarGz
            }
        }
    }
}

impl Target {
    pub fn current() -> Result<Self, UpdateError> {
        Self::detect(env::consts::OS, env::consts::ARCH)
    }

    pub fn detect(os: &'static str, arch: &'static str) -> Result<Self, UpdateError> {
        match (os, arch) {
            ("linux", "x86_64") => Ok(Self::LinuxX86_64),
            ("linux", "aarch64") => Ok(Self::LinuxAarch64),
            ("macos", "aarch64") => Ok(Self::MacAarch64),
            ("macos", "x86_64") => Ok(Self::MacX86_64),
            ("windows", "x86_64" | "aarch64") => Ok(Self::WindowsX86_64),
            _ => Err(UpdateError::Platform { os, arch }),
        }
    }

    pub fn archive(self, version: &Version) -> String {
        let format = Format::from(self);
        format!("beep-companion-{version}-{self}.{}", format.as_ref())
    }

    fn binary(self) -> &'static str {
        match Format::from(self) {
            Format::TarGz => "beep-companion",
            Format::Zip => "beep-companion.exe",
        }
    }
}

/// Checks for or installs the newest `beep-companion` release over this executable.
pub async fn run(check: bool) -> Result<UpdateOutcome, UpdateError> {
    let base = base();
    let current: Version = CURRENT.parse()?;
    let pinned = match env::var("BEEP_COMPANION_VERSION") {
        Ok(raw) if !raw.trim().is_empty() => Some(raw.parse::<Version>()?),
        _ => None,
    };
    let target = Target::current()?;
    let exe = this_binary()?;
    run_with(&base, &current, pinned.as_ref(), target, &exe, check).await
}

async fn run_with(
    base: &str,
    current: &Version,
    pinned: Option<&Version>,
    target: Target,
    exe: &Path,
    check: bool,
) -> Result<UpdateOutcome, UpdateError> {
    let client = client()?;
    let latest = match pinned {
        Some(version) => version.clone(),
        None => {
            let bytes = fetch(&client, &url(base, "latest.txt")?).await?;
            String::from_utf8_lossy(&bytes).parse::<Version>()?
        }
    };

    if pinned.is_none() {
        match current.cmp(&latest) {
            Ordering::Equal => {
                return Ok(UpdateOutcome::UpToDate {
                    current: current.to_string(),
                    latest: latest.to_string(),
                });
            }
            Ordering::Greater => {
                return Ok(UpdateOutcome::Ahead {
                    current: current.to_string(),
                    latest: latest.to_string(),
                });
            }
            Ordering::Less => {}
        }
    } else if current == &latest {
        return Ok(UpdateOutcome::UpToDate {
            current: current.to_string(),
            latest: latest.to_string(),
        });
    }

    if check {
        return Ok(UpdateOutcome::Available {
            current: current.to_string(),
            latest: latest.to_string(),
        });
    }

    // Fail before downloading when the destination directory is not writable.
    let probe = exe.to_path_buf();
    spawn_blocking(move || writable(&probe)).await??;

    let archive = target.archive(&latest);
    let packed = fetch(&client, &url(base, &format!("{latest}/{archive}"))?).await?;
    let sums = fetch(&client, &url(base, &format!("{latest}/SHA256SUMS"))?).await?;
    let dest = exe.to_path_buf();
    spawn_blocking(move || {
        verify(&archive, &packed, &String::from_utf8_lossy(&sums))?;
        let binary = unpack(target, &archive, &packed)?;
        replace(&dest, &binary)
    })
    .await??;

    Ok(UpdateOutcome::Updated {
        current: current.to_string(),
        latest: latest.to_string(),
        path: exe.to_path_buf(),
    })
}

fn base() -> String {
    env::var("BEEP_COMPANION_BASE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map_or_else(
            || BASE.to_owned(),
            |value| value.trim_end_matches('/').to_owned(),
        )
}

fn url(base: &str, path: &str) -> Result<Url, UpdateError> {
    let text = format!("{base}/{path}");
    Url::parse(&text).map_err(|source| UpdateError::BadBase { text, source })
}

fn client() -> Result<Client, UpdateError> {
    beep_proto::https::client()
        .user_agent(concat!("beep-companion/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(UpdateError::Client)
}

async fn fetch(client: &Client, url: &Url) -> Result<Vec<u8>, UpdateError> {
    let network = |source| UpdateError::Network {
        url: url.clone(),
        source,
    };
    let response = client.get(url.clone()).send().await.map_err(network)?;
    let status = response.status();
    if !status.is_success() {
        return Err(UpdateError::Status {
            url: url.clone(),
            status,
        });
    }
    Ok(response.bytes().await.map_err(network)?.to_vec())
}

fn verify(archive: &str, packed: &[u8], sums: &str) -> Result<(), UpdateError> {
    let expected = listed_sha256(sums, archive)
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| UpdateError::NotListed {
            archive: archive.to_owned(),
        })?;
    let actual = hex::encode(Sha256::digest(packed));
    if actual != expected {
        return Err(UpdateError::Checksum {
            archive: archive.to_owned(),
            expected,
            actual,
        });
    }
    Ok(())
}

/// Extracts the SHA-256 hex digest for `file` from a `SHA256SUMS` file.
fn listed_sha256<'a>(sums: &'a str, file: &str) -> Option<&'a str> {
    for line in sums.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };
        let name = name.strip_prefix('*').unwrap_or(name);
        if name == file && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hash);
        }
    }
    None
}

fn unpack(target: Target, archive: &str, packed: &[u8]) -> Result<Vec<u8>, UpdateError> {
    let unpack_error = |source| UpdateError::Unpack {
        archive: archive.to_owned(),
        source,
    };
    let found = match Format::from(target) {
        Format::TarGz => untar(packed, target.binary()),
        Format::Zip => unzip(packed, target.binary()),
    }
    .map_err(unpack_error)?;
    found.ok_or_else(|| UpdateError::Missing {
        archive: archive.to_owned(),
        binary: target.binary(),
    })
}

fn untar(packed: &[u8], binary: &str) -> io::Result<Option<Vec<u8>>> {
    let mut tarball = tar::Archive::new(flate2::read::GzDecoder::new(packed));
    for entry in tarball.entries()? {
        let mut entry = entry?;
        let named = entry.path()?.file_name().is_some_and(|name| name == binary);
        if named && entry.header().entry_type().is_file() {
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes)?;
            return Ok(Some(bytes));
        }
    }
    Ok(None)
}

fn unzip(packed: &[u8], binary: &str) -> io::Result<Option<Vec<u8>>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(packed))?;
    for index in 0..archive.len() {
        let mut file = archive.by_index(index)?;
        let named = file
            .enclosed_name()
            .is_some_and(|path| path.file_name().is_some_and(|name| name == binary));
        if named && file.is_file() {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            return Ok(Some(bytes));
        }
    }
    Ok(None)
}

fn this_binary() -> Result<PathBuf, UpdateError> {
    env::current_exe()
        .and_then(dunce::canonicalize)
        .map_err(|source| UpdateError::Io {
            action: "finding",
            path: PathBuf::from("this binary"),
            source,
        })
}

fn io_error(action: &'static str, path: &Path) -> impl FnOnce(io::Error) -> UpdateError {
    move |source| {
        if source.kind() == ErrorKind::PermissionDenied {
            let dir = path.parent().unwrap_or(path).to_owned();
            return UpdateError::NoPermission { dir };
        }
        UpdateError::Io {
            action,
            path: path.to_owned(),
            source,
        }
    }
}

fn staged(exe: &Path) -> PathBuf {
    let name = exe
        .file_name()
        .map_or_else(|| "beep-companion".into(), |name| name.to_string_lossy());
    exe.with_file_name(format!(".{name}.new"))
}

fn writable(exe: &Path) -> Result<(), UpdateError> {
    let path = staged(exe);
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&path)
        .map_err(io_error("writing", &path))?;
    fs::remove_file(&path).map_err(io_error("removing", &path))
}

fn replace(exe: &Path, binary: &[u8]) -> Result<(), UpdateError> {
    let fresh = staged(exe);
    let written = write_fresh(exe, &fresh, binary);
    let swapped = written.and_then(|()| swap(exe, &fresh));
    if swapped.is_err() {
        let _ = fs::remove_file(&fresh);
    }
    swapped
}

fn write_fresh(exe: &Path, fresh: &Path, binary: &[u8]) -> Result<(), UpdateError> {
    let permissions = fs::metadata(exe)
        .map_err(io_error("reading", exe))?
        .permissions();
    let mut file = File::create(fresh).map_err(io_error("writing", fresh))?;
    file.write_all(binary)
        .and_then(|()| file.sync_all())
        .map_err(io_error("writing", fresh))?;
    drop(file);
    fs::set_permissions(fresh, permissions).map_err(io_error("setting permissions on", fresh))
}

#[cfg(not(windows))]
fn swap(exe: &Path, fresh: &Path) -> Result<(), UpdateError> {
    fs::rename(fresh, exe).map_err(io_error("replacing", exe))
}

#[cfg(windows)]
fn swap(exe: &Path, fresh: &Path) -> Result<(), UpdateError> {
    swap_aside(exe, fresh, &aside(exe))
}

#[cfg(any(windows, test))]
fn aside(exe: &Path) -> PathBuf {
    let mut name = exe.as_os_str().to_owned();
    name.push(".old");
    PathBuf::from(name)
}

#[cfg(any(windows, test))]
fn swap_aside(exe: &Path, fresh: &Path, old: &Path) -> Result<(), UpdateError> {
    match fs::remove_file(old) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(source) => {
            return Err(UpdateError::Io {
                action: "removing the copy an earlier update left (is a beep-companion still running from it?)",
                path: old.to_owned(),
                source,
            });
        }
    }
    fs::rename(exe, old).map_err(io_error("moving aside", exe))?;
    if let Err(e) = fs::rename(fresh, exe) {
        let _ = fs::rename(old, exe);
        return Err(io_error("replacing", exe)(e));
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/update.rs"]
mod tests;
