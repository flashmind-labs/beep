//! What the machine has, for `Report::Env`: OS, tools on `PATH`, which CLIs
//! are signed in, Android emulators.

mod apps;
mod gpu;
mod latest;
pub(crate) mod locate;
mod probe;
pub(crate) mod syncthing;

pub(crate) use latest::{Probes, changed, fresh, machine};
pub(crate) use probe::{beside, output};
use probe::{first_line, ran};

use crate::process::spawn_env::{self, Scope};
use beep_proto::node::harness::parse_version;
use beep_proto::node::{EnvReport, Login, ToolInfo};
#[cfg(windows)]
use std::time::Duration;
use std::{
    env,
    path::{Path, PathBuf},
};
use tokio::sync::OnceCell;
#[cfg(windows)]
use tokio::time::timeout;

/// How long listing and looking into the WSL distributions may take.
#[cfg(windows)]
const WSL_LIMIT: Duration = Duration::from_secs(20);

/// Tools worth knowing about, with the arguments that print their version.
const KNOWN_TOOLS: &[(&str, &[&str])] = &[
    ("git", &["--version"]),
    ("gh", &["--version"]),
    ("teacli", &["--version"]),
    ("docker", &["--version"]),
    ("cargo", &["--version"]),
    ("node", &["--version"]),
    ("python3", &["--version"]),
    ("go", &["version"]),
    ("just", &["--version"]),
    ("claude", &["--version"]),
    ("codex", &["--version"]),
    ("agy", &["--version"]),
    ("pi", &["--version"]),
    ("omp", &["--version"]),
    ("grok", &["--version"]),
    ("flsh", &["--version"]),
    ("opencode", &["--version"]),
    ("kubectl", &["version", "--client"]),
    ("adb", &["version"]),
    ("xcodebuild", &["-version"]),
    ("brew", &["--version"]),
    ("vork", &["--version"]),
];

/// What the machine has, its WSL distributions looked into beside the rest.
pub async fn probe() -> EnvReport {
    let (report, wsl) = tokio::join!(probe_machine(), wsl());
    EnvReport { wsl, ..report }
}

/// The WSL distributions of a Windows machine, within `WSL_LIMIT`.
#[cfg(windows)]
async fn wsl() -> Vec<beep_proto::node::WslDistro> {
    timeout(WSL_LIMIT, crate::machine::wsl::report())
        .await
        .unwrap_or_else(|_| {
            log::warn!(
                "the WSL distributions took over {} s to list",
                WSL_LIMIT.as_secs()
            );
            Vec::new()
        })
}

#[cfg(not(windows))]
async fn wsl() -> Vec<beep_proto::node::WslDistro> {
    Vec::new()
}

