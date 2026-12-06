use std::{
    path::PathBuf,
    process::{Command, Stdio},
};

use crate::windows::encoding::decode_windows_output;

const DETECTION_SCRIPT: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
$status = Get-MpComputerStatus
$securityCenterOk = $false
$products = @()
try {
    $products = @(Get-CimInstance -Namespace 'root\SecurityCenter2' -ClassName AntivirusProduct -ErrorAction Stop)
    $securityCenterOk = $true
} catch {}
$other = @($products | Where-Object {
    $_.displayName -and $_.displayName -notmatch '(?i)Microsoft Defender|Windows Defender'
} | Select-Object -ExpandProperty displayName -Unique)
$available = [bool]$status
$active = [bool]($status -and $status.AMServiceEnabled -and $status.AntivirusEnabled)
$otherText = [string]::Join(';', [string[]]$other)
Write-Output ('ASSISTOOLS_DEFENDER|' + $available + '|' + $active + '|' + $securityCenterOk + '|' + $otherText)
"#;

pub fn scan_completed(result: &crate::models::ProcessResult) -> bool {
    result.exit_code == 0
}

#[derive(Clone, Debug)]
pub struct DefenderPlan {
    pub executable: PathBuf,
}

#[derive(Clone, Debug)]
pub struct DefenderScanPlan {
    pub executable: PathBuf,
    pub arguments: Vec<String>,
}

impl DefenderScanPlan {
    pub fn discover() -> Result<Self, String> {
        let platform = std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .map(|path| path.join("Microsoft").join("Windows Defender").join("Platform"));
        let mut candidates = platform
            .and_then(|path| std::fs::read_dir(path).ok())
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                let (version, revision) = name.split_once('-').unwrap_or((&name, "0"));
                let parts = version
                    .split('.')
                    .map(str::parse::<u32>)
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?;
                if parts.len() < 2 {
                    return None;
                }
                let revision = revision.parse::<u32>().ok()?;
                let executable = entry.path().join("MpCmdRun.exe");
                executable.is_file().then_some(((parts, revision), executable))
            })
            .collect::<Vec<_>>();
        candidates.sort_by(|a, b| b.0.cmp(&a.0));
        let executable = candidates
            .into_iter()
            .next()
            .map(|(_, path)| path)
            .or_else(|| {
                std::env::var_os("ProgramFiles")
                    .map(PathBuf::from)
                    .map(|path| path.join("Windows Defender").join("MpCmdRun.exe"))
                    .filter(|path| path.is_file())
            })
            .ok_or_else(|| "MpCmdRun.exe introuvable".to_owned())?;
        Ok(Self { executable, arguments: vec!["-Scan".into(), "-ScanType".into(), "1".into()] })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DefenderStatus {
    pub available: bool,
    pub active: bool,
    pub security_center_available: bool,
    pub other_antivirus: Vec<String>,
}

impl DefenderPlan {
    pub fn from_system_directory(system_directory: PathBuf) -> Result<Self, String> {
        let executable =
            system_directory.join("WindowsPowerShell").join("v1.0").join("powershell.exe");
        if !executable.is_file() {
            return Err(format!("PowerShell introuvable : {}", executable.display()));
        }
        Ok(Self { executable })
    }
}

pub fn detect(plan: &DefenderPlan) -> Result<DefenderStatus, String> {
    let mut command = Command::new(&plan.executable);
    command
        .args(powershell_arguments(DETECTION_SCRIPT))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.output().map_err(|error| error.to_string())?;
    let stdout = decode_windows_output(&output.stdout)
        .unwrap_or_else(|_| String::from_utf8_lossy(&output.stdout).into_owned());
    let marker = stdout.lines().find(|line| line.trim().starts_with("ASSISTOOLS_DEFENDER|"));
    let Some(marker) = marker else {
        let stderr = decode_windows_output(&output.stderr)
            .unwrap_or_else(|_| String::from_utf8_lossy(&output.stderr).into_owned());
        return Err(if stderr.trim().is_empty() {
            format!(
                "état de Windows Defender non disponible (code {})",
                output.status.code().unwrap_or(1)
            )
        } else {
            stderr.trim().to_owned()
        });
    };
    parse_status(marker)
}

fn powershell_arguments(script: &str) -> Vec<String> {
    vec![
        "-NoLogo".to_owned(),
        "-NoProfile".to_owned(),
        "-NonInteractive".to_owned(),
        "-ExecutionPolicy".to_owned(),
        "Bypass".to_owned(),
        "-Command".to_owned(),
        script.to_owned(),
    ]
}

fn parse_status(line: &str) -> Result<DefenderStatus, String> {
    let fields = line.trim().splitn(5, '|').collect::<Vec<_>>();
    if fields.len() != 5 || fields[0] != "ASSISTOOLS_DEFENDER" {
        return Err("réponse Defender invalide".to_owned());
    }
    let parse_bool = |value: &str| match value {
        "True" | "true" => Ok(true),
        "False" | "false" => Ok(false),
        _ => Err(format!("valeur booléenne invalide : {value}")),
    };
    let other_antivirus = fields[4]
        .split(';')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    Ok(DefenderStatus {
        available: parse_bool(fields[1])?,
        active: parse_bool(fields[2])?,
        security_center_available: parse_bool(fields[3])?,
        other_antivirus,
    })
}

#[cfg(test)]
mod tests {
    use super::{parse_status, scan_completed};
    use crate::models::ProcessResult;
    use std::time::Duration;

    fn scan_result(exit_code: u32, stdout: &str) -> ProcessResult {
        ProcessResult {
            exit_code,
            stdout: stdout.to_owned(),
            stderr: String::new(),
            duration: Duration::ZERO,
        }
    }

    #[test]
    fn interprets_native_scan_exit_codes() {
        assert!(scan_completed(&scan_result(0, "")));
        assert!(!scan_completed(&scan_result(2, "")));
        assert!(!scan_completed(&scan_result(1, "")));
    }

    #[test]
    fn parses_active_defender_without_other_antivirus() {
        let status = parse_status("ASSISTOOLS_DEFENDER|True|True|True|").unwrap();
        assert!(status.available && status.active && status.security_center_available);
        assert!(status.other_antivirus.is_empty());
    }

    #[test]
    fn preserves_other_antivirus_names() {
        let status =
            parse_status("ASSISTOOLS_DEFENDER|True|True|True|Antivirus A;Antivirus B").unwrap();
        assert_eq!(status.other_antivirus, ["Antivirus A", "Antivirus B"]);
    }
}
