//! The one `llama-server` child that runs the built-in cleanup model.
//!
//! It listens on a loopback port with a per-launch key, so nothing else on the
//! machine can use it. A pid file lets the next launch kill a server a crash
//! left behind, so an orphan can't sit on the model's memory.

use log::{debug, trace, warn};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long the model gets to load before the engine counts as failed.
pub const READY_TIMEOUT: Duration = Duration::from_secs(30);
const HEALTH_POLL: Duration = Duration::from_millis(100);
const STDERR_TAIL_LINES: usize = 12;

pub const PID_FILE_NAME: &str = "server.pid";

#[derive(Clone, Debug)]
pub struct Endpoint {
    pub base_url: String,
    pub api_key: String,
}

/// Worker threads for the engine: half the CPUs, at least 2, at most 8.
pub fn thread_count(available: usize) -> usize {
    (available / 2).clamp(2, 8)
}

/// GPU layers: all of them on Apple silicon, none anywhere else.
pub fn gpu_layers() -> u32 {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        99
    } else {
        0
    }
}

/// The command line for `llama-server`.
pub fn build_args(
    model: &Path,
    port: u16,
    api_key: &str,
    threads: usize,
    gpu_layers: u32,
) -> Vec<String> {
    vec![
        "-m".to_string(),
        model.to_string_lossy().into_owned(),
        "--host".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        port.to_string(),
        "--api-key".to_string(),
        api_key.to_string(),
        "-c".to_string(),
        "4096".to_string(),
        "--threads".to_string(),
        threads.to_string(),
        "-ngl".to_string(),
        gpu_layers.to_string(),
        "--no-webui".to_string(),
        "--jinja".to_string(),
    ]
}

/// 32 random bytes as hex.
pub fn random_key() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|e| format!("No random numbers for the engine key: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn pick_free_port() -> Result<u16, String> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| format!("No free port for the Proofreading engine: {e}"))?;
    listener
        .local_addr()
        .map(|a| a.port())
        .map_err(|e| format!("No free port for the Proofreading engine: {e}"))
}

pub fn format_pid_file(pid: u32, exe: &Path) -> String {
    format!("{} {}", pid, exe.to_string_lossy())
}

pub fn parse_pid_file(contents: &str) -> Option<(u32, PathBuf)> {
    let (pid, exe) = contents.trim().split_once(' ')?;
    let pid: u32 = pid.parse().ok()?;
    let exe = exe.trim();
    (!exe.is_empty()).then(|| (pid, PathBuf::from(exe)))
}

#[cfg(unix)]
fn process_exe(pid: u32) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_link(format!("/proc/{pid}/exe")).ok()
    }
    #[cfg(target_os = "macos")]
    {
        let mut buf = vec![0u8; 4096];
        // SAFETY: the buffer is valid for `buf.len()` bytes.
        let n = unsafe {
            libc::proc_pidpath(
                pid as i32,
                buf.as_mut_ptr() as *mut libc::c_void,
                buf.len() as u32,
            )
        };
        if n <= 0 {
            return None;
        }
        buf.truncate(n as usize);
        Some(PathBuf::from(String::from_utf8_lossy(&buf).into_owned()))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        None
    }
}

/// Kills the process in the pid file when it is still alive and its executable
/// is `expected_exe`. Returns whether one was killed. The file is removed.
pub fn kill_orphan(pid_file: &Path, expected_exe: &Path) -> bool {
    let Ok(contents) = std::fs::read_to_string(pid_file) else {
        return false;
    };
    let _ = std::fs::remove_file(pid_file);
    let Some((pid, exe)) = parse_pid_file(&contents) else {
        return false;
    };
    if exe != expected_exe {
        return false;
    }
    kill_pid_if_exe(pid, &exe)
}

#[cfg(unix)]
fn kill_pid_if_exe(pid: u32, exe: &Path) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    let alive = unsafe { libc::kill(pid as i32, 0) } == 0;
    if !alive || process_exe(pid).as_deref() != Some(exe) {
        return false;
    }
    warn!("Stopping a cleanup engine left over from an earlier run (pid {pid})");
    // SAFETY: the pid was just checked to be our engine.
    unsafe { libc::kill(pid as i32, libc::SIGKILL) == 0 }
}

