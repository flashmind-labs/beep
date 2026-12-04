use super::process::Process;
use std::{
    collections::HashMap,
    io,
    mem::{MaybeUninit, size_of},
    ptr,
    sync::LazyLock,
    time::{Duration, Instant},
};
use tokio::{process::Command, time::timeout};

const ARGC_BYTES: usize = size_of::<libc::c_int>();
const INITIAL_ARGBUF: usize = 64 * 1024;
const DEFAULT_ARGMAX: usize = 262_144;
const MAX_ARGMAX: usize = 4 * 1024 * 1024;
const MIN_PIDS: usize = 256;
const MAX_PIDS: usize = 1_048_576;
const PATH_LEN: usize = libc::PROC_PIDPATHINFO_MAXSIZE as usize;

static ARGMAX: LazyLock<usize> = LazyLock::new(read_argmax);

pub(crate) async fn snapshot() -> anyhow::Result<HashMap<u32, Process>> {
    Ok(tokio::task::spawn_blocking(snapshot_blocking).await??)
}

pub(crate) fn alive(p: &Process) -> bool {
    info(p.pid).is_some_and(|info| birth(&info) == p.birth)
}

pub(crate) async fn ports(processes: &[Process]) -> HashMap<u32, Vec<u16>> {
    let mut result: HashMap<u32, Vec<u16>> = HashMap::new();

    if processes.is_empty() {
        return result;
    }

    let pids = processes
        .iter()
        .map(|p| p.pid.to_string())
        .collect::<Vec<_>>()
        .join(",");
    crate::process::counted("lsof".as_ref());
    let output = timeout(
        Duration::from_millis(750),
        Command::new("lsof")
            .args(["-nP", "-a", "-p", &pids, "-iTCP", "-sTCP:LISTEN", "-Fpn"])
            .kill_on_drop(true)
            .output(),
    )
    .await;
    let Ok(Ok(output)) = output else {
        return result;
    };
    let mut pid = None;

    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(p) = line.strip_prefix('p') {
            pid = p.parse::<u32>().ok();
        }

        if let Some((pid, port)) = pid.zip(
            line.strip_prefix('n')
                .and_then(|s| s.rsplit_once(':'))
                .and_then(|(_, s)| s.parse::<u16>().ok()),
        ) {
            result.entry(pid).or_default().push(port);
        }
    }

    for ports in result.values_mut() {
        ports.sort_unstable();
        ports.dedup();
    }

    result
}

fn snapshot_blocking() -> io::Result<HashMap<u32, Process>> {
    let deadline = Instant::now() + Duration::from_secs(2);
    let pids = list_pids()?;
    let mut arg_buf = vec![0u8; INITIAL_ARGBUF];
    let mut all = HashMap::with_capacity(pids.len());

    for pid in pids {
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "process listing timed out",
            ));
        }

        let Some(info) = info(pid) else {
            continue;
        };
        let Some(command) = command(pid, &info, &mut arg_buf) else {
            continue;
        };
        all.insert(
            pid,
            Process {
                pid,
                parent: info.pbi_ppid,
                group: info.pbi_pgid,
                birth: birth(&info),
                started_at: info.pbi_start_tvsec,
                command: command.into(),
            },
        );
    }

    Ok(all)
}

fn list_pids() -> io::Result<Vec<u32>> {
    // SAFETY: a null buffer with zero size asks XNU for the current pid count.
    let hint = unsafe { libc::proc_listallpids(ptr::null_mut(), 0) };

    if hint < 0 {
        return Err(io::Error::last_os_error());
    }

    let mut cap = usize::try_from(hint)
        .unwrap_or(0)
        .saturating_add(64)
        .clamp(MIN_PIDS, MAX_PIDS);

    loop {
        let mut pids = vec![0 as libc::c_int; cap];
        let bytes = i32::try_from(cap.saturating_mul(size_of::<libc::c_int>()))
            .map_err(io::Error::other)?;
        // SAFETY: pids is writable for cap * size_of::<c_int>() == bytes.
        let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };

        if count < 0 {
            return Err(io::Error::last_os_error());
        }

        let n = usize::try_from(count).unwrap_or(0).min(pids.len());

        if n < pids.len() || cap >= MAX_PIDS {
            return Ok(pids[..n]
                .iter()
                .copied()
                .filter_map(|pid| u32::try_from(pid).ok().filter(|p| *p > 0))
                .collect());
        }

        cap = cap.saturating_mul(2).min(MAX_PIDS);
    }
}

