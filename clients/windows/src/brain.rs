//! The bundled brain (public #1213).
//!
//! The MSI puts the client in `bin\` (on PATH) and the brain's Python one
//! folder up, in `brain\python\`. A client started by hand connected to a
//! brain nobody had started and stopped at "connection refused". Now, when
//! nothing listens at `--brain` and the bundled brain is there, the client
//! starts it, waits until it listens, and stops it when the run ends, as the
//! Linux AppImage's AppRun does. If the brain exits first, or never listens,
//! the error carries the brain's own output.
//!
//! OS-neutral: the tests stand a shell script in for the brain's Python.

use std::io::{BufRead, BufReader, Read};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use heffy_client_core::owner::{self, Place};

/// How long a brain may take to listen. Its first start can be slow while
/// Windows scans the files; the Start menu entry waits as long.
pub const START_WAIT: Duration = Duration::from_secs(60);
/// The most brain output lines kept for an error (the last ones).
const KEEP_LINES: usize = 200;

/// The bundled brain's Python for the client at `exe`:
/// `<install>\bin\heffy-windows.exe` -> `<install>\brain\python\python.exe`.
/// None outside an install (a cargo build, a copied binary).
pub fn bundled_python(exe: &Path) -> Option<PathBuf> {
    let python = bundled_python_path(exe)?;
    python.is_file().then_some(python)
}

/// Where the installer puts the bundled brain's Python for the client at
/// `exe` (`<install>\bin\heffy.exe` -> `<install>\brain\python\python.exe`).
pub fn bundled_python_path(exe: &Path) -> Option<PathBuf> {
    Some(exe.parent()?.parent()?.join("brain").join("python").join("python.exe"))
}

/// A developer's run: a debug build with `HEFFY_DEV=1`. It keeps the
/// old behaviour (no layout or owner checks); a release build never is one
/// (S3, S4a).
pub fn dev_run() -> bool {
    cfg!(debug_assertions) && std::env::var_os("HEFFY_DEV").as_deref() == Some(std::ffi::OsStr::new("1"))
}

/// The bundled brain's Python for the client at `exe`, accepted only from an
/// install's layout that nobody else can change (S3): `exe` sits in a `bin`
/// folder, and `python.exe`, its folder and that folder's parent
/// (`<install>\brain`) pass `trusted` (owned by this user or the system,
/// writable by nobody else: [`crate::trust::only_trusted_can_write`]).
/// Otherwise another local user who made `C:\brain\python\python.exe`
/// would run as the victim with the victim's keys when a copy of the app
/// runs from `C:\Tools\`. The code files in the Python folder and its
/// `Lib`, `Lib\site-packages` and `DLLs` folders pass `trusted` too (N8). `Ok(None)`: there is no bundled brain. `Err`:
/// there is one, and it is not trusted. `dev`: [`dev_run`], no checks.
pub fn trusted_bundled_python(
    exe: &Path,
    dev: bool,
    trusted: &dyn Fn(&Path) -> bool,
) -> Result<Option<PathBuf>, String> {
    let Some(python) = bundled_python(exe) else {
        return Ok(None);
    };
    if dev {
        return Ok(Some(python));
    }
    let refuse = |why: &str| {
        Err(format!(
            "The brain at {} is not used: {why}. Reinstall Heffy (the installer puts it in Program Files).",
            python.display()
        ))
    };
    let in_bin = exe
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|n| n.eq_ignore_ascii_case("bin"));
    if !in_bin {
        return refuse("the program is not in an install's bin folder");
    }
    let folder = python.parent().unwrap_or(&python);
    let brain = folder.parent().unwrap_or(folder);
    for p in [python.as_path(), folder, brain] {
        if !trusted(p) {
            return refuse(&format!("other users can change {}", p.display()));
        }
    }
    // N8: what Python loads from its folder (its DLLs and extension modules,
    // the ._pth and zip that set its path) and the folders its code comes
    // from: an entry of their own could let others change them.
    let Ok(code) = python_code(folder) else {
        return refuse("the Python folder could not be checked");
    };
    for p in code {
        if !trusted(&p) {
            return refuse(&format!("other users can change {}", p.display()));
        }
    }
    Ok(Some(python))
}