#[cfg(windows)]
fn kill_pid_if_exe(pid: u32, exe: &Path) -> bool {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    };
    // SAFETY: plain Win32 calls on a handle closed before returning.
    unsafe {
        let Ok(handle) = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
            false,
            pid,
        ) else {
            return false;
        };
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let named = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let killed = named
            && PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])) == exe
            && TerminateProcess(handle, 1).is_ok();
        let _ = CloseHandle(handle);
        killed
    }
}

/// A running engine.
pub struct ServerHandle {
    child: Child,
    pub endpoint: Endpoint,
    pub model_id: String,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
}

impl ServerHandle {
    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn tail(&self) -> String {
        self.stderr_tail
            .lock()
            .map(|t| t.iter().cloned().collect::<Vec<_>>().join(" | "))
            .unwrap_or_default()
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.kill();
    }
}

fn pump(stream: impl std::io::Read + Send + 'static, tail: Option<Arc<Mutex<VecDeque<String>>>>) {
    std::thread::spawn(move || {
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            trace!("cleanup engine: {line}");
            if let Some(tail) = &tail {
                if let Ok(mut t) = tail.lock() {
                    if t.len() >= STDERR_TAIL_LINES {
                        t.pop_front();
                    }
                    t.push_back(line);
                }
            }
        }
    });
}

/// Starts the engine and waits until it reports healthy. Must be called from a
/// long-lived thread (a runtime worker): on Linux the child dies with the thread
/// that spawned it (PR_SET_PDEATHSIG).
pub async fn start(
    root: &Path,
    server_binary: &Path,
    model_path: &Path,
    model_id: &str,
) -> Result<ServerHandle, String> {
    let pid_file = root.join(PID_FILE_NAME);
    kill_orphan(&pid_file, server_binary);

    let port = pick_free_port()?;
    let api_key = random_key()?;
    let threads = thread_count(
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4),
    );
    let args = build_args(model_path, port, &api_key, threads, gpu_layers());

    let mut command = Command::new(server_binary);
    command
        .args(&args)
        .current_dir(server_binary.parent().unwrap_or(root))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        if let Some(dir) = server_binary.parent() {
            command.env("LD_LIBRARY_PATH", dir);
        }
        // SAFETY: only async-signal-safe calls between fork and exec.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not start the Proofreading engine: {e}"))?;
    let tail = Arc::new(Mutex::new(VecDeque::new()));
    if let Some(out) = child.stdout.take() {
        pump(out, None);
    }
    if let Some(err) = child.stderr.take() {
        pump(err, Some(Arc::clone(&tail)));
    }
    if let Err(e) = std::fs::write(&pid_file, format_pid_file(child.id(), server_binary)) {
        debug!("Could not write the Proofreading engine pid file: {e}");
    }

    let mut handle = ServerHandle {
        child,
        endpoint: Endpoint {
            base_url: format!("http://127.0.0.1:{port}"),
            api_key,
        },
        model_id: model_id.to_string(),
        stderr_tail: tail,
    };

    let started = Instant::now();
    loop {
        if !handle.alive() {
            std::thread::sleep(Duration::from_millis(50)); // let the pump catch the last lines
            let detail = handle.tail();
            let _ = std::fs::remove_file(&pid_file);
            return Err(format!(
                "The Proofreading engine exited while starting: {detail}"
            ));
        }
        if let Ok(200) = crate::llm_client::get_status(
            &handle.endpoint.base_url,
            "/health",
            Duration::from_secs(2),
        )
        .await
        {
            debug!("Cleanup engine ready in {:?}", started.elapsed());
            return Ok(handle);
        }
        if started.elapsed() > READY_TIMEOUT {
            let detail = handle.tail();
            handle.kill();
            let _ = std::fs::remove_file(&pid_file);
            return Err(format!(
                "The Proofreading engine was not ready after {} seconds: {detail}",
                READY_TIMEOUT.as_secs()
            ));
        }
        tokio::time::sleep(HEALTH_POLL).await;
    }
}

/// Owns the single engine process.
#[derive(Default)]
pub struct CleanupServer {
    state: tokio::sync::Mutex<Option<ServerHandle>>,
}

