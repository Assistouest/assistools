use chrono::{DateTime, Duration as ChronoDuration, Utc};
use std::{
    path::Path,
    process::{Command, Stdio},
};

use crate::windows::encoding::decode_windows_output;

const START_RESTORE_POINT_DESCRIPTION: &str = "Assistools - avant maintenance";
const WINDOWS_RESTORE_POINT_INTERVAL: ChronoDuration = ChronoDuration::hours(24);

#[derive(Clone, Debug, Eq, PartialEq)]
struct RestorePoint {
    sequence: u32,
    creation_time: String,
}

/// Creates a restore point before maintenance, or reuses a recent one when
/// Windows' one-per-24-hours limit prevents another checkpoint.
pub fn create_before_maintenance(system_directory: &Path) -> Result<String, String> {
    let existing = list_restore_points(system_directory)?;
    if let Some(point) = recent_restore_point(&existing, Utc::now()) {
        return Ok(format!("point récent réutilisé (séquence {})", point.sequence));
    }

    let script = r#"
$ErrorActionPreference = 'Stop'
$description = '__ASSISTOOLS_DESCRIPTION__'
try {
    $previous = @(Get-ComputerRestorePoint | ForEach-Object { [uint32]$_.SequenceNumber })
    Checkpoint-Computer -Description $description -RestorePointType 'MODIFY_SETTINGS' -ErrorAction Stop
    $created = @(Get-ComputerRestorePoint | Where-Object {
        $sequence = [uint32]$_.SequenceNumber
        $_.Description -eq $description -and $previous -notcontains $sequence
    })
    if ($created.Count -eq 0) {
        throw 'Windows n''a pas confirmé la création du point de restauration.'
    }
    $created | Sort-Object SequenceNumber -Descending | Select-Object -First 1 -ExpandProperty SequenceNumber
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
"#
    .replace(
        "__ASSISTOOLS_DESCRIPTION__",
        &START_RESTORE_POINT_DESCRIPTION.replace('\'', "''"),
    );
    let output = run_powershell(system_directory, &script)?;
    let sequence = output
        .lines()
        .rev()
        .find_map(|line| line.trim().parse::<u32>().ok())
        .ok_or_else(|| "Windows n'a pas retourné le numéro du point créé".to_owned())?;
    Ok(format!("créé (séquence {sequence})"))
}

fn recent_restore_point<'a>(
    points: &'a [RestorePoint],
    now: DateTime<Utc>,
) -> Option<&'a RestorePoint> {
    points
        .iter()
        .filter_map(|point| {
            let created =
                DateTime::parse_from_rfc3339(&point.creation_time).ok()?.with_timezone(&Utc);
            let age = now.signed_duration_since(created);
            (age >= ChronoDuration::zero() && age < WINDOWS_RESTORE_POINT_INTERVAL)
                .then_some((point, created))
        })
        .max_by(|(_, left), (_, right)| left.cmp(right))
        .map(|(point, _)| point)
}

fn list_restore_points(system_directory: &Path) -> Result<Vec<RestorePoint>, String> {
    let script = r#"
$ErrorActionPreference = 'Stop'
$culture = [System.Globalization.CultureInfo]::InvariantCulture
Get-ComputerRestorePoint | ForEach-Object {
    $created = $_.ConvertToDateTime($_.CreationTime).ToUniversalTime()
    $time = $created.ToString('o', $culture)
    $sequence = ([uint32]$_.SequenceNumber).ToString($culture)
    Write-Output ($sequence + '|' + $time)
}
"#;
    let text = run_powershell(system_directory, script)?;
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            parse_restore_point(line).ok_or_else(|| {
                format!("Point de restauration illisible dans la réponse Windows : {line}")
            })
        })
        .collect()
}

fn run_powershell(system_directory: &Path, script: &str) -> Result<String, String> {
    let executable = system_directory.join("WindowsPowerShell").join("v1.0").join("powershell.exe");
    let mut command = Command::new(executable);
    command
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script])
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
    if !output.status.success() {
        let error = decode_windows_output(&output.stderr)
            .unwrap_or_else(|_| String::from_utf8_lossy(&output.stderr).into_owned());
        return Err(if error.trim().is_empty() {
            format!("PowerShell a renvoyé le code {}", output.status.code().unwrap_or(1))
        } else {
            error.trim().to_owned()
        });
    }
    decode_windows_output(&output.stdout)
        .or_else(|_| Ok(String::from_utf8_lossy(&output.stdout).into_owned()))
}

fn parse_restore_point(line: &str) -> Option<RestorePoint> {
    let (sequence, creation_time) = line.trim().split_once('|')?;
    DateTime::parse_from_rfc3339(creation_time).ok()?;
    Some(RestorePoint { sequence: sequence.parse().ok()?, creation_time: creation_time.to_owned() })
}