/// The files in the bundled Python's folder that hold code or set where it
/// comes from, and its Lib, Lib\site-packages and DLLs folders (those that
/// exist).
pub(crate) fn python_code(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    const CODE: [&str; 5] = ["dll", "pyd", "exe", "_pth", "zip"];
    let mut out = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let p = entry?.path();
        if p.extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| CODE.iter().any(|c| x.eq_ignore_ascii_case(c)))
        {
            out.push(p);
        }
    }
    out.sort();
    for d in [
        folder.join("Lib"),
        folder.join("Lib").join("site-packages"),
        folder.join("DLLs"),
    ] {
        match std::fs::symlink_metadata(&d) {
            Ok(_) => out.push(d),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(out)
}

/// The brain command `heffy-brain.cmd` runs, on `addr`.
/// `token`: the owner token the brain proves to this client.
pub fn command(python: &Path, addr: SocketAddr, token: &str) -> Command {
    let mut cmd = Command::new(python);
    // -I: isolated, so user site-packages, PYTHONPATH and PYTHONUSERBASE
    // cannot load code into the brain (as heffy-brain.cmd).
    cmd.args(["-I", "-B", "-m", "heffy.cli", "serve", "--host"])
        .arg(addr.ip().to_string())
        .arg("--port")
        .arg(addr.port().to_string())
        // The brain keeps the shell's keys (the planner's key lives there),
        // but uses a hosted safety checker or speech-to-text only when the
        // user named one (config file, HEFFY_DECIDER / _STT): a key
        // in the environment alone never sends anything to its company.
        .arg("--only-named-hosted")
        // The brain exits when its stdin closes: when this client exits,
        // even if it crashes, so no brain outlives the run.
        .env("HEFFY_EXIT_WITH_APP", "1")
        // A brain given an owner token serves only the app holding it.
        // The brain reads it once and removes it from its environment.
        .env(owner::TOKEN_ENV, token)
        // The token is authentication only, not the desktop app's config
        // trust mode: the user's configured planner, decider and speech
        // service from their config file stay in force (HEFFY_APP_KEYS is
        // set by the desktop app alone).
        .env_remove("HEFFY_APP_KEYS");
    cmd
}

/// Whether something accepts connections at `addr`.
pub fn listening(addr: SocketAddr) -> bool {
    TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok()
}

/// The processes listening on TCP `addr` (its port on its address or on
/// the any-address), from the system's TCP table. Err when the table
/// cannot be read (and always off Windows).
pub fn listener_pids(addr: SocketAddr) -> std::io::Result<Vec<u32>> {
    let mut pids: Vec<u32> = listeners(addr)?.into_iter().map(|l| l.pid).collect();
    pids.dedup();
    Ok(pids)
}

/// One listening socket on the brain's port (S7e).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Listener {
    pub pid: u32,
    /// Bound to the any-address (`0.0.0.0`, `[::]`), not to `addr` itself.
    pub wildcard: bool,
}

/// Every socket listening on `addr`'s port at `addr` or at an any-address
/// (for an IPv4 address `[::]` counts too: a dual-stack socket takes IPv4
/// connections, and the table cannot tell which ones are), sorted. Err when
/// the table cannot be read (and always off Windows).
pub fn listeners(addr: SocketAddr) -> std::io::Result<Vec<Listener>> {
    #[cfg(windows)]
    {
        job_win::listeners(addr)
    }
    #[cfg(not(windows))]
    {
        let _ = addr;
        Err(std::io::Error::other("no TCP owner table on this platform"))
    }
}

/// Verify the server end of the app's loopback connection before sending
/// session.create. The listener alone cannot identify an accepted socket.
pub fn connection_is_ours(client: SocketAddr, server: SocketAddr, ours: &dyn Fn(u32) -> bool) -> bool {
    #[cfg(windows)]
    {
        client.ip().is_loopback() && server.ip().is_loopback() && job_win::verified(client, server, ours)
    }
    #[cfg(not(windows))]
    {
        let _ = (client, server, ours);
        false
    }
}

/// A process's program file name ("python.exe"), for messages.
pub fn process_name(pid: u32) -> Option<String> {
    #[cfg(windows)]
    {
        let path = crate::win::probe::image_path(pid)?;
        Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned())
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        None
    }
}

/// A brain this client started. Dropping it stops the brain.
pub struct StartedBrain {
    child: Child,
    output: Arc<Mutex<Vec<String>>>,
    readers: Vec<JoinHandle<()>>,
    /// Windows: kills the brain (and anything it started) if this client
    /// dies without closing the brain's stdin.
    _job: Option<Job>,
}

