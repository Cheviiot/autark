//! Native PTY sessions: `posix_openpt`, `fork`, `setsid`, `TIOCSCTTY`, `execve`.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

use crate::exec::{path_cstring, plan_launch, to_cstrings};

#[derive(Clone, Debug)]
pub struct CommandSpec {
    pub program: PathBuf,
    /// Arguments after argv[0].
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub cwd: PathBuf,
    pub rows: u16,
    pub cols: u16,
    /// Use `/system/bin/linker64` for binaries in app-private storage.
    pub linker_exec: bool,
    /// Autark prefix used for shebang rewriting.
    pub prefix: PathBuf,
}

impl CommandSpec {
    pub fn new(
        program: impl Into<PathBuf>,
        args: Vec<String>,
        env: BTreeMap<String, String>,
        cwd: impl Into<PathBuf>,
        prefix: impl Into<PathBuf>,
        linker_exec: bool,
    ) -> Self {
        Self {
            program: program.into(),
            args,
            env,
            cwd: cwd.into(),
            rows: 24,
            cols: 80,
            linker_exec,
            prefix: prefix.into(),
        }
    }

    pub fn with_size(mut self, cols: u16, rows: u16) -> Self {
        self.cols = cols.max(2);
        self.rows = rows.max(1);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChildExit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub success: bool,
}

impl ChildExit {
    fn from_status(status: i32) -> Self {
        if libc::WIFEXITED(status) {
            let code = libc::WEXITSTATUS(status);
            Self { code: Some(code), signal: None, success: code == 0 }
        } else if libc::WIFSIGNALED(status) {
            let signal = libc::WTERMSIG(status);
            Self { code: None, signal: Some(signal), success: false }
        } else {
            Self { code: None, signal: None, success: false }
        }
    }

    pub fn describe(&self) -> String {
        match (self.code, self.signal) {
            (Some(0), _) => "exited normally".into(),
            (Some(c), _) => format!("exited with status {c}"),
            (_, Some(s)) => format!("terminated by signal {s}"),
            _ => "terminated".into(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum SessionEvent {
    Output(Vec<u8>),
    Exit(ChildExit),
}

pub struct SessionHandle {
    writer: Mutex<OwnedFd>,
    pid: libc::pid_t,
    size: Mutex<(u16, u16)>,
    exited: Arc<AtomicBool>,
}

impl SessionHandle {
    pub fn pid(&self) -> i32 {
        self.pid
    }

    pub fn is_exited(&self) -> bool {
        self.exited.load(Ordering::Acquire)
    }

    pub fn write(&self, data: &[u8]) -> io::Result<()> {
        let fd = self.writer.lock().expect("poisoned");
        write_all_fd(fd.as_raw_fd(), data)
    }

    pub fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        let cols = cols.max(2);
        let rows = rows.max(1);
        let fd = self.writer.lock().expect("poisoned");
        let ws = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let rc = unsafe { libc::ioctl(fd.as_raw_fd(), libc::TIOCSWINSZ, &ws) };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        *self.size.lock().expect("poisoned") = (cols, rows);
        if !self.is_exited() {
            unsafe {
                libc::kill(self.pid, libc::SIGWINCH);
            }
        }
        Ok(())
    }

    pub fn signal(&self, sig: i32) -> io::Result<()> {
        let rc = unsafe { libc::kill(self.pid, sig) };
        if rc != 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::ESRCH) {
                return Ok(());
            }
            return Err(err);
        }
        Ok(())
    }

    pub fn terminate(&self) {
        let _ = self.signal(libc::SIGHUP);
    }
}

fn write_all_fd(fd: RawFd, mut data: &[u8]) -> io::Result<()> {
    while !data.is_empty() {
        let n = unsafe { libc::write(fd, data.as_ptr().cast(), data.len()) };
        if n < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            if err.raw_os_error() == Some(libc::EAGAIN) {
                let mut pfd = libc::pollfd { fd, events: libc::POLLOUT, revents: 0 };
                let rc = unsafe { libc::poll(&mut pfd, 1, 200) };
                if rc < 0 {
                    let e = io::Error::last_os_error();
                    if e.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                }
                continue;
            }
            return Err(err);
        }
        data = &data[n as usize..];
    }
    Ok(())
}

fn set_nonblocking(fd: RawFd) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

struct PtyPair {
    master: OwnedFd,
    slave: OwnedFd,
}

fn open_pty(cols: u16, rows: u16) -> io::Result<PtyPair> {
    let master = unsafe {
        libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC)
    };
    if master < 0 {
        return Err(io::Error::last_os_error());
    }
    let master = unsafe { OwnedFd::from_raw_fd(master) };
    if unsafe { libc::grantpt(master.as_raw_fd()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { libc::unlockpt(master.as_raw_fd()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut name = [0 as libc::c_char; 256];
    let rc = unsafe { libc::ptsname_r(master.as_raw_fd(), name.as_mut_ptr(), name.len()) };
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(rc));
    }
    let slave_path = unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) };
    let slave = unsafe {
        libc::open(
            slave_path.as_ptr(),
            libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC,
        )
    };
    if slave < 0 {
        return Err(io::Error::last_os_error());
    }
    let slave = unsafe { OwnedFd::from_raw_fd(slave) };

