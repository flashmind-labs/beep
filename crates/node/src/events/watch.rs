//! Filesystem watcher wrapper.
//!
//! On Linux, `notify`'s `INotifyWatcher` hardcodes `IN_OPEN`, which fires on
//! every read or directory scan and overflows the kernel's inotify queue. This
//! module uses `rustix::fs::inotify` directly on Linux with write and
//! structural flags only, and delegates to `notify::RecommendedWatcher`
//! elsewhere.

use notify::{Event, RecursiveMode};
use std::path::Path;

#[cfg(target_os = "linux")]
mod platform {
    use notify::{
        Error, ErrorKind, Event, EventKind, RecursiveMode, Result,
        event::{
            AccessKind, AccessMode, CreateKind, DataChange, Flag, MetadataKind, ModifyKind,
            RemoveKind, RenameMode,
        },
    };
    use rustix::{
        event::{PollFd, PollFlags, poll},
        fd::{AsFd, OwnedFd},
        fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags},
        io::Errno,
        pipe::{PipeFlags, pipe_with},
    };
    use std::{
        collections::HashMap,
        ffi::OsStr,
        mem::MaybeUninit,
        os::unix::ffi::OsStrExt,
        path::{Path, PathBuf},
        sync::{Arc, Mutex},
        thread::JoinHandle,
    };

    const BUFFER_SIZE: usize = 64 * 1024;

    /// Write and structural events only: omits `OPEN`, `ACCESS`, and
    /// `CLOSE_NOWRITE` so reads and scans never flood the inotify queue.
    const CHANGE_FLAGS: WatchFlags = WatchFlags::ATTRIB
        .union(WatchFlags::CREATE)
        .union(WatchFlags::DELETE)
        .union(WatchFlags::CLOSE_WRITE)
        .union(WatchFlags::MODIFY)
        .union(WatchFlags::MOVED_FROM)
        .union(WatchFlags::MOVED_TO)
        .union(WatchFlags::DELETE_SELF)
        .union(WatchFlags::MOVE_SELF);

    #[derive(Default)]
    struct Watches {
        by_wd: HashMap<i32, PathBuf>,
        by_path: HashMap<PathBuf, i32>,
    }

    pub(super) struct FileWatcher {
        fd: Arc<OwnedFd>,
        watches: Arc<Mutex<Watches>>,
        flags: WatchFlags,
        stop_tx: Option<OwnedFd>,
        thread: Option<JoinHandle<()>>,
    }

    impl FileWatcher {
        pub(super) fn new<F>(follow_symlinks: bool, mut callback: F) -> Result<Self>
        where
            F: FnMut(Result<Event>) + Send + 'static,
        {
            let fd = Arc::new(
                inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).map_err(map_errno)?,
            );
            let (stop_rx, stop_tx) =
                pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK).map_err(map_errno)?;
            let watches = Arc::new(Mutex::new(Watches::default()));
            let flags = if follow_symlinks {
                CHANGE_FLAGS
            } else {
                CHANGE_FLAGS | WatchFlags::DONT_FOLLOW
            };

            let reader_fd = Arc::clone(&fd);
            let reader_watches = Arc::clone(&watches);
            let thread = std::thread::Builder::new()
                .name("beep-inotify".into())
                .spawn(move || run_loop(&reader_fd, &stop_rx, &reader_watches, &mut callback))
                .map_err(Error::io)?;

            Ok(Self {
                fd,
                watches,
                flags,
                stop_tx: Some(stop_tx),
                thread: Some(thread),
            })
        }

        pub(super) fn watch(&mut self, path: &Path, _mode: RecursiveMode) -> Result<()> {
            let wd = inotify::add_watch(&*self.fd, path, self.flags).map_err(map_errno)?;
            let mut watches = crate::lock(&self.watches);

            if let Some(old_path) = watches.by_wd.insert(wd, path.to_owned())
                && old_path != path
            {
                watches.by_path.remove(&old_path);
            }
            watches.by_path.insert(path.to_owned(), wd);
            Ok(())
        }

        pub(super) fn unwatch(&mut self, path: &Path) -> Result<()> {
            let wd = {
                let mut watches = crate::lock(&self.watches);
                let Some(wd) = watches.by_path.remove(path) else {
                    return Err(Error::watch_not_found());
                };
                if watches.by_wd.get(&wd).is_some_and(|held| held == path) {
                    watches.by_wd.remove(&wd);
                }
                wd
            };

            match inotify::remove_watch(&*self.fd, wd) {
                Ok(()) | Err(Errno::INVAL) => Ok(()),
                Err(err) => Err(map_errno(err)),
            }
        }
    }

    impl Drop for FileWatcher {
        fn drop(&mut self) {
            // Closing the pipe write end wakes `poll` so the reader thread exits.
            drop(self.stop_tx.take());
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn run_loop<F>(fd: &OwnedFd, stop_rx: &OwnedFd, watches: &Mutex<Watches>, callback: &mut F)
    where
        F: FnMut(Result<Event>),
    {
        let mut buf = vec![MaybeUninit::<u8>::uninit(); BUFFER_SIZE];
        let mut reader = inotify::Reader::new(fd.as_fd(), &mut buf);

        loop {
            let mut fds = [
                PollFd::new(fd, PollFlags::IN),
                PollFd::new(stop_rx, PollFlags::IN),
            ];
            match poll(&mut fds, None) {
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(err) => {
                    callback(Err(map_errno(err)));
                    return;
                }
            }

            if fds[1]
                .revents()
                .intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR)
            {
                return;
            }

            if !fds[0].revents().intersects(PollFlags::IN) {
                continue;
            }

            loop {
                let entry = match reader.next() {
                    Ok(entry) => entry,
                    Err(Errno::AGAIN) => break,
                    Err(Errno::INTR) => continue,
                    Err(err) => {
                        callback(Err(map_errno(err)));
                        break;
                    }
                };

                let flags = entry.events();
                if flags.contains(ReadFlags::QUEUE_OVERFLOW) {
                    callback(Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan)));
                    continue;
                }

                let wd = entry.wd();
                if flags.contains(ReadFlags::IGNORED) {
                    let mut guard = crate::lock(watches);
                    if let Some(path) = guard.by_wd.remove(&wd)
                        && guard.by_path.get(&path) == Some(&wd)
                    {
                        guard.by_path.remove(&path);
                    }
                    continue;
                }

                let base = {
                    let guard = crate::lock(watches);
                    guard.by_wd.get(&wd).cloned()
                };
                let Some(base) = base else {
                    continue;
                };

                let path = match entry.file_name() {
                    Some(name) => base.join(OsStr::from_bytes(name.to_bytes())),
                    None => base,
                };
                let is_dir = flags.contains(ReadFlags::ISDIR);

                for kind in event_kinds(flags, is_dir) {
                    callback(Ok(Event::new(kind).add_path(path.clone())));
                }
            }
        }
    }

    fn event_kinds(flags: ReadFlags, is_dir: bool) -> Vec<EventKind> {
        let mut kinds = Vec::with_capacity(2);

        if flags.contains(ReadFlags::CREATE) {
            kinds.push(EventKind::Create(if is_dir {
                CreateKind::Folder
            } else {
                CreateKind::File
            }));
        }
        if flags.intersects(ReadFlags::DELETE | ReadFlags::DELETE_SELF) {
            kinds.push(EventKind::Remove(if is_dir {
                RemoveKind::Folder
            } else {
                RemoveKind::File
            }));
        }
        if flags.contains(ReadFlags::MODIFY) {
            kinds.push(EventKind::Modify(ModifyKind::Data(DataChange::Any)));
        }
        if flags.contains(ReadFlags::ATTRIB) {
            kinds.push(EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any)));
        }
        if flags.contains(ReadFlags::CLOSE_WRITE) {
            kinds.push(EventKind::Access(AccessKind::Close(AccessMode::Write)));
        }
        if flags.contains(ReadFlags::MOVED_FROM) {
            kinds.push(EventKind::Modify(ModifyKind::Name(RenameMode::From)));
        }
        if flags.contains(ReadFlags::MOVED_TO) {
            kinds.push(EventKind::Modify(ModifyKind::Name(RenameMode::To)));
        }
        if flags.contains(ReadFlags::MOVE_SELF) {
            kinds.push(EventKind::Modify(ModifyKind::Name(RenameMode::Any)));
        }

        kinds
    }

    fn map_errno(err: Errno) -> Error {
        match err {
            Errno::NOSPC => Error::new(ErrorKind::MaxFilesWatch),
            Errno::NOENT => Error::path_not_found(),
            _ => Error::io(std::io::Error::from_raw_os_error(err.raw_os_error())),
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Result, Watcher};
    use std::path::Path;

    pub(super) struct FileWatcher(RecommendedWatcher);

    impl FileWatcher {
        pub(super) fn new<F>(follow_symlinks: bool, callback: F) -> Result<Self>
        where
            F: FnMut(Result<Event>) + Send + 'static,
        {
            let config = Config::default().with_follow_symlinks(follow_symlinks);
            RecommendedWatcher::new(callback, config).map(Self)
        }

        pub(super) fn watch(&mut self, path: &Path, mode: RecursiveMode) -> Result<()> {
            self.0.watch(path, mode)
        }

        pub(super) fn unwatch(&mut self, path: &Path) -> Result<()> {
            self.0.unwatch(path)
        }
    }
}

pub(crate) struct FileWatcher(platform::FileWatcher);

impl FileWatcher {
    pub(crate) fn new<F>(follow_symlinks: bool, callback: F) -> notify::Result<Self>
    where
        F: FnMut(notify::Result<Event>) + Send + 'static,
    {
        platform::FileWatcher::new(follow_symlinks, callback).map(Self)
    }

    pub(crate) fn watch(&mut self, path: &Path, mode: RecursiveMode) -> notify::Result<()> {
        self.0.watch(path, mode)
    }

    pub(crate) fn unwatch(&mut self, path: &Path) -> notify::Result<()> {
        self.0.unwatch(path)
    }
}

#[cfg(test)]
#[path = "../tests/events_watch.rs"]
mod tests;