impl StartedBrain {
    /// Start `cmd` and wait up to `wait` for it to listen at `addr`. The
    /// error says why it did not, with what the brain printed.
    pub fn start(mut cmd: Command, addr: SocketAddr, wait: Duration) -> Result<Self, String> {
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let (mut child, job) = spawn_contained(&mut cmd, 0).map_err(|e| {
            format!(
                "cannot start the bundled brain ({}): {e}",
                cmd.get_program().to_string_lossy()
            )
        })?;
        let output = Arc::new(Mutex::new(Vec::new()));
        let mut readers = Vec::new();
        if let Some(out) = child.stdout.take() {
            readers.push(read_lines(out, output.clone()));
        }
        if let Some(err) = child.stderr.take() {
            readers.push(read_lines(err, output.clone()));
        }
        let mut brain = StartedBrain {
            child,
            output,
            readers,
            _job: job,
        };
        let start = Instant::now();
        loop {
            if let Ok(Some(status)) = brain.child.try_wait() {
                brain.stop();
                return Err(format!(
                    "the brain exited ({}) before it listened on {addr}.{}",
                    describe(status),
                    brain.printed()
                ));
            }
            if listening(addr) {
                return Ok(brain);
            }
            if start.elapsed() >= wait {
                brain.stop();
                return Err(format!(
                    "the brain did not listen on {addr} within {} s, so it was stopped.{}",
                    wait.as_secs(),
                    brain.printed()
                ));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// The brain's notes so far (missing keys, the checker it fell back to).
    pub fn notes(&self) -> Vec<String> {
        let lines = self.output.lock().unwrap_or_else(|e| e.into_inner());
        lines.iter().filter(|l| l.starts_with("note:")).cloned().collect()
    }

    /// When the brain has exited during the run: why, with its output.
    pub fn exited(&mut self) -> Option<String> {
        let status = self.child.try_wait().ok().flatten()?;
        self.stop();
        Some(format!(
            "the brain exited ({}) during the run.{}",
            describe(status),
            self.printed()
        ))
    }

    /// Stop the brain and collect the rest of its output. Safe to repeat.
    fn stop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
        for reader in self.readers.drain(..) {
            let _ = reader.join();
        }
    }

    /// What the brain printed, one `brain:` line each, for an error.
    fn printed(&self) -> String {
        let lines = self.output.lock().unwrap_or_else(|e| e.into_inner());
        if lines.is_empty() {
            return " It printed nothing.".into();
        }
        let mut text = String::from(" Its output:");
        for line in lines.iter() {
            text.push_str("\nbrain: ");
            text.push_str(line);
        }
        text
    }
}

impl Drop for StartedBrain {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Keeps a started brain from outliving whoever started it. On Windows a job
/// object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`: when the last handle
/// closes (dropped, or the process holding it crashed or was killed), Windows
/// ends every process in the job, the brain and anything it started (a
/// console-script launcher's Python, a local speech server). Elsewhere a
/// placeholder: the brain's stdin watch does the job.
pub struct Job {
    #[cfg(windows)]
    handle: usize,
}

#[cfg(not(windows))]
impl Job {
    pub fn contains(&self, _pid: u32) -> bool {
        false
    }
}

#[cfg(not(windows))]
impl Drop for Job {
    fn drop(&mut self) {}
}

/// Spawn `cmd` inside a new kill-on-close [`Job`]. `creation_flags` are the
/// Windows process creation flags (`CREATE_NO_WINDOW`, ...); ignored
/// elsewhere. The process starts suspended and runs only once it is in the
/// job, so nothing it starts can escape. When Windows refuses the job, the
/// process still runs, without one (`None`).
pub fn spawn_contained(cmd: &mut Command, creation_flags: u32) -> std::io::Result<(Child, Option<Job>)> {
    #[cfg(windows)]
    {
        job_win::spawn(cmd, creation_flags)
    }
    #[cfg(not(windows))]
    {
        let _ = creation_flags;
        Ok((cmd.spawn()?, None))
    }
}

#[cfg(windows)]
mod job_win {
    use super::Job;
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command};

    const CREATE_SUSPENDED: u32 = 0x0000_0004;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: i32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;

    #[repr(C)]
    #[derive(Default)]
    pub(super) struct BasicLimit {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    pub(super) struct ExtendedLimit {
        basic: BasicLimit,
        io_counters: [u64; 6],
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    // Declared here rather than through the `windows` crate: its
    // Win32_System_JobObjects feature is not enabled in this workspace.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(job: *mut c_void, class: i32, info: *const c_void, len: u32) -> i32;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtResumeProcess(process: *mut c_void) -> i32;
    }

    impl Job {
        fn new() -> std::io::Result<Job> {
            let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if handle.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let job = Job {
                handle: handle as usize,
            };
            let mut info = ExtendedLimit::default();
            info.basic.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = unsafe {
                SetInformationJobObject(
                    handle,
                    JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                    (&raw const info).cast(),
                    size_of::<ExtendedLimit>() as u32,
                )
            };
            if ok == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(job)
        }

        fn assign(&self, child: &Child) -> bool {
            unsafe { AssignProcessToJobObject(self.handle as *mut c_void, child.as_raw_handle()) != 0 }
        }

        /// Whether process `pid` runs in this job (the brain, or what it
        /// started: a console-script launcher's Python).
        pub fn contains(&self, pid: u32) -> bool {
            unsafe {
                let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if p.is_null() {
                    return false;
                }
                let mut inside = 0i32;
                let ok = IsProcessInJob(p, self.handle as *mut c_void, &mut inside) != 0;
                CloseHandle(p);
                ok && inside != 0
            }
        }
    }

    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const AF_INET: u32 = 2;
    const AF_INET6: u32 = 23;
    const TCP_TABLE_OWNER_PID_LISTENER: i32 = 3;
    const TCP_TABLE_OWNER_PID_CONNECTIONS: i32 = 4;
    const MIB_TCP_STATE_ESTAB: u32 = 5;
    const NO_ERROR: u32 = 0;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn IsProcessInJob(process: *mut c_void, job: *mut c_void, result: *mut i32) -> i32;
    }
    #[link(name = "iphlpapi")]
    unsafe extern "system" {
        fn GetExtendedTcpTable(
            table: *mut c_void,
            size: *mut u32,
            order: i32,
            af: u32,
            class: i32,
            reserved: u32,
        ) -> u32;
    }

    fn complete_table(words: &[u32], af: u32) -> std::io::Result<()> {
        let width = if af == AF_INET { 6 } else { 14 };
        if let Some((&count, rows)) = words.split_first()
            && count as usize <= rows.len() / width
        {
            return Ok(());
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "incomplete TCP table",
        ))
    }

    // ERROR_NOT_SUPPORTED is the only case in which we can omit IPv6.
    fn dual_stack(result: std::io::Result<Vec<u32>>) -> std::io::Result<Vec<u32>> {
        match result {
            Err(e) if e.raw_os_error() == Some(50) => Ok(Vec::new()),
            other => other,
        }
    }

    fn table(af: u32) -> std::io::Result<Vec<u32>> {
        tcp_table(af, TCP_TABLE_OWNER_PID_LISTENER)
    }

    fn tcp_table(af: u32, class: i32) -> std::io::Result<Vec<u32>> {
        let mut size = 0u32;
        let mut buf: Vec<u32> = Vec::new();
        for _ in 0..4 {
            let r = unsafe { GetExtendedTcpTable(buf.as_mut_ptr().cast(), &mut size, 0, af, class, 0) };
            match r {
                NO_ERROR => {
                    buf.truncate(size as usize / 4);
                    complete_table(&buf, af)?;
                    return Ok(buf);
                }
                ERROR_INSUFFICIENT_BUFFER => {
                    buf = vec![0u32; (size as usize).div_ceil(4) + 64];
                    size = (buf.len() * 4) as u32;
                }
                e => return Err(std::io::Error::from_raw_os_error(e as i32)),
            }
        }
        Err(std::io::Error::other("the TCP table kept growing"))
    }

    /// Only a unique established row with the server as the local endpoint
    /// and our client as the remote endpoint can authenticate this socket.
    pub(super) fn verified(
        client: std::net::SocketAddr,
        server: std::net::SocketAddr,
        ours: &dyn Fn(u32) -> bool,
    ) -> bool {
        use std::net::SocketAddr;
        let (af, width) = if server.is_ipv4() { (AF_INET, 6) } else { (AF_INET6, 14) };
        let Ok(t) = tcp_table(af, TCP_TABLE_OWNER_PID_CONNECTIONS) else {
            return false;
        };
        let port = |word: u32| u16::from_be(word as u16);
        let mut matches = t[1..]
            .chunks_exact(width)
            .take(t[0] as usize)
            .filter(|r| match (server, client) {
                (SocketAddr::V4(s), SocketAddr::V4(c)) => {
                    r[0] == MIB_TCP_STATE_ESTAB
                        && port(r[2]) == s.port()
                        && port(r[4]) == c.port()
                        && r[1].to_ne_bytes() == s.ip().octets()
                        && r[3].to_ne_bytes() == c.ip().octets()
                }
                (SocketAddr::V6(s), SocketAddr::V6(c)) => {
                    r[12] == MIB_TCP_STATE_ESTAB
                        && port(r[5]) == s.port()
                        && port(r[11]) == c.port()
                        && r[4] == s.scope_id()
                        && r[10] == c.scope_id()
                        && ipv6(&r[..4]) == *s.ip()
                        && ipv6(&r[6..10]) == *c.ip()
                }
                _ => false,
            });
        matches.next().is_some_and(|r| ours(r[width - 1])) && matches.next().is_none()
    }

    fn ipv6(words: &[u32]) -> std::net::Ipv6Addr {
        let mut b = [0u8; 16];
        for (dst, w) in b.chunks_exact_mut(4).zip(words) {
            dst.copy_from_slice(&w.to_ne_bytes());
        }
        std::net::Ipv6Addr::from(b)
    }

    /// MIB_TCP6TABLE_OWNER_PID rows: local address (16 bytes), scope,
    /// port, remote address (16), scope, port, state, pid.
    fn v6_rows(t: &[u32]) -> impl Iterator<Item = (std::net::Ipv6Addr, u16, u32)> + '_ {
        let n = t.first().copied().unwrap_or(0) as usize;
        t.get(1..)
            .unwrap_or(&[])
            .chunks_exact(14)
            .take(n)
            .map(|row| (ipv6(&row[..4]), u16::from_be(row[5] as u16), row[13]))
    }