    let ws = libc::winsize {
        ws_row: rows.max(1),
        ws_col: cols.max(2),
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    if unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ, &ws) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // Put the line discipline in interactive UTF-8 mode with standard signal keys.
    unsafe {
        let mut term: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(slave.as_raw_fd(), &mut term) == 0 {
            term.c_iflag |= libc::ICRNL | libc::IXON | libc::BRKINT;
            term.c_iflag &= !(libc::IGNBRK | libc::INLCR | libc::IGNCR | libc::ISTRIP);
            term.c_oflag |= libc::OPOST | libc::ONLCR;
            term.c_lflag |= libc::ISIG | libc::ICANON | libc::IEXTEN | libc::ECHO | libc::ECHOE | libc::ECHOK | libc::ECHOCTL | libc::ECHOKE;
            term.c_cc[libc::VINTR] = 0x03;
            term.c_cc[libc::VQUIT] = 0x1c;
            term.c_cc[libc::VERASE] = 0x7f;
            term.c_cc[libc::VKILL] = 0x15;
            term.c_cc[libc::VEOF] = 0x04;
            term.c_cc[libc::VSTART] = 0x11;
            term.c_cc[libc::VSTOP] = 0x13;
            term.c_cc[libc::VSUSP] = 0x1a;
            #[cfg(any(target_os = "linux", target_os = "android"))]
            {
                term.c_cc[libc::VWERASE] = 0x17;
                term.c_cc[libc::VLNEXT] = 0x16;
                term.c_cc[libc::VREPRINT] = 0x12;
            }
            let _ = libc::tcsetattr(slave.as_raw_fd(), libc::TCSANOW, &term);
        }
    }

    Ok(PtyPair { master, slave })
}