async fn probe_machine() -> EnvReport {
    let (tools, found) = probe_tools(ToolScope::All).await;
    let home = dirs::home_dir();
    let at = |name: &str| {
        found
            .iter()
            .find(|(found, _)| *found == name)
            .map(|(_, program)| program.clone())
    };
    let mut logins = Vec::new();

    if let Some(program) = at("claude") {
        let claude = login(
            "claude",
            &program,
            &["auth", "status"],
            claude_logged_in,
            claude_account,
        )
        .await;
        logins.push(claude);
    }

    if let Some(program) = at("codex") {
        logins.push(login("codex", &program, &["login", "status"], |_| None, |_| None).await);
    }
    if let Some(program) = at("opencode") {
        let opencode = login(
            "opencode",
            &program,
            &["auth", "list"],
            opencode_logged_in,
            |_| None,
        )
        .await;
        logins.push(or_shared_key(opencode));
    }
    // It has no status command: listing its models fails when signed out.
    if let Some(program) = at("agy") {
        logins.push(login("agy", &program, &["models"], |_| None, |_| None).await);
    }
    // Signed in when its sign-in file is there; never read.
    if at("pi").is_some() {
        let file = has_file(home.as_deref(), ".pi/agent/auth.json").await;
        logins.push(or_shared_key(stored("pi", file)));
    }
    if at("omp").is_some() {
        let signed_in = match omp_data_dir_with(&|name| env::var_os(name), home.as_deref()) {
            Some(dir) => tokio::task::spawn_blocking(move || omp_has_credentials(&dir))
                .await
                .unwrap_or(false),
            None => false,
        };
        logins.push(or_shared_key(stored("omp", signed_in)));
    }
    // `grok models` says how it is signed in, and exits 0 either way.
    if let Some(program) = at("grok") {
        let mut grok = login("grok", &program, &["models"], grok_logged_in, |_| None).await;

        // An expired token reads as signed out once: that run refreshes it.
        if !grok.signed_in {
            grok = login("grok", &program, &["models"], grok_logged_in, |_| None).await;
        }
        logins.push(grok);
    }
    if let Some(program) = at("gh") {
        logins.push(login("gh", &program, &["auth", "status"], |_| None, gh_account).await);
    }
    EnvReport {
        os: env::consts::OS.to_owned(),
        os_version: os_version().await,
        arch: env::consts::ARCH.to_owned(),
        hostname: output("hostname", &[])
            .await
            .as_deref()
            .and_then(first_line)
            .unwrap_or_default(),
        cpus: std::thread::available_parallelism()
            .map_or(0, |n| u32::try_from(n.get()).unwrap_or(u32::MAX)),
        memory_mb: memory_mb().await.unwrap_or(0),
        home: dirs::home_dir()
            .map(|home| home.display().to_string())
            .unwrap_or_default(),
        tools,
        logins,
        avds: avds().await,
        apps: apps::apps().await,
        gpus: gpu::gpus().await,
        syncthing: syncthing::folders(&syncthing::default_homes(), dirs::home_dir().as_deref())
            .await
            .unwrap_or_default(),
        // Filled in by the status stream, which knows the installs.
        adapters: Vec::new(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        // Filled in by `probe`, at the same time.
        wsl: Vec::new(),
    }
}

pub(crate) enum ToolScope {
    All,
    Updatable,
}

/// The tools available to node processes and their executable paths.
pub(crate) async fn probe_tools(scope: ToolScope) -> (Vec<ToolInfo>, Vec<(&'static str, PathBuf)>) {
    let mut tools = Vec::new();
    // Found as the processes the node starts find them, with the tools it
    // installed.
    let path = spawn_env::search_path();
    let home = dirs::home_dir();
    let mut found: Vec<(&str, PathBuf)> = Vec::new();

    for (name, args) in KNOWN_TOOLS {
        if matches!(scope, ToolScope::Updatable) && !matches!(*name, "gh" | "teacli" | "flsh") {
            continue;
        }
        // Also in the install folders the agents are started from, which a
        // service's bare `PATH` leaves out.
        let program = locate::searched(name, path.as_ref(), home.as_deref());
        if let Some(program) = program {
            let version = match ran(&program, args, Scope::Probe).await {
                // A stub that only says what is missing, like `xcodebuild`
                // with no Xcode, is not the tool.
                Some((false, _)) => continue,
                Some((true, text)) => first_line(&text).map(|line| tool_version(name, &line)),
                None => None,
            };
            tools.push(ToolInfo {
                name: (*name).to_owned(),
                version,
            });
            found.push((name, program));
        }
    }
    (tools, found)
}

/// The bare version in `line`, what tool `name` printed first: `0.162.1`
/// for `codex-cli 0.162.1`, `2.2.5` for `opencode v2.2.5`, `1.22.0` for
/// `go version go1.22.0 linux/amd64`. A line with no version in it is kept
/// as it is.
fn tool_version(name: &str, line: &str) -> String {
    let words: Vec<&str> = line
        .split_whitespace()
        .map(|word| {
            word.strip_prefix(name)
                .filter(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
                .unwrap_or(word)
        })
        .collect();
    parse_version(&words.join(" ")).unwrap_or_else(|| line.to_owned())
}

/// Whether `tool` is signed in, from its status command: it succeeds only
/// when signed in, unless `logged_in` reads otherwise from what it printed,
/// and `account` picks the account from it.
async fn login(
    tool: &str,
    program: &Path,
    args: &[&str],
    logged_in: fn(&str) -> Option<bool>,
    account: fn(&str) -> Option<String>,
) -> Login {
    // With the GitHub token, so `gh auth status` sees the one Beep gave.
    let (signed_in, text) = ran(program, args, Scope::Agent(None))
        .await
        .unwrap_or_default();
    let signed_in = signed_in && logged_in(&text) != Some(false);
    Login {
        tool: tool.into(),
        signed_in,
        account: signed_in.then(|| account(&text)).flatten(),
        shared: false,
    }
}

/// A sign-in known only by whether it is there.
fn stored(tool: &str, signed_in: bool) -> Login {
    Login {
        tool: tool.into(),
        signed_in,
        account: None,
        shared: false,
    }
}

/// `login` signed in by the API key the user shared, when it is not signed in itself.
fn or_shared_key(mut login: Login) -> Login {
    if !login.signed_in && spawn_env::has_key_for(&login.tool) {
        login.signed_in = true;
        login.shared = true;
    }

    login
}

/// Whether `path` under `home` is a file with more than an empty JSON
/// object in it, by its size: what it holds is a secret.
async fn has_file(home: Option<&Path>, path: &str) -> bool {
    let Some(home) = home else {
        return false;
    };
    tokio::fs::metadata(home.join(path))
        .await
        .is_ok_and(|meta| meta.is_file() && meta.len() > 2)
}

/// `loggedIn` in `claude auth status`, which prints JSON; `None` for any
/// other output.
pub(crate) fn claude_logged_in(status: &str) -> Option<bool> {
    let status: serde_json::Value = serde_json::from_str(status).ok()?;
    status.get("loggedIn")?.as_bool()
}

/// Whether `grok models` found a sign-in or an API key.
pub(crate) fn grok_logged_in(models: &str) -> Option<bool> {
    Some(!models.contains("You are not authenticated"))
}

/// Whether `opencode auth list` counts a stored credential: it always
/// succeeds, and ends its credentials box with "<n> credentials", so no
/// count reads as signed out.
pub(crate) fn opencode_logged_in(list: &str) -> Option<bool> {
    let count = list.lines().find_map(|line| {
        let mut words = line.split_whitespace().rev();
        words.next()?.starts_with("credential").then_some(())?;
        let count: String = words.next()?.chars().filter(char::is_ascii_digit).collect();
        count.parse::<u32>().ok()
    });
    Some(count.is_some_and(|count| count > 0))
}

/// The email in `claude auth status`.
fn claude_account(status: &str) -> Option<String> {
    let status: serde_json::Value = serde_json::from_str(status).ok()?;
    Some(status.get("email")?.as_str()?.to_owned())
}

/// The account in `gh auth status`, such as "Logged in to github.com account octocat (keyring)".
fn gh_account(status: &str) -> Option<String> {
    let rest = status.split(" account ").nth(1)?;
    let account = rest.split_whitespace().next()?;
    Some(account.to_owned())
}

/// The OS release, such as "Ubuntu 24.04" or "macOS 26.3". Read once: an
/// upgrade restarts the machine.
pub async fn os_version() -> String {
    static READ: OnceCell<String> = OnceCell::const_new();
    let read = READ
        .get_or_try_init(|| async {
            let version = read_os_version().await;
            if version.is_empty() {
                Err(())
            } else {
                Ok(version)
            }
        })
        .await;
    read.cloned().unwrap_or_default()
}

async fn read_os_version() -> String {
    match env::consts::OS {
        "macos" => match output("sw_vers", &["-productVersion"])
            .await
            .as_deref()
            .and_then(first_line)
        {
            Some(version) => format!("macOS {version}"),
            None => "macOS".into(),
        },
        "windows" => "Windows".into(),
        _ => tokio::fs::read_to_string("/etc/os-release")
            .await
            .ok()
            .and_then(|text| pretty_name(&text))
            .unwrap_or_default(),
    }
}

fn pretty_name(os_release: &str) -> Option<String> {
    let line = os_release
        .lines()
        .find(|line| line.starts_with("PRETTY_NAME="))?;
    Some(line["PRETTY_NAME=".len()..].trim_matches('"').to_owned())
}

/// The machine's memory. Read once, as it cannot change while it runs.
pub(crate) async fn memory_mb() -> Option<u64> {
    static READ: OnceCell<u64> = OnceCell::const_new();
    READ.get_or_try_init(|| async { read_memory_mb().await.ok_or(()) })
        .await
        .ok()
        .copied()
}

/// Memory in use and the total, in MB, from the system's memory status.
#[cfg(windows)]
pub(crate) fn windows_memory_mb() -> anyhow::Result<(u64, u64)> {
    use anyhow::Context;
    use std::mem::size_of;
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: u32::try_from(size_of::<MEMORYSTATUSEX>())?,
        ..MEMORYSTATUSEX::default()
    };
    // SAFETY: `status` is the struct the call fills, with its length set
    // as the call requires.
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return Err(std::io::Error::last_os_error()).context("GlobalMemoryStatusEx");
    }

    let mb = 1024 * 1024;
    Ok((
        status.ullTotalPhys.saturating_sub(status.ullAvailPhys) / mb,
        status.ullTotalPhys / mb,
    ))
}

async fn read_memory_mb() -> Option<u64> {
    #[cfg(windows)]
    return windows_memory_mb().ok().map(|(_, total_mb)| total_mb);

    #[cfg(not(windows))]
    match env::consts::OS {
        "macos" => {
            let bytes: u64 = output("sysctl", &["-n", "hw.memsize"])
                .await?
                .trim()
                .parse()
                .ok()?;
            Some(bytes / (1024 * 1024))
        }
        _ => meminfo_mb(&tokio::fs::read_to_string("/proc/meminfo").await.ok()?)
            .map(|(total, _)| total),
    }
}

#[cfg_attr(windows, allow(dead_code))]
/// Total and used memory in MB from `/proc/meminfo`, which gives kB.
pub(crate) fn meminfo_mb(meminfo: &str) -> Option<(u64, Option<u64>)> {
    let field = |name: &str| -> Option<u64> {
        let line = meminfo.lines().find(|line| line.starts_with(name))?;
        line[name.len()..].split_whitespace().next()?.parse().ok()
    };
    let total_kb = field("MemTotal:")?;
    let used_mb = field("MemAvailable:").map(|avail_kb| total_kb.saturating_sub(avail_kb) / 1024);
    Some((total_kb / 1024, used_mb))
}

/// The Android emulator, on `PATH` or in an SDK.
pub(crate) fn emulator() -> Option<PathBuf> {
    sdk_tool("emulator", "emulator")
}

/// adb, on `PATH` or in an SDK.
pub(crate) fn adb() -> Option<PathBuf> {
    sdk_tool("platform-tools", "adb")
}

/// Android SDK tool `name`, on `PATH` or in folder `dir` of an SDK a service
/// may not have on it: the one `ANDROID_HOME` names, else where Android
/// Studio and Homebrew put it.
fn sdk_tool(dir: &str, name: &str) -> Option<PathBuf> {
    which::which(name).ok().or_else(|| {
        let named = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
            .iter()
            .filter_map(env::var_os)
            .map(PathBuf::from);
        let home = dirs::home_dir();
        let usual = [
            Some(PathBuf::from(
                "/opt/homebrew/share/android-commandlinetools",
            )),
            home.as_ref().map(|home| home.join("Library/Android/sdk")),
            home.as_ref().map(|home| home.join("Android/Sdk")),
            dirs::data_local_dir().map(|local| local.join("Android").join("Sdk")),
        ];
        named
            .chain(usual.into_iter().flatten())
            .map(|sdk| {
                sdk.join(dir)
                    .join(format!("{name}{}", env::consts::EXE_SUFFIX))
            })
            .find(|path| path.is_file())
    })
}

/// The AVDs the emulator can start, by name.
pub(crate) async fn avds() -> Vec<String> {
    let Some(emulator) = emulator() else {
        return Vec::new();
    };
    let Some(text) = output(emulator, &["-list-avds"]).await else {
        return Vec::new();
    };
    avd_names(&text)
}

/// The names `emulator -list-avds` prints, skipping its log lines.
fn avd_names(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.contains(' ') && !line.starts_with("INFO"))
        .map(str::to_owned)
        .collect()
}

