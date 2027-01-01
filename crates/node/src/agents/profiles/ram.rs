//! agy has one shared Keychain login. Give each additional login a private
//! RAM volume for the CLI's file mode. Only Beep's own Keychain item persists.
use crate::logs::found::agy;
use anyhow::{Context, Result, ensure};
use secrecy::{ExposeSecret, SecretSlice};
use security_framework::os::macos::keychain::{KeychainUserInteractionLock, SecKeychain};
use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

/// The Keychain service of this app's profiles.
static SERVICE: OnceLock<String> = OnceLock::new();

/// Takes this app's service and discards what a crash left behind.
pub(super) fn init(service: String) -> Result<()> {
    SERVICE
        .set(service)
        .map_err(|_| anyhow::anyhow!("Desktop profiles already configured"))?;
    // A leftover volume must not keep the app from starting.
    if let Err(e) = sweep() {
        log::warn!("Could not look for leftover account volumes: {e:#}");
    }
    Ok(())
}

fn service() -> Result<&'static str> {
    SERVICE
        .get()
        .map(String::as_str)
        .context("Local profiles require the Mac desktop app")
}

const FILES: [&str; 5] = [
    ".gemini/antigravity-cli/antigravity-oauth-token-unified",
    ".gemini/antigravity-cli/antigravity-oauth-token-unified-session",
    ".gemini/antigravity-unified-session",
    ".gemini/antigravity-cli/antigravity-oauth-token",
    ".gemini/antigravity-cli/antigravity-oauth-token-session",
];
type Snapshot = [Option<Vec<u8>>; FILES.len()];

struct Volume {
    device: String,
    mount: PathBuf,
    home: PathBuf,
}

fn run(command: &mut Command) -> Result<String> {
    let result = command.output()?;
    ensure!(
        result.status.success(),
        "Could not prepare the private Antigravity RAM volume ({:?})",
        command.get_program()
    );
    Ok(String::from_utf8(result.stdout)?)
}

impl Volume {
    fn new(profile: &Path) -> Result<Self> {
        let mount = tempfile::Builder::new().prefix(&prefix()?).tempdir()?;
        let device =
            run(Command::new("/usr/bin/hdiutil").args(["attach", "-nomount", "ram://131072"]))?;
        let device = device.trim();
        ensure!(
            device
                .strip_prefix("/dev/disk")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
            "Unexpected RAM device"
        );
        let volume = Self {
            device: device.to_owned(),
            home: mount.path().join("home"),
            mount: mount.keep(),
        };
        run(Command::new("/sbin/newfs_hfs").args(["-v", "BeepProfile", device]))?;
        run(Command::new("/sbin/mount_hfs")
            .args(["-o", "nobrowse,nodev,nosuid", device])
            .arg(&volume.mount))?;
        fs::set_permissions(&volume.mount, fs::Permissions::from_mode(0o700))?;
        let cli = volume.home.join(".gemini/antigravity-cli");
        fs::create_dir_all(&cli)?;
        // Session data outlives the CLI. Never link the credential directory.
        // Chats go where the node reads them, whichever account wrote them.
        for (folder, shared) in [
            ("conversations", agy::conversations_dir()),
            ("brain", agy::brain_dir()),
        ] {
            let path = shared.context("No home folder")?;
            fs::create_dir_all(&path)?;
            symlink(path, cli.join(folder))?;
        }
        for folder in ["knowledge", "media_cas", "bin", "builtin", "cache"] {
            let path = profile.join(folder);
            fs::create_dir_all(&path)?;
            ensure!(!path.is_symlink(), "Invalid profile directory");
            symlink(path, cli.join(folder))?;
        }
        Ok(volume)
    }

    fn snapshot(&self) -> Result<Vec<u8>> {
        let mut saved: Snapshot = Default::default();
        for (file, slot) in FILES.iter().zip(&mut saved) {
            let path = self.home.join(file);
            if !path.exists() {
                continue;
            }
            let mut bytes = Vec::new();
            let input = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path)?;
            ensure!(input.metadata()?.is_file(), "Invalid sign-in file");
            input.take(65537).read_to_end(&mut bytes)?;
            ensure!(bytes.len() <= 65536, "Invalid sign-in file");
            *slot = Some(bytes);
        }
        ensure!(
            [0, 3]
                .iter()
                .any(|&i| saved[i].as_ref().is_some_and(|v| !v.is_empty())),
            "Antigravity did not create a private sign-in. Please retry."
        );
        Ok(rmp_serde::to_vec(&saved)?)
    }

    fn restore(&self, saved: &[u8]) -> Result<()> {
        let snapshot: Snapshot = rmp_serde::from_slice(saved)?;
        for (file, data) in FILES.iter().zip(snapshot) {
            if let Some(data) = data {
                let path = self.home.join(file);
                fs::write(&path, data)?;
                fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
            }
        }
        Ok(())
    }
}