/// Spawn a process attached to a fresh PTY.  `on_event` is called from the
/// session's reader thread.
pub fn spawn_session<F>(spec: CommandSpec, on_event: F) -> io::Result<SessionHandle>
where
    F: Fn(SessionEvent) + Send + 'static,
{
    let mut argv_all = Vec::with_capacity(spec.args.len() + 1);
    argv_all.push(spec.program.to_string_lossy().into_owned());
    argv_all.extend(spec.args.iter().cloned());

    let plan = plan_launch(&spec.program, &argv_all, &spec.env, &spec.prefix, spec.linker_exec)?;

    // Prepare every C string before fork so the child only performs syscalls.
    let exec_c = path_cstring(&plan.exec_path)?;
    let argv_c = to_cstrings(&plan.argv)?;
    let mut argv_ptrs: Vec<*const libc::c_char> = argv_c.iter().map(|c| c.as_ptr()).collect();
    argv_ptrs.push(std::ptr::null());

    let env_strings: Vec<String> = spec
        .env
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    let env_c = to_cstrings(&env_strings)?;
    let mut env_ptrs: Vec<*const libc::c_char> = env_c.iter().map(|c| c.as_ptr()).collect();
    env_ptrs.push(std::ptr::null());

    let cwd_c = CString::new(spec.cwd.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "cwd contains NUL"))?;

    let pty = open_pty(spec.cols, spec.rows)?;
    let mut err_pipe = [0 as libc::c_int; 2];
    let pipe_flags = libc::O_CLOEXEC;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let pipe_rc = unsafe { libc::pipe2(err_pipe.as_mut_ptr(), pipe_flags) };
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let pipe_rc = unsafe {
        let rc = libc::pipe(err_pipe.as_mut_ptr());
        if rc == 0 {
            libc::fcntl(err_pipe[0], libc::F_SETFD, libc::FD_CLOEXEC);
            libc::fcntl(err_pipe[1], libc::F_SETFD, libc::FD_CLOEXEC);
        }
        rc
    };
    if pipe_rc != 0 {
        return Err(io::Error::last_os_error());
    }
    let err_read = err_pipe[0];
    let err_write = err_pipe[1];

    let master_raw = pty.master.as_raw_fd();
    let slave_raw = pty.slave.as_raw_fd();

    let pid = unsafe { libc::fork() };
    if pid < 0 {
        let err = io::Error::last_os_error();
        unsafe {
            libc::close(err_read);
            libc::close(err_write);
        }
        return Err(err);
    }

    if pid == 0 {
        // Child: only async-signal-safe-ish syscalls from here on.
        unsafe {
            libc::close(err_read);
            libc::close(master_raw);
            let _ = libc::setsid();
            libc::ioctl(slave_raw, libc::TIOCSCTTY, 0);
            libc::dup2(slave_raw, 0);
            libc::dup2(slave_raw, 1);
            libc::dup2(slave_raw, 2);
            if slave_raw > 2 {
                libc::close(slave_raw);
            }
            // Restore default signal dispositions and an empty signal mask.
            for sig in [
                libc::SIGINT,
                libc::SIGTERM,
                libc::SIGHUP,
                libc::SIGCHLD,
                libc::SIGPIPE,
                libc::SIGQUIT,
                libc::SIGTSTP,
                libc::SIGTTIN,
                libc::SIGTTOU,
                libc::SIGWINCH,
            ] {
                libc::signal(sig, libc::SIG_DFL);
            }
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigprocmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());

            // Close all inherited non-standard descriptors except the error pipe.
            // Android has no close_range before API 34? It exists on recent
            // kernels; use closefrom-style loop bounded to a sane range only if
            // needed.  Most descriptors are CLOEXEC, so skip the expensive scan.

            if libc::chdir(cwd_c.as_ptr()) != 0 {
                let errno = io::Error::last_os_error().raw_os_error().unwrap_or(libc::EIO);
                let bytes = errno.to_ne_bytes();
                let _ = libc::write(err_write, bytes.as_ptr().cast(), bytes.len());
                libc::_exit(127);
            }
            libc::execve(exec_c.as_ptr(), argv_ptrs.as_ptr(), env_ptrs.as_ptr());
            let errno = io::Error::last_os_error().raw_os_error().unwrap_or(libc::EIO);
            let bytes = errno.to_ne_bytes();
            let _ = libc::write(err_write, bytes.as_ptr().cast(), bytes.len());
            libc::_exit(127);
        }
    }

    // Parent.
    unsafe {
        libc::close(err_write);
    }
    let mut errno_bytes = [0u8; 4];
    let mut got = 0usize;
    loop {
        let n = unsafe {
            libc::read(
                err_read,
                errno_bytes[got..].as_mut_ptr().cast(),
                errno_bytes.len() - got,
            )
        };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        if n == 0 {
            break;
        }
        got += n as usize;
        if got == 4 {
            break;
        }
    }
    unsafe {
        libc::close(err_read);
    }
    if got == 4 {
        let errno = i32::from_ne_bytes(errno_bytes);
        let mut status = 0;
        unsafe {
            libc::waitpid(pid, &mut status, 0);
        }
        return Err(io::Error::from_raw_os_error(errno));
    }

    // Slave is no longer needed in the parent.
    drop(pty.slave);
    let master = pty.master;
    let writer = try_clone_fd(master.as_raw_fd())?;
    set_nonblocking(master.as_raw_fd())?;

    let exited = Arc::new(AtomicBool::new(false));
    let exited_thread = Arc::clone(&exited);

    let reader_result = thread::Builder::new()
        .name("autark-pty".into())
        .spawn(move || {
            reader_loop(master, pid, on_event, exited_thread);
        });
    if let Err(e) = reader_result {
        unsafe {
            libc::kill(pid, libc::SIGKILL);
            let mut status = 0;
            libc::waitpid(pid, &mut status, 0);
        }
        return Err(e);
    }

    Ok(SessionHandle {
        writer: Mutex::new(writer),
        pid,
        size: Mutex::new((spec.cols, spec.rows)),
        exited,
    })
}