/// omp's active agent folder (`~/.omp/agent` by default), respecting
/// `OMP_PROFILE` / `PI_PROFILE` (named profiles ignore `PI_CODING_AGENT_DIR`),
/// `PI_CONFIG_DIR`, and `PI_CODING_AGENT_DIR`.
pub(crate) fn omp_agent_dir_with(
    env: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    let profile = resolve_omp_profile(env);
    if profile.is_none()
        && let Some(dir) = env("PI_CODING_AGENT_DIR")
        && !dir.is_empty()
    {
        return Some(PathBuf::from(dir));
    }

    omp_default_agent_dir(env, home, profile.as_deref())
}

/// omp's active data folder (`agent.db` and `sessions/`): on Linux and macOS,
/// `$XDG_DATA_HOME/omp` (or `profiles/<profile>`) when migrated on disk and no
/// custom `PI_CODING_AGENT_DIR` is active, else `omp_agent_dir_with`.
pub(crate) fn omp_data_dir_with(
    env: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    let profile = resolve_omp_profile(env);
    let agent_dir = omp_agent_dir_with(env, home)?;
    if cfg!(any(target_os = "linux", target_os = "macos"))
        && omp_default_agent_dir(env, home, profile.as_deref()).as_deref()
            == Some(agent_dir.as_path())
        && let Some(xdg) = env("XDG_DATA_HOME")
        && !xdg.is_empty()
    {
        let root = PathBuf::from(xdg).join("omp");
        let candidate = match profile.as_deref() {
            Some(profile) => root.join("profiles").join(profile),
            None => root,
        };
        if candidate.exists() {
            return Some(candidate);
        }
    }

    Some(agent_dir)
}