/// The name of this app's volume folders, so a dev app leaves the installed one's alone.
fn prefix() -> Result<String> {
    Ok(format!("beep-agy-{}-", service()?))
}

/// Removes the sign-in from the volume at `mount` and detaches `device`. The files go even
/// while a CLI still holds the volume.
fn discard(mount: &Path, device: Option<&str>) {
    for file in FILES {
        let _ = fs::remove_file(mount.join("home").join(file));
    }
    // macOS does not eject a volume mounted by hand until it is unmounted.
    if let Some(device) = device {
        let _ = Command::new("/sbin/umount").arg("-f").arg(mount).output();
        if run(Command::new("/usr/bin/hdiutil").args(["detach", "-force", device])).is_err() {
            log::warn!("Could not detach the Antigravity RAM volume");
        }
    }
    let _ = fs::remove_dir(mount);
}

impl Drop for Volume {
    fn drop(&mut self) {
        discard(&self.mount, Some(&self.device));
    }
}

/// Discards the volumes a crash left behind.
fn sweep() -> Result<()> {
    let prefix = prefix()?;
    let mounts = run(&mut Command::new("/sbin/mount"))?;
    for entry in fs::read_dir(std::env::temp_dir())?.flatten() {
        let name = entry.file_name();
        if !name.to_str().is_some_and(|name| name.starts_with(&prefix)) {
            continue;
        }
        // The mount table names the folder by its real path.
        let Ok(mount) = entry.path().canonicalize() else {
            continue;
        };
        let at = format!("{} (", mount.display());
        let device = mounts.lines().find_map(|line| {
            let (device, on) = line.split_once(" on ")?;
            on.starts_with(&at).then_some(device)
        });
        discard(&mount, device);
    }
    Ok(())
}

/// Saves and discards every open volume, for quitting: statics are never dropped.
pub fn release_all() {
    let mut active = crate::lock(&ACTIVE);
    QUITTING.store(true, Ordering::Relaxed);
    for (profile, mut entry) in active.drain() {
        entry.save(&profile);
    }
}

struct Active {
    volume: Volume,
    users: usize,
    previous: Option<Arc<SecretSlice<u8>>>,
    exclusive: bool,
}
static ACTIVE: LazyLock<Mutex<HashMap<PathBuf, Active>>> = LazyLock::new(Default::default);
/// Set under the `ACTIVE` lock when quitting.
static QUITTING: AtomicBool = AtomicBool::new(false);

impl Active {
    /// Keeps a sign-in the CLI renewed.
    fn save(&mut self, profile: &Path) {
        if !self.exclusive
            && let Ok(saved) = self.volume.snapshot().map(SecretSlice::from)
            && self.previous.as_ref().map(|p| p.expose_secret()) != Some(saved.expose_secret())
            && let Ok(account) = key(profile)
            && let Ok(service) = service()
        {
            match silent()
                .and_then(|_guard| set_generic_password(service, account, saved.expose_secret()))
            {
                Ok(()) => {
                    let data = Arc::new(saved);
                    crate::lock(&ACCESS).insert(profile.to_owned(), Access::Ready(data.clone()));
                    self.previous = Some(data);
                }
                Err(e) => {
                    if matches!(e.code(), -128 | -25293 | -25308) {
                        crate::lock(&ACCESS).insert(profile.to_owned(), Access::Denied);
                    }
                    log::warn!("Could not update Antigravity sign-in in Keychain");
                }
            }
        }
    }
}

// Keep the unlocked snapshot in Beep process memory, never on disk. The
// shared lock on ACTIVE serializes access, including login and logout.
// The CLI can read its temporary files only while its lease is alive.
enum Access {
    Ready(Arc<SecretSlice<u8>>),
    Denied,
}
static ACCESS: LazyLock<Mutex<HashMap<PathBuf, Access>>> = LazyLock::new(Default::default);