fn try_clone_fd(fd: RawFd) -> io::Result<OwnedFd> {
    let dup = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
    if dup < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(dup) })
}

fn reader_loop(master: OwnedFd, pid: libc::pid_t, on_event: impl Fn(SessionEvent), exited: Arc<AtomicBool>) {
    let fd = master.as_raw_fd();
    let mut reaped: Option<ChildExit> = None;
    let mut saw_eof = false;
    let mut buf = vec![0u8; 32 * 1024];

    loop {
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, 100) };
        if rc > 0 && (pfd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR)) != 0 {
            loop {
                let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
                if n > 0 {
                    on_event(SessionEvent::Output(buf[..n as usize].to_vec()));
                } else if n == 0 {
                    saw_eof = true;
                    break;
                } else {
                    let err = io::Error::last_os_error();
                    match err.raw_os_error() {
                        Some(libc::EINTR) => continue,
                        Some(libc::EAGAIN) => break,
                        Some(libc::EIO) => {
                            saw_eof = true;
                            break;
                        }
                        _ => {
                            saw_eof = true;
                            break;
                        }
                    }
                }
            }
        }

        if reaped.is_none() {
            let mut status = 0;
            let r = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
            if r == pid {
                reaped = Some(ChildExit::from_status(status));
                // Drain any bytes still buffered in the pty before reporting exit.
                loop {
                    let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
                    if n > 0 {
                        on_event(SessionEvent::Output(buf[..n as usize].to_vec()));
                    } else {
                        break;
                    }
                }
                break;
            } else if r < 0 {
                let err = io::Error::last_os_error();
                if err.kind() != io::ErrorKind::Interrupted {
                    reaped = Some(ChildExit { code: None, signal: None, success: false });
                    break;
                }
            }
        }
        if saw_eof {
            // No more output will arrive; block briefly for the child to exit.
            let mut status = 0;
            loop {
                let r = unsafe { libc::waitpid(pid, &mut status, 0) };
                if r == pid {
                    reaped = Some(ChildExit::from_status(status));
                    break;
                }
                if r < 0 {
                    let err = io::Error::last_os_error();
                    if err.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    reaped = Some(ChildExit { code: None, signal: None, success: false });
                    break;
                }
            }
            break;
        }
        if rc < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
    }

    // Mark the session finished *before* publishing the exit event so a
    // consumer that wakes on SessionEvent::Exit observes is_exited() == true.
    exited.store(true, Ordering::Release);
    if let Some(exit) = reaped {
        on_event(SessionEvent::Exit(exit));
    }
}