fn omp_default_agent_dir(
    env: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    home: Option<&Path>,
    profile: Option<&str>,
) -> Option<PathBuf> {
    let root_name = env("PI_CONFIG_DIR")
        .and_then(|v| v.into_string().ok())
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| ".omp".to_owned());
    let base = home?.join(root_name);

    match profile {
        Some(profile) => Some(base.join("profiles").join(profile).join("agent")),
        None => Some(base.join("agent")),
    }
}

fn resolve_omp_profile(env: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Option<String> {
    let raw = match env("OMP_PROFILE") {
        Some(omp) => Some(omp),
        None => env("PI_PROFILE"),
    }?;
    let text = raw.into_string().ok()?;
    let name = text.trim();
    if name.is_empty() || name == "default" || !valid_omp_profile(name) {
        return None;
    }
    Some(name.to_owned())
}

fn valid_omp_profile(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let reserved = stem.eq_ignore_ascii_case("con")
        || stem.eq_ignore_ascii_case("prn")
        || stem.eq_ignore_ascii_case("aux")
        || stem.eq_ignore_ascii_case("nul")
        || (stem.len() == 4
            && (stem[..3].eq_ignore_ascii_case("com") || stem[..3].eq_ignore_ascii_case("lpt"))
            && stem.as_bytes()[3].is_ascii_digit());
    !reserved
        && name.len() <= 64
        && name != "."
        && name != ".."
        && !name.ends_with('.')
        && name
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && name.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

/// Whether omp's `agent.db` inside `agent_dir` holds at least one active
/// credential row, checked read-only without reading credential secrets.
pub(crate) fn omp_has_credentials(agent_dir: &Path) -> bool {
    use rusqlite::{Connection, OpenFlags};

    let db = agent_dir.join("agent.db");
    if !db.is_file() {
        return false;
    }
    let Ok(conn) = Connection::open_with_flags(
        &db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return false;
    };
    let _ = conn.busy_timeout(std::time::Duration::from_millis(200));
    conn.query_row(
        "SELECT 1 FROM auth_credentials WHERE disabled_cause IS NULL LIMIT 1",
        [],
        |_| Ok(()),
    )
    .is_ok()
}