    pub(super) fn listeners(addr: std::net::SocketAddr) -> std::io::Result<Vec<super::Listener>> {
        use super::Listener;
        let port = addr.port();
        let mut found = Vec::new();
        match addr {
            std::net::SocketAddr::V4(a) => {
                // MIB_TCPTABLE_OWNER_PID: count, then rows of state, local
                // address, local port, remote address, remote port, pid.
                let t = table(AF_INET)?;
                let n = t.first().copied().unwrap_or(0) as usize;
                for row in t.get(1..).unwrap_or(&[]).chunks_exact(6).take(n) {
                    let local = std::net::Ipv4Addr::from(u32::from_be(row[1]));
                    let lport = u16::from_be(row[2] as u16);
                    if lport == port && (local == *a.ip() || local.is_unspecified()) {
                        found.push(Listener {
                            pid: row[5],
                            wildcard: local.is_unspecified(),
                        });
                    }
                }
                // A dual-stack [::] socket answers IPv4 too. Without an IPv6
                // stack there is no such socket either.
                let t = dual_stack(table(AF_INET6))?;
                for (local, lport, pid) in v6_rows(&t) {
                    if lport == port && local.is_unspecified() {
                        found.push(Listener { pid, wildcard: true });
                    }
                }
            }
            std::net::SocketAddr::V6(a) => {
                let t = table(AF_INET6)?;
                for (local, lport, pid) in v6_rows(&t) {
                    if lport == port && (local == *a.ip() || local.is_unspecified()) {
                        found.push(Listener {
                            pid,
                            wildcard: local.is_unspecified(),
                        });
                    }
                }
            }
        }
        found.sort_unstable();
        found.dedup();
        Ok(found)
    }