/// Convenience wrapper used by the GUI: returns a `futures` channel receiver.
pub fn spawn_channel(spec: CommandSpec) -> io::Result<(SessionHandle, UnboundedReceiver<SessionEvent>)> {
    let (tx, rx): (UnboundedSender<SessionEvent>, UnboundedReceiver<SessionEvent>) = unbounded();
    let handle = spawn_session(spec, move |event| {
        let _ = tx.unbounded_send(event);
    })?;
    Ok((handle, rx))
}

/// Read all output from a session until the reader thread closes the channel.
pub fn collect_session(rx: &mut UnboundedReceiver<SessionEvent>) -> (Vec<u8>, Option<ChildExit>) {
    use futures::StreamExt;
    let mut out = Vec::new();
    let mut exit = None;
    futures::executor::block_on(async {
        while let Some(event) = rx.next().await {
            match event {
                SessionEvent::Output(bytes) => out.extend_from_slice(&bytes),
                SessionEvent::Exit(status) => exit = Some(status),
            }
        }
    });
    (out, exit)
}

/// Used by tests on Unix hosts.
pub fn write_stdin(fd: RawFd, data: &[u8]) -> io::Result<()> {
    write_all_fd(fd, data)
}

/// Read a file into a Vec without pulling Read into callers.
pub fn read_all(path: &Path) -> io::Result<Vec<u8>> {
    let mut f = std::fs::File::open(path)?;
    let mut out = Vec::new();
    f.read_to_end(&mut out)?;
    Ok(out)
}

/// Write all bytes to a file.
pub fn write_file(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    f.write_all(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn host_spec(script: &str) -> CommandSpec {
        let mut env = BTreeMap::new();
        env.insert("PATH".into(), "/usr/bin:/bin".into());
        env.insert("TERM".into(), "dumb".into());
        CommandSpec::new(
            "/bin/sh",
            vec!["-c".into(), script.into()],
            env,
            "/tmp",
            "/tmp/autark-nope",
            false,
        )
        .with_size(100, 30)
    }

    #[test]
    fn spawns_through_pty_and_collects_output() {
        let (mut handle, mut rx) = spawn_channel(host_spec("printf 'hello'; printf ' world'; exit 7")).unwrap();
        let (out, exit) = collect_session(&mut rx);
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("hello world"), "out={text:?}");
        let exit = exit.expect("exit event");
        assert_eq!(exit.code, Some(7));
        assert!(!exit.success);
        assert!(handle.is_exited());
    }

    #[test]
    fn interactive_input_echo_and_resize() {
        let (handle, mut rx) = spawn_channel(host_spec("read line; printf 'got:%s' \"$line\"")).unwrap();
        handle.resize(120, 40).unwrap();
        handle.write(b"typed text\n").unwrap();
        let (out, exit) = collect_session(&mut rx);
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("got:typed text"), "out={text:?}");
        assert!(exit.unwrap().success);
    }

    #[test]
    fn signal_terminates_session() {
        let (handle, mut rx) = spawn_channel(host_spec("sleep 30")).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        handle.signal(libc::SIGTERM).unwrap();
        let (_out, exit) = collect_session(&mut rx);
        let exit = exit.expect("exit event");
        assert_eq!(exit.signal, Some(libc::SIGTERM));
    }

    #[test]
    fn missing_program_reports_enoent() {
        let mut env = BTreeMap::new();
        env.insert("PATH".into(), "/usr/bin:/bin".into());
        let spec = CommandSpec::new("/nonexistent/autark-test-binary", vec![], env, "/tmp", "/tmp/none", false);
        let err = spawn_session(spec, |_| {}).err().expect("must fail");
        assert_eq!(err.raw_os_error(), Some(libc::ENOENT));
    }
}
