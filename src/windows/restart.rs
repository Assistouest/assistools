use std::process::{Command, Stdio};

use crate::windows::paths;

pub fn request_restart() -> Result<(), String> {
    let executable = paths::system_directory()?.join("shutdown.exe");
    let mut command = Command::new(&executable);
    command
        .args(["/r", "/t", "0", "/d", "p:0:0"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.output().map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        let error = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(if error.is_empty() {
            format!("shutdown.exe a renvoyé le code {}", output.status.code().unwrap_or(1))
        } else {
            error
        })
    }
}