    #[cfg(test)]
    #[test]
    fn a_local_connection_has_the_expected_server_process() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let server = listener.local_addr().unwrap();
        let stream = std::net::TcpStream::connect(server).unwrap();
        let (_accepted, client) = listener.accept().unwrap();
        assert_eq!(client, stream.local_addr().unwrap());
        assert!(super::connection_is_ours(client, server, &|pid| pid == std::process::id()));
        assert!(!super::connection_is_ours(client, server, &|_| false));
    }

    #[cfg(test)]
    #[test]
    fn incomplete_listener_tables_are_errors() {
        assert!(complete_table(&[], AF_INET).is_err());
        assert!(complete_table(&[1, 0, 0, 0, 0, 0], AF_INET).is_err());
        assert!(complete_table(&[1, 0, 0, 0, 0, 0, 0], AF_INET).is_ok());
        assert!(complete_table(&[1, 0, 0, 0, 0, 0, 0], AF_INET6).is_err());
        assert!(complete_table(&[0], AF_INET6).is_ok());
        assert!(dual_stack(Err(std::io::Error::from_raw_os_error(5))).is_err());
        assert!(
            dual_stack(Err(std::io::Error::from_raw_os_error(50)))
                .unwrap()
                .is_empty()
        );
    }

    /// S7e: a listener on the any-address is told apart from one on the
    /// brain's own address.
    #[cfg(test)]
    #[test]
    fn the_tcp_table_tells_the_any_address_apart() {
        let l = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let me = std::process::id();
        let at = |ip: &str| super::listeners(format!("{ip}:{port}").parse().unwrap()).unwrap();
        assert_eq!(
            at("127.0.0.1"),
            vec![super::Listener {
                pid: me,
                wildcard: true
            }]
        );
        if let Ok(exact) = std::net::TcpListener::bind(("127.0.0.1", port)) {
            assert_eq!(
                at("127.0.0.1"),
                vec![
                    super::Listener {
                        pid: me,
                        wildcard: false
                    },
                    super::Listener {
                        pid: me,
                        wildcard: true
                    }
                ]
            );
            drop(exact);
        }
        // A dual-stack socket on [::] takes IPv4 connections too.
        drop(l);
        if let Ok(l6) = std::net::TcpListener::bind("[::]:0") {
            let port = l6.local_addr().unwrap().port();
            let v4 = super::listeners(format!("127.0.0.1:{port}").parse().unwrap()).unwrap();
            assert_eq!(
                v4,
                vec![super::Listener {
                    pid: me,
                    wildcard: true
                }]
            );
        }
    }

    #[cfg(test)]
    #[test]
    fn the_tcp_table_names_the_listener() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        assert_eq!(super::listener_pids(addr).unwrap(), vec![std::process::id()]);
        drop(l);
        assert!(super::listener_pids(addr).unwrap().is_empty());
        let l6 = std::net::TcpListener::bind("[::1]:0");
        if let Ok(l6) = l6 {
            assert_eq!(
                super::listener_pids(l6.local_addr().unwrap()).unwrap(),
                vec![std::process::id()]
            );
        }
        // A job holds its process and nothing else.
        let job = super::Job::new().unwrap();
        assert!(!job.contains(std::process::id()));
        let mut child = std::process::Command::new("cmd.exe")
            .args(["/c", "ping -n 3 127.0.0.1 >NUL"])
            .spawn()
            .unwrap();
        assert!(job.assign(&child));
        assert!(job.contains(child.id()));
        let _ = child.kill();
        let _ = child.wait();
    }

    impl Drop for Job {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.handle as *mut c_void) };
        }
    }

    pub(super) fn spawn(cmd: &mut Command, creation_flags: u32) -> std::io::Result<(Child, Option<Job>)> {
        let job = Job::new().ok();
        if job.is_none() {
            return Ok((cmd.creation_flags(creation_flags).spawn()?, None));
        }
        let mut child = cmd.creation_flags(creation_flags | CREATE_SUSPENDED).spawn()?;
        let job = job.filter(|j| j.assign(&child));
        if unsafe { NtResumeProcess(child.as_raw_handle()) } < 0 {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::other("could not resume the brain process"));
        }
        Ok((child, job))
    }

    #[cfg(test)]
    #[test]
    fn dropping_the_job_ends_the_process_and_what_it_started() {
        // cmd.exe starts ping.exe; closing the job ends both.
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/d", "/c", "ping -n 60 127.0.0.1 >nul"]);
        let (mut child, job) = spawn(&mut cmd, 0x0800_0000 /* CREATE_NO_WINDOW */).unwrap();
        let job = job.expect("a job object on Windows");
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(child.try_wait().unwrap().is_none(), "running and resumed");
        let start = std::time::Instant::now();
        drop(job);
        // A job closed with KILL_ON_JOB_CLOSE ends its processes with exit
        // code 0, so the proof is the time: ping alone would run ~59 s.
        child.wait().unwrap();
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }

    #[cfg(test)]
    #[test]
    fn the_limit_struct_has_the_windows_size() {
        // JOBOBJECT_EXTENDED_LIMIT_INFORMATION is 144 bytes on x64.
        #[cfg(target_pointer_width = "64")]
        assert_eq!(size_of::<ExtendedLimit>(), 144);
    }
}