// ACTIVE serializes these short Security.framework calls. Never hold this
// process-wide guard over a CLI invocation, disk work or an await point.
fn silent() -> security_framework::base::Result<Option<KeychainUserInteractionLock>> {
    SecKeychain::user_interaction_allowed()?
        .then(SecKeychain::disable_user_interaction)
        .transpose()
}

fn unlock(profile: &Path, explicit: bool) -> Result<Arc<SecretSlice<u8>>> {
    let mut cache = crate::lock(&ACCESS);
    match cache.get(profile) {
        Some(Access::Ready(data)) => return Ok(data.clone()),
        Some(Access::Denied) if !explicit => {
            anyhow::bail!(
                "Keychain access was declined. Select this account when starting a session to unlock it."
            )
        }
        _ => {}
    }
    let account = key(profile)?;
    let data = {
        let _guard = if explicit { None } else { silent()? };
        get_generic_password(service()?, account)
    }
    .inspect_err(|e| {
        // Do not turn a cancelled dialog into another prompt on the next usage refresh.
        if matches!(e.code(), -128 | -25293 | -25308) {
            cache.insert(profile.to_owned(), Access::Denied);
        }
    })
    .context("Could not open the Antigravity profile in Keychain")?;
    let data = Arc::new(SecretSlice::from(data));
    cache.insert(profile.to_owned(), Access::Ready(data.clone()));
    Ok(data)
}

pub struct Lease {
    profile: PathBuf,
    pub home: PathBuf,
}

fn key(profile: &Path) -> Result<&str> {
    profile
        .file_name()
        .and_then(|n| n.to_str())
        .context("Invalid Antigravity profile")
}

impl Lease {
    pub fn open(profile: &Path, login: bool, exclusive: bool) -> Result<Self> {
        Self::acquire(profile, login, exclusive, exclusive)
    }

    pub(super) fn acquire(
        profile: &Path,
        login: bool,
        exclusive: bool,
        interactive: bool,
    ) -> Result<Self> {
        let mut active = crate::lock(&ACTIVE);
        ensure!(!QUITTING.load(Ordering::Relaxed), "Beep is quitting");
        if let Some(entry) = active.get_mut(profile) {
            ensure!(
                !exclusive && !entry.exclusive,
                "This account is in use. Close its sessions and try again."
            );
            entry.users += 1;
            return Ok(Self {
                profile: profile.to_owned(),
                home: entry.volume.home.clone(),
            });
        }
        let previous = (!login).then(|| unlock(profile, interactive)).transpose()?;
        let volume = Volume::new(profile)?;
        if let Some(bytes) = &previous {
            volume.restore(bytes.expose_secret())?;
        }
        let home = volume.home.clone();
        active.insert(
            profile.to_owned(),
            Active {
                volume,
                users: 1,
                previous,
                exclusive,
            },
        );
        Ok(Self {
            profile: profile.to_owned(),
            home,
        })
    }

    // The ACP handshake writes conversation files before any prompt. Keep the
    // probe on the same private RAM volume, separate from saved conversations.
    pub(super) fn probe_home(&self) -> Result<tempfile::TempDir> {
        let scratch = tempfile::tempdir_in(&self.home)?;
        fs::create_dir_all(scratch.path().join(".gemini/antigravity-cli"))?;
        for file in FILES {
            let source = self.home.join(file);
            if source.is_file() {
                symlink(source, scratch.path().join(file))?;
            }
        }
        Ok(scratch)
    }

    pub fn commit(&self, logout: bool) -> Result<()> {
        let active = crate::lock(&ACTIVE);
        let entry = active.get(&self.profile).context("Profile closed")?;
        ensure!(entry.exclusive, "This profile is in use");
        let account = key(&self.profile)?;
        if logout {
            delete_generic_password(service()?, account)?;
            crate::lock(&ACCESS).remove(&self.profile);
        } else {
            let bytes = Arc::new(SecretSlice::from(entry.volume.snapshot()?));
            set_generic_password(service()?, account, bytes.expose_secret())
                .context("Could not save this profile in Keychain")?;
            crate::lock(&ACCESS).insert(self.profile.clone(), Access::Ready(bytes));
        }
        Ok(())
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut active = crate::lock(&ACTIVE);
        let Some(entry) = active.get_mut(&self.profile) else {
            return;
        };
        entry.users -= 1;
        entry.save(&self.profile);
        if entry.users == 0 {
            drop(active.remove(&self.profile));
        }
    }
}
