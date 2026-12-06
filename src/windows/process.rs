use std::{
    ffi::OsString,
    io::{self, BufReader, Read},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use crate::{models::ProcessResult, windows::encoding::decode_windows_output};

#[derive(Clone, Debug)]
pub struct ProcessSpec {
    pub executable: PathBuf,
    pub arguments: Vec<OsString>,
}

impl ProcessSpec {
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self { executable: executable.into(), arguments: Vec::new() }
    }

    pub fn arg(mut self, argument: impl Into<OsString>) -> Self {
        self.arguments.push(argument.into());
        self
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ProcessError {
    #[error("le binaire n'est pas un chemin absolu : {0}")]
    NonAbsolutePath(PathBuf),
    #[error("le binaire système n'est pas autorisé : {0}")]
    NotAllowed(PathBuf),
    #[error("impossible de lancer {path}: {source}")]
    Spawn { path: PathBuf, source: io::Error },
    #[error("l'opération a été annulée")]
    Cancelled,
    #[error("erreur d'attente du processus: {0}")]
    Wait(#[from] io::Error),
}

#[derive(Default)]
pub struct WindowsProcessRunner;

#[derive(Clone, Copy)]
enum OutputStream {
    Stdout,
    Stderr,
}

struct OutputChunk {
    stream: OutputStream,
    bytes: Vec<u8>,
    error: Option<io::Error>,
}

impl WindowsProcessRunner {
    pub fn new() -> Self {
        Self
    }

    pub fn validate(&self, spec: &ProcessSpec) -> Result<(), ProcessError> {
        if !spec.executable.is_absolute() {
            return Err(ProcessError::NonAbsolutePath(spec.executable.clone()));
        }
        let allowed =
            spec.executable.file_name().and_then(|name| name.to_str()).is_some_and(|name| {
                matches!(
                    name.to_ascii_lowercase().as_str(),
                    "dism.exe"
                        | "sfc.exe"
                        | "mpcmdrun.exe"
                        | "powershell.exe"
                        | "ipconfig.exe"
                        | "winget.exe"
                        | "store.exe"
                        | "wsreset.exe"
                )
            });
        if !allowed {
            return Err(ProcessError::NotAllowed(spec.executable.clone()));
        }
        Ok(())
    }

    /// Lance uniquement un binaire système absolu, sans shell, avec stdout et
    /// stderr capturés en parallèle. Le callback est appelé au fil des lignes.
    pub fn run_streaming<F>(
        &self,
        spec: &ProcessSpec,
        on_output: F,
        cancel_requested: &AtomicBool,
    ) -> Result<ProcessResult, ProcessError>
    where
        F: FnMut(String),
    {
        self.run_streaming_with_idle(spec, on_output, |_, _| {}, cancel_requested)
    }

    pub fn run_streaming_with_idle<F, I>(
        &self,
        spec: &ProcessSpec,
        mut on_output: F,
        mut on_idle: I,
        cancel_requested: &AtomicBool,
    ) -> Result<ProcessResult, ProcessError>
    where
        F: FnMut(String),
        I: FnMut(Duration, Duration),
    {
        self.validate(spec)?;
        let started = Instant::now();
        let mut last_output_at = started;
        let mut last_idle_check = started;
        let mut command = Command::new(&spec.executable);
        command
            .args(&spec.arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
            command.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = command
            .spawn()
            .map_err(|source| ProcessError::Spawn { path: spec.executable.clone(), source })?;
        let _ = set_above_normal_priority(&child);
        let stdout = child.stdout.take().ok_or_else(|| ProcessError::Spawn {
            path: spec.executable.clone(),
            source: io::Error::other("stdout absent"),
        })?;
        let stderr = child.stderr.take().ok_or_else(|| ProcessError::Spawn {
            path: spec.executable.clone(),
            source: io::Error::other("stderr absent"),
        })?;

        let (sender, receiver) = mpsc::channel();
        spawn_reader(stdout, OutputStream::Stdout, sender.clone());
        spawn_reader(stderr, OutputStream::Stderr, sender);

        let mut stdout_text = String::new();
        let mut stderr_text = String::new();
        let mut cancelled = false;
        let mut read_error = None;
        loop {
            if cancel_requested.load(Ordering::Acquire) && !cancelled {
                cancel_defender_scan(&spec.executable);
                let _ = child.kill();
                cancelled = true;
            }
            match receiver.recv_timeout(Duration::from_millis(100)) {
                Ok(chunk) => {
                    if let Some(error) = chunk.error {
                        read_error.get_or_insert(error);
                        continue;
                    }
                    last_output_at = Instant::now();
                    let text = decode_windows_output(&chunk.bytes)
                        .unwrap_or_else(|_| String::from_utf8_lossy(&chunk.bytes).into_owned());
                    let text = text.as_str();
                    match chunk.stream {
                        OutputStream::Stdout => {
                            append_capped(&mut stdout_text, text);
                            on_output(text.to_owned());
                        }
                        OutputStream::Stderr => {
                            append_capped(&mut stderr_text, text);
                            on_output(format!("stderr: {text}"));
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if cancel_requested.load(Ordering::Acquire) && !cancelled {
                        cancel_defender_scan(&spec.executable);
                        let _ = child.kill();
                        cancelled = true;
                    }
                    if last_idle_check.elapsed() >= Duration::from_secs(1) {
                        on_idle(started.elapsed(), last_output_at.elapsed());
                        last_idle_check = Instant::now();
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }

        let status = child.wait()?;
        if cancelled {
            return Err(ProcessError::Cancelled);
        }
        if let Some(error) = read_error {
            return Err(ProcessError::Wait(error));
        }
        Ok(ProcessResult {
            exit_code: status.code().unwrap_or(1) as u32,
            stdout: stdout_text,
            stderr: stderr_text,
            duration: started.elapsed(),
        })
    }
}

fn cancel_defender_scan(executable: &std::path::Path) {
    if !executable
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("MpCmdRun.exe"))
    {
        return;
    }
    let mut command = Command::new(executable);
    command
        .args(["-Scan", "-Cancel"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = command.spawn();
}

#[cfg(windows)]
fn set_above_normal_priority(child: &Child) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::System::Threading::{ABOVE_NORMAL_PRIORITY_CLASS, SetPriorityClass};

    let result = unsafe { SetPriorityClass(child.as_raw_handle(), ABOVE_NORMAL_PRIORITY_CLASS) };
    if result == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(not(windows))]
fn set_above_normal_priority(_child: &Child) -> io::Result<()> {
    Ok(())
}

fn spawn_reader<R>(reader: R, stream: OutputStream, sender: mpsc::Sender<OutputChunk>)
where
    R: Read + Send + 'static,
{
    thread::spawn(move || {
        let mut reader = BufReader::new(reader);
        let mut pending = Vec::new();
        let mut chunk = [0_u8; 4096];
        let mut utf16 = None;
        let mut previous_cr = false;
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    pending.extend_from_slice(&chunk[..read]);
                    if utf16.is_none() && pending.len() >= 4 {
                        utf16 = Some(
                            pending.starts_with(&[0xff, 0xfe])
                                || (pending[1] == 0 && pending[3] == 0),
                        );
                        if pending.starts_with(&[0xff, 0xfe]) {
                            pending.drain(..2);
                        }
                    }
                    // A short single-byte line must not wait for four bytes or EOF.
                    // The second byte distinguishes it from UTF-16LE ASCII.
                    if utf16.is_none()
                        && pending.len() >= 2
                        && pending[1] != 0
                        && !pending.starts_with(&[0xff, 0xfe])
                        && pending.iter().any(|byte| *byte == b'\r' || *byte == b'\n')
                    {
                        utf16 = Some(false);
                    }
                    let Some(wide) = utf16 else { continue };
                    loop {
                        let separator = if wide {
                            pending
                                .chunks_exact(2)
                                .position(|pair| {
                                    pair[1] == 0 && (pair[0] == b'\r' || pair[0] == b'\n')
                                })
                                .map(|index| index * 2)
                        } else {
                            pending.iter().position(|byte| *byte == b'\r' || *byte == b'\n')
                        };
                        let Some(separator) = separator else { break };
                        let mut bytes = pending.drain(..separator).collect::<Vec<_>>();
                        let delimiter = pending[0];
                        pending.drain(..if wide { 2 } else { 1 });
                        let paired_lf = previous_cr && bytes.is_empty() && delimiter == b'\n';
                        previous_cr = delimiter == b'\r';
                        if paired_lf {
                            continue;
                        }
                        if wide && !bytes.is_empty() {
                            bytes.splice(0..0, [0xff, 0xfe]);
                        }
                        if sender.send(OutputChunk { stream, bytes, error: None }).is_err() {
                            return;
                        }
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    let _ =
                        sender.send(OutputChunk { stream, bytes: Vec::new(), error: Some(error) });
                    break;
                }
            }
        }
        if !pending.is_empty() {
            if utf16 == Some(true) {
                pending.splice(0..0, [0xff, 0xfe]);
            }
            let _ = sender.send(OutputChunk { stream, bytes: pending, error: None });
        }
    });
}

fn append_capped(destination: &mut String, text: &str) {
    destination.push_str(text);
    destination.push('\n');
}

#[cfg(test)]
mod stream_tests {
    use super::*;
    use std::io::Cursor;

    struct ByteReader(Cursor<Vec<u8>>);
    impl Read for ByteReader {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0.read(&mut buffer[..1])
        }
    }

    fn read_lines(bytes: Vec<u8>) -> Vec<String> {
        let (sender, receiver) = mpsc::channel();
        spawn_reader(Cursor::new(bytes), OutputStream::Stdout, sender);
        receiver
            .into_iter()
            .map(|chunk| {
                assert!(chunk.error.is_none());
                decode_windows_output(&chunk.bytes).unwrap()
            })
            .collect()
    }

    #[test]
    fn emits_carriage_returns_newlines_and_final_partial_line() {
        assert_eq!(read_lines(b"first\rsecond\r\nlast".to_vec()), ["first", "second", "last"]);
        assert_eq!(read_lines(b"first\r\n\r\nlast".to_vec()), ["first", "", "last"]);
    }

    #[test]
    fn emits_short_line_before_stream_closes() {
        use std::io::Read;
        struct ShortThenWait {
            sent: bool,
            proceed: mpsc::Receiver<()>,
        }
        impl Read for ShortThenWait {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                if !self.sent {
                    self.sent = true;
                    buffer[..2].copy_from_slice(b"1\r");
                    Ok(2)
                } else {
                    let _ = self.proceed.recv();
                    Ok(0)
                }
            }
        }
        let (sender, receiver) = mpsc::channel();
        let (proceed, proceed_rx) = mpsc::channel();
        spawn_reader(
            ShortThenWait { sent: false, proceed: proceed_rx },
            OutputStream::Stdout,
            sender,
        );
        let line = receiver.recv_timeout(Duration::from_secs(2));
        let _ = proceed.send(());
        assert_eq!(decode_windows_output(&line.unwrap().bytes).unwrap(), "1");
    }

    #[cfg(windows)]
    #[test]
    fn captures_actual_windows_repair_tools_help() {
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        for executable in ["dism.exe", "sfc.exe"] {
            let spec = ProcessSpec::new(system.join(executable)).arg("/?");
            let mut observed = Vec::new();
            let result = WindowsProcessRunner::new()
                .run_streaming(&spec, |line| observed.push(line), &AtomicBool::new(false))
                .unwrap();
            assert!(!observed.is_empty(), "aucune sortie native de {executable}");
            assert!(!result.stdout.is_empty() || !result.stderr.is_empty());
        }
    }

    #[test]
    fn preserves_utf16_lines_and_accents() {
        let mut bytes = vec![0xff, 0xfe];
        bytes.extend("Début\r42 %\r\nfin".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(read_lines(bytes.clone()), ["Début", "42 %", "fin"]);
        let (sender, receiver) = mpsc::channel();
        spawn_reader(ByteReader(Cursor::new(bytes)), OutputStream::Stdout, sender);
        let lines: Vec<_> = receiver
            .into_iter()
            .map(|chunk| decode_windows_output(&chunk.bytes).unwrap())
            .collect();
        assert_eq!(lines, ["Début", "42 %", "fin"]);
    }

    #[test]
    fn capture_is_not_truncated() {
        let mut captured = String::new();
        let text = "a".repeat(2 * 1024 * 1024 + 1);
        append_capped(&mut captured, &text);
        assert_eq!(captured.len(), text.len() + 1);
    }

    #[cfg(windows)]
    #[test]
    fn drains_large_stdout_and_stderr_without_deadlock() {
        let powershell = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let script = "[Console]::Out.WriteLine(('a' * 1048576)); [Console]::Error.WriteLine(('b' * 1048576)); exit 7";
        let spec = ProcessSpec::new(powershell).arg("-NoProfile").arg("-Command").arg(script);
        let result = WindowsProcessRunner::new()
            .run_streaming(&spec, |_| {}, &AtomicBool::new(false))
            .unwrap();
        assert_eq!(result.exit_code, 7);
        assert_eq!(result.stdout.trim_end().len(), 1_048_576);
        assert_eq!(result.stderr.trim_end().len(), 1_048_576);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "test de silence de plus de 130 secondes"]
    fn waits_through_long_silence_and_collects_both_streams_and_exit_code() {
        let powershell = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let script = "[Console]::Out.Write(\"début`r42%`r\"); [Console]::Out.Flush(); [Console]::Error.WriteLine('erreur native'); Start-Sleep -Seconds 132; [Console]::Out.Write('fin partielle'); exit 23";
        let spec = ProcessSpec::new(powershell).arg("-NoProfile").arg("-Command").arg(script);
        let mut lines = Vec::new();
        let result = WindowsProcessRunner::new()
            .run_streaming(&spec, |line| lines.push(line), &AtomicBool::new(false))
            .unwrap();
        assert_eq!(result.exit_code, 23);
        assert!(result.duration >= Duration::from_secs(130));
        assert!(result.stdout.contains("42%"));
        assert!(result.stdout.contains("fin partielle"));
        assert!(result.stderr.contains("erreur native"));
        assert!(lines.iter().any(|line| line.contains("42%")));
    }
}