fn read_lines(stream: impl Read + Send + 'static, output: Arc<Mutex<Vec<String>>>) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut buf = Vec::new();
        while matches!(reader.read_until(b'\n', &mut buf), Ok(n) if n > 0) {
            let line = String::from_utf8_lossy(&buf).trim_end().to_string();
            buf.clear();
            let mut lines = output.lock().unwrap_or_else(|e| e.into_inner());
            lines.push(line);
            if lines.len() > KEEP_LINES {
                lines.remove(0);
            }
        }
    })
}

fn describe(status: ExitStatus) -> String {
    match status.code() {
        Some(code) => format!("exit code {code}"),
        None => "stopped by a signal".into(),
    }
}

/// The brain a real run talks to.
pub struct Ensured {
    /// The brain this run started; dropping it stops the brain.
    pub started: Option<StartedBrain>,
    /// Where to connect: the asked URL, or the next free port when another
    /// program holds the asked one.
    pub url: String,
    /// The token the brain must prove (None: a brain this run did not start).
    pub owner_token: Option<String>,
}

/// How long one probe of the brain port may take.
const PROBE_WAIT: Duration = Duration::from_secs(1);

/// Before a run. A launcher (the Start menu entry) that started a brain for
/// `url` gave its token in the environment: while something listens there,
/// that brain must prove it. Otherwise,
/// in an install, start the bundled brain with a fresh owner token when
/// nothing listens at `url`, or on the next free port when another program
/// (not a heffy brain) holds it. A heffy brain someone else runs is
/// used as it is, unverified. Outside an install nothing is started.
pub fn ensure(url: &str, exe: &Path, wait: Duration) -> Result<Ensured, String> {
    ensure_with(url, exe, wait, owner::from_env(url))
}

/// [`ensure`] with the launcher's token for `url` (None: no launcher).
pub fn ensure_with(url: &str, exe: &Path, wait: Duration, launcher: Option<String>) -> Result<Ensured, String> {
    let unverified = || Ensured {
        started: None,
        url: url.to_string(),
        owner_token: None,
    };
    let addr = heffy_client_core::transport::loopback_addr(url)?;
    // The launcher's brain, while it still listens. If it has gone (its
    // window was closed), start our own below with a fresh token, as when no
    // launcher was involved.
    if let Some(token) = launcher
        && listening(addr)
    {
        return Ok(Ensured {
            owner_token: Some(token),
            ..unverified()
        });
    }
    let Some(python) = trusted_bundled_python(exe, dev_run(), &crate::trust::only_trusted_can_write)? else {
        return Ok(unverified());
    };
    #[cfg(windows)]
    let _held = (!dev_run())
        .then(|| crate::trust::pin_program(&python, true))
        .transpose()?;
    match owner::place(addr, &|a| owner::listener(a, PROBE_WAIT))? {
        Place::Use(_) => Ok(unverified()),
        Place::Start { addr, moved } => {
            if let Some(note) = moved {
                eprintln!("{note}");
            }
            eprintln!("Starting the bundled brain on {addr}. It stops when this run ends.");
            let token = owner::random_hex()?;
            let started = StartedBrain::start(command(&python, addr, &token), addr, wait)?;
            Ok(Ensured {
                started: Some(started),
                url: owner::url(addr),
                owner_token: Some(token),
            })
        }
    }
}