impl CleanupServer {
    /// The running engine for `model_id`, started (or restarted for another
    /// model) when needed.
    pub async fn ensure(
        &self,
        root: &Path,
        server_binary: &Path,
        model_path: &Path,
        model_id: &str,
    ) -> Result<Endpoint, String> {
        let mut state = self.state.lock().await;
        if let Some(handle) = state.as_mut() {
            if handle.model_id == model_id && handle.alive() {
                return Ok(handle.endpoint.clone());
            }
            debug!("Restarting the Proofreading engine");
        }
        *state = None; // drops (kills) any old one
        let handle = start(root, server_binary, model_path, model_id).await?;
        let endpoint = handle.endpoint.clone();
        *state = Some(handle);
        Ok(endpoint)
    }

    pub async fn stop(&self, root: &Path) {
        let mut state = self.state.lock().await;
        if state.take().is_some() {
            debug!("Cleanup engine stopped");
        }
        let _ = std::fs::remove_file(root.join(PID_FILE_NAME));
    }

    /// For app exit: stops the engine without waiting on a start in flight (the
    /// pid file and the parent-death signal cover that one).
    pub fn stop_now(&self, root: &Path) {
        if let Ok(mut state) = self.state.try_lock() {
            state.take();
            let _ = std::fs::remove_file(root.join(PID_FILE_NAME));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threads_are_half_the_cpus_between_2_and_8() {
        assert_eq!(thread_count(1), 2);
        assert_eq!(thread_count(4), 2);
        assert_eq!(thread_count(8), 4);
        assert_eq!(thread_count(16), 8);
        assert_eq!(thread_count(64), 8);
    }

    #[test]
    fn the_command_line_is_the_pinned_one() {
        let args = build_args(Path::new("/m/model.gguf"), 5123, "abc", 4, 0);
        assert_eq!(
            args,
            [
                "-m",
                "/m/model.gguf",
                "--host",
                "127.0.0.1",
                "--port",
                "5123",
                "--api-key",
                "abc",
                "-c",
                "4096",
                "--threads",
                "4",
                "-ngl",
                "0",
                "--no-webui",
                "--jinja"
            ]
        );
    }

    #[test]
    fn gpu_layers_are_all_on_apple_silicon_only() {
        let expected = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            99
        } else {
            0
        };
        assert_eq!(gpu_layers(), expected);
    }

    #[test]
    fn the_key_is_64_hex_chars_and_differs_each_time() {
        let a = random_key().unwrap();
        let b = random_key().unwrap();
        assert_eq!(a.len(), 64);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn the_port_is_free_and_on_loopback() {
        let port = pick_free_port().unwrap();
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
    }

    #[test]
    fn the_pid_file_round_trips() {
        let text = format_pid_file(4242, Path::new("/opt/x/llama-server"));
        assert_eq!(text, "4242 /opt/x/llama-server");
        assert_eq!(
            parse_pid_file(&text),
            Some((4242, PathBuf::from("/opt/x/llama-server")))
        );
        assert_eq!(parse_pid_file("garbage"), None);
        assert_eq!(parse_pid_file("12 "), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_orphan_with_our_exe_is_killed_and_a_stranger_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join(PID_FILE_NAME);
        let sleep = std::fs::canonicalize(
            ["/bin/sleep", "/usr/bin/sleep"]
                .iter()
                .find(|p| Path::new(p).exists())
                .unwrap(),
        )
        .unwrap();

        // Same pid, but the file names another executable: left alone.
        let mut child = Command::new(&sleep).arg("30").spawn().unwrap();
        std::fs::write(
            &pid_file,
            format_pid_file(child.id(), Path::new("/not/ours")),
        )
        .unwrap();
        assert!(!kill_orphan(&pid_file, &sleep));
        assert!(child.try_wait().unwrap().is_none());

        // The file names the real executable: killed.
        std::fs::write(&pid_file, format_pid_file(child.id(), &sleep)).unwrap();
        for _ in 0..200 {
            if process_exe(child.id()).as_deref() == Some(sleep.as_path()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(kill_orphan(&pid_file, &sleep));
        assert!(child.wait().is_ok());
        assert!(!pid_file.exists());

        // A dead pid is harmless.
        std::fs::write(&pid_file, format_pid_file(child.id(), &sleep)).unwrap();
        assert!(!kill_orphan(&pid_file, &sleep));
    }
}