fn info(pid: u32) -> Option<libc::proc_bsdinfo> {
    let pid = libc::pid_t::try_from(pid).ok()?;
    let mut info = MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = i32::try_from(size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: info points to a writable buffer of the specified size. The
    // buffer is read only when the kernel reports it wrote the whole struct.
    let read = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };

    if read != size {
        return None;
    }

    // SAFETY: the kernel initialized the whole struct above.
    let info = unsafe { info.assume_init() };
    (info.pbi_status != 5).then_some(info)
}

fn birth(info: &libc::proc_bsdinfo) -> u64 {
    info.pbi_start_tvsec
        .saturating_mul(1_000_000)
        .saturating_add(info.pbi_start_tvusec)
}

fn command(pid: u32, info: &libc::proc_bsdinfo, arg_buf: &mut Vec<u8>) -> Option<String> {
    let pid = libc::pid_t::try_from(pid).ok()?;
    procargs(pid, arg_buf)
        .or_else(|| pidpath(pid))
        .or_else(|| c_chars(&info.pbi_name))
        .or_else(|| c_chars(&info.pbi_comm))
}

fn procargs(pid: libc::pid_t, buf: &mut Vec<u8>) -> Option<String> {
    loop {
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        let mut len = buf.len();
        // SAFETY: mib holds 3 ints, buf is writable for len bytes, and newp is null.
        let rc = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                3,
                buf.as_mut_ptr().cast(),
                &mut len,
                ptr::null_mut(),
                0,
            )
        };

        if rc == 0 {
            return (len <= buf.len()).then(|| parse_procargs(&buf[..len]))?;
        }

        let max = *ARGMAX;

        if buf.len() < max && io::Error::last_os_error().raw_os_error() == Some(libc::ENOMEM) {
            buf.resize(max, 0);
            continue;
        }

        return None;
    }
}

fn parse_procargs(raw: &[u8]) -> Option<String> {
    let (head, rest) = raw.split_first_chunk::<ARGC_BYTES>()?;
    let argc = usize::try_from(libc::c_int::from_ne_bytes(*head)).ok()?;

    if argc == 0 {
        return None;
    }

    let exec_end = rest.iter().position(|&b| b == 0)?;
    let exec_with_nul = exec_end.checked_add(1)?;
    let align = size_of::<usize>();
    let aligned = exec_with_nul.checked_add(align - 1)? & !(align - 1);
    let first_nonzero = rest
        .get(exec_with_nul..)?
        .iter()
        .position(|&b| b != 0)
        .and_then(|off| exec_with_nul.checked_add(off));
    let start = first_nonzero
        .filter(|&pos| pos < aligned)
        .unwrap_or(aligned);
    let mut args = rest.get(start..)?;
    let mut out = String::new();

    for _ in 0..argc {
        if args.is_empty() {
            break;
        }

        let (arg, tail) = match args.iter().position(|&b| b == 0) {
            Some(end) => (&args[..end], &args[end + 1..]),
            None => (args, &[][..]),
        };

        if !out.is_empty() {
            out.push(' ');
        }

        out.push_str(&String::from_utf8_lossy(arg));
        args = tail;
    }

    let trimmed = out.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn pidpath(pid: libc::pid_t) -> Option<String> {
    let mut buf = [0u8; PATH_LEN];
    let max = u32::try_from(buf.len()).ok()?;
    // SAFETY: buf is writable for max bytes.
    let len = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), max) };
    let len = usize::try_from(len)
        .ok()
        .filter(|n| *n > 0 && *n <= buf.len())?;
    let text = String::from_utf8_lossy(&buf[..len]);
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn c_chars(raw: &[libc::c_char]) -> Option<String> {
    let bytes: Vec<u8> = raw
        .iter()
        .map(|&c| c as u8)
        .take_while(|&b| b != 0)
        .collect();
    let text = String::from_utf8_lossy(&bytes);
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn read_argmax() -> usize {
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    let mut max: libc::c_int = 0;
    let mut size = size_of::<libc::c_int>();
    // SAFETY: mib holds 2 ints, max is writable for size bytes, and newp is null.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            ptr::from_mut(&mut max).cast(),
            &mut size,
            ptr::null_mut(),
            0,
        )
    };

    if rc == 0
        && size == size_of::<libc::c_int>()
        && let Ok(max) = usize::try_from(max)
    {
        return max.clamp(INITIAL_ARGBUF, MAX_ARGMAX);
    }

    DEFAULT_ARGMAX
}

#[cfg(test)]
#[path = "../../tests/logs_processes_macos.rs"]
mod tests;