/// The hint added to "cannot reach the brain" when this client did not
/// start one (no bundled brain next to it, or a brain that stopped).
pub const START_HINT: &str = "Start the brain first: run heffy-brain.cmd in another terminal and leave it open, \
     or start Heffy from the Start menu. If you pass --brain with another port, give the brain the same port \
     (heffy-brain.cmd --port N).";

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn free_addr() -> SocketAddr {
        TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap()
    }

    #[test]
    fn the_bundled_python_is_one_folder_above_bin() {
        let root = std::env::temp_dir().join(format!("heffy-brain-layout-{}", std::process::id()));
        let python = root.join("brain").join("python");
        std::fs::create_dir_all(&python).unwrap();
        std::fs::create_dir_all(root.join("bin")).unwrap();
        let exe = root.join("bin").join("heffy-windows.exe");
        assert_eq!(bundled_python(&exe), None, "no python.exe yet");
        std::fs::write(python.join("python.exe"), b"").unwrap();
        assert_eq!(bundled_python(&exe), Some(python.join("python.exe")));
        assert_eq!(bundled_python(Path::new("heffy-windows.exe")), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// S11f: the paths the checks use are the ones the Heffy installer lays
    /// out: `<install>\bin\heffy.exe` and `<install>\brain\python\python.exe`,
    /// and that brain is one of the app's own images.
    #[cfg(windows)]
    #[test]
    fn the_checks_use_the_layout_the_installer_makes() {
        let pkg = Path::new(env!("CARGO_MANIFEST_DIR")).join("packaging");
        let wxs = std::fs::read_to_string(pkg.join("Heffy.wxs")).unwrap();
        let msi = std::fs::read_to_string(pkg.join("build-msi.ps1")).unwrap();
        assert!(
            wxs.contains(r#"<Directory Id="InstallDir" Name="Heffy">"#),
            "install folder"
        );
        assert!(wxs.contains(r#"<Directory Id="BinDir" Name="bin" />"#), "bin folder");
        assert!(wxs.contains("[BinDir]heffy.exe"), "the app in bin");
        assert!(msi.contains(r#"Join-Path $Stage "brain\python""#), "the brain's Python");
        let exe = Path::new(r"C:\Program Files\Heffy\bin\heffy.exe");
        let python = bundled_python_path(exe).unwrap();
        assert_eq!(python, Path::new(r"C:\Program Files\Heffy\brain\python\python.exe"));
        assert!(crate::winlist::is_own_image(
            &python.to_string_lossy(),
            &exe.to_string_lossy()
        ));
    }

    /// S3: another user's `C:\brain\python\python.exe` two folders above a
    /// copied exe is never run; an install's layout is, when nobody else can
    /// change it.
    #[test]
    fn the_bundled_brain_comes_only_from_a_trusted_bin_layout() {
        let root = std::env::temp_dir().join(format!("heffy-brain-trust-{}", std::process::id()));
        let python = root.join("brain").join("python").join("python.exe");
        std::fs::create_dir_all(python.parent().unwrap()).unwrap();
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::create_dir_all(root.join("Tools")).unwrap();
        std::fs::write(&python, b"").unwrap();
        let all = |_: &Path| true;
        let in_bin = root.join("bin").join("heffy.exe");
        assert_eq!(trusted_bundled_python(&in_bin, false, &all), Ok(Some(python.clone())));
        // A copy in C:\Tools\ (any folder but bin): refused, with the reason.
        let tools = root.join("Tools").join("heffy.exe");
        let err = trusted_bundled_python(&tools, false, &all).unwrap_err();
        assert!(err.contains("bin folder") && err.contains("Reinstall Heffy"), "{err}");
        // Each of python.exe, brain\python and brain must be trusted.
        for bad in [
            python.clone(),
            python.parent().unwrap().to_path_buf(),
            root.join("brain"),
        ] {
            let check = |p: &Path| p != bad;
            let err = trusted_bundled_python(&in_bin, false, &check).unwrap_err();
            assert!(
                err.contains(&format!("other users can change {}", bad.display())),
                "{err}"
            );
        }
        // N8: the code Python loads from its folder is checked too: its DLLs
        // and extension modules, the ._pth and the zip that set its path,
        // and the Lib, Lib\site-packages and DLLs folders.
        let folder = python.parent().unwrap().to_path_buf();
        for d in ["Lib", "DLLs"] {
            std::fs::create_dir_all(folder.join(d)).unwrap();
        }
        std::fs::create_dir_all(folder.join("Lib").join("site-packages")).unwrap();
        for f in [
            "python313.dll",
            "python3.dll",
            "python313._pth",
            "python313.zip",
            "_socket.pyd",
            "VCRUNTIME140.dll",
        ] {
            std::fs::write(folder.join(f), b"").unwrap();
        }
        std::fs::write(folder.join("LICENSE.txt"), b"").unwrap();
        for bad in [
            folder.join("python313.dll"),
            folder.join("python3.dll"),
            folder.join("python313._pth"),
            folder.join("python313.zip"),
            folder.join("_socket.pyd"),
            folder.join("VCRUNTIME140.dll"),
            folder.join("Lib"),
            folder.join("Lib").join("site-packages"),
            folder.join("DLLs"),
        ] {
            let check = |p: &Path| p != bad;
            let err = trusted_bundled_python(&in_bin, false, &check).unwrap_err();
            assert!(
                err.contains(&format!("other users can change {}", bad.display())),
                "{err}"
            );
        }
        let not_text = |p: &Path| p != folder.join("LICENSE.txt");
        assert!(
            trusted_bundled_python(&in_bin, false, &not_text).is_ok(),
            "a text file runs nothing"
        );
        // The install root itself is not asked (C:\ lets users make folders).
        let only_three = |p: &Path| p.starts_with(root.join("brain"));
        assert!(trusted_bundled_python(&in_bin, false, &only_three).is_ok());
        // A developer's debug run keeps the old behaviour.
        assert_eq!(
            trusted_bundled_python(&tools, true, &|_| false),
            Ok(Some(python.clone()))
        );
        // No bundled brain at all: nothing to refuse.
        assert_eq!(trusted_bundled_python(Path::new("heffy.exe"), false, &all), Ok(None));
        #[cfg(not(debug_assertions))]
        assert!(!dev_run(), "a release build is never a dev run");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_command_is_heffy_brain_cmd_on_the_clients_port() {
        let addr: SocketAddr = "127.0.0.1:8799".parse().unwrap();
        let cmd = command(Path::new("python.exe"), addr, &"a".repeat(64));
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(
            args,
            [
                "-I",
                "-B",
                "-m",
                "heffy.cli",
                "serve",
                "--host",
                "127.0.0.1",
                "--port",
                "8799",
                "--only-named-hosted"
            ]
        );
        let envs: Vec<_> = cmd.get_envs().collect();
        assert!(envs.contains(&("HEFFY_EXIT_WITH_APP".as_ref(), Some("1".as_ref()))));
        let token = "a".repeat(64);
        assert!(envs.contains(&("HEFFY_OWNER_TOKEN".as_ref(), Some(token.as_ref()))));
        // Owner authentication only: never the desktop app's config trust mode.
        assert!(envs.contains(&("HEFFY_APP_KEYS".as_ref(), None)));
    }

    #[test]
    fn nothing_starts_outside_an_install_or_when_a_brain_listens() {
        let exe = Path::new("heffy-windows.exe");
        let addr = free_addr();
        assert!(
            ensure(&format!("ws://{addr}/v1/session"), exe, START_WAIT)
                .unwrap()
                .started
                .is_none()
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/v1/session", listener.local_addr().unwrap());
        let ensured = ensure(&url, exe, START_WAIT).unwrap();
        assert!(ensured.started.is_none() && ensured.owner_token.is_none());
        assert_eq!(ensured.url, url);
        assert!(ensure("ws://example.com:8765/v1/session", exe, START_WAIT).is_err());
    }

    #[test]
    fn a_launcher_token_is_used_only_while_its_brain_listens() {
        let exe = Path::new("heffy-windows.exe");
        let token = Some("a".repeat(64));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/v1/session", listener.local_addr().unwrap());
        let ensured = ensure_with(&url, exe, START_WAIT, token.clone()).unwrap();
        assert_eq!(ensured.owner_token, token, "the launcher's brain proves its token");
        // The launcher's brain has gone: the token is not offered to whatever
        // comes next; the run goes on as if no launcher were involved (here
        // outside an install, so nothing starts and nothing is verified).
        // (Port 1: nothing listens there, and no other test can take it.)
        let gone = "ws://127.0.0.1:1/v1/session";
        let ensured = ensure_with(gone, exe, START_WAIT, token).unwrap();
        assert!(ensured.started.is_none() && ensured.owner_token.is_none());
    }

    #[test]
    fn a_missing_brain_program_says_so() {
        let err = StartedBrain::start(Command::new("heffy-no-such-python"), free_addr(), START_WAIT)
            .err()
            .unwrap();
        assert!(
            err.starts_with("cannot start the bundled brain (heffy-no-such-python):"),
            "{err}"
        );
    }

    #[cfg(unix)]
    fn sh(script: &str) -> Command {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", script]);
        cmd
    }

    #[cfg(unix)]
    #[test]
    fn a_brain_that_exits_at_once_reports_its_own_output() {
        let cmd = sh("echo 'brain python: test'; echo 'ModuleNotFoundError: No module named heffy' >&2; exit 3");
        let addr = free_addr();
        let err = StartedBrain::start(cmd, addr, START_WAIT).err().unwrap();
        assert!(
            err.starts_with(&format!("the brain exited (exit code 3) before it listened on {addr}.")),
            "{err}"
        );
        assert!(
            err.contains("\nbrain: ModuleNotFoundError: No module named heffy"),
            "{err}"
        );
        assert!(err.contains("\nbrain: brain python: test"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn a_silent_brain_that_never_listens_is_stopped() {
        let start = Instant::now();
        let err = StartedBrain::start(sh("exec sleep 30"), free_addr(), Duration::from_millis(500))
            .err()
            .unwrap();
        assert!(err.contains("did not listen"), "{err}");
        assert!(err.ends_with("It printed nothing."), "{err}");
        assert!(start.elapsed() < Duration::from_secs(10), "stopped, not waited out");
    }

    #[cfg(unix)]
    #[test]
    fn a_listening_brain_is_used_and_stopped_on_drop() {
        // A stand-in brain that prints a note and then listens until killed.
        let addr = free_addr();
        let script = format!(
            "echo 'note: model x needs KEY, which is not set'; \
             exec python3 -c 'import socket, time; s = socket.socket(); \
             s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind((\"127.0.0.1\", {})); s.listen(); time.sleep(60)'",
            addr.port()
        );
        let mut brain = StartedBrain::start(sh(&script), addr, Duration::from_secs(20)).unwrap();
        assert_eq!(brain.notes(), ["note: model x needs KEY, which is not set"]);
        assert!(brain.exited().is_none(), "still running");
        drop(brain);
        assert!(!listening(addr), "the brain stopped with the run");
    }

    #[cfg(unix)]
    #[test]
    fn a_brain_that_dies_during_the_run_says_why() {
        let addr = free_addr();
        let script = format!(
            "exec python3 -c 'import socket, sys, time; s = socket.socket(); \
             s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind((\"127.0.0.1\", {})); s.listen(); \
             time.sleep(1); print(\"error: boom\", file=sys.stderr); sys.exit(4)'",
            addr.port()
        );
        let mut brain = StartedBrain::start(sh(&script), addr, Duration::from_secs(20)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let why = loop {
            if let Some(why) = brain.exited() {
                break why;
            }
            assert!(Instant::now() < deadline, "the stand-in brain should exit");
            std::thread::sleep(Duration::from_millis(100));
        };
        assert_eq!(
            why,
            "the brain exited (exit code 4) during the run. Its output:\nbrain: error: boom"
        );
    }
}
