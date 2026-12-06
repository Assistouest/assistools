use std::path::PathBuf;

const OPTIMIZE_SCRIPT: &str = r#"
$ErrorActionPreference = 'Continue'
Import-Module Storage -ErrorAction Stop
$volumes = @(Get-Volume | Where-Object { $_.DriveType -eq 'Fixed' -and $_.DriveLetter } | Sort-Object DriveLetter)
if ($volumes.Count -eq 0) {
    Write-Output 'ASSISTOOLS_STORAGE|NO_FIXED_VOLUME'
}
foreach ($volume in $volumes) {
    $drive = [string]$volume.DriveLetter
    $label = [string]$volume.FileSystemLabel
    Write-Output ('ASSISTOOLS_STORAGE|START|' + $drive + '|' + $label)
    try {
        # Sans -Defrag ni -ReTrim : Windows choisit l'opération adaptée au type du volume.
        Optimize-Volume -DriveLetter $drive -Verbose -ErrorAction Stop
        Write-Output ('ASSISTOOLS_STORAGE|DONE|' + $drive)
    } catch {
        Write-Error ('ASSISTOOLS_STORAGE|FAILED|' + $drive + '|' + $_.Exception.Message)
    }
}
"#;

#[derive(Clone, Debug)]
pub struct StoragePlan {
    pub executable: PathBuf,
    pub arguments: Vec<String>,
}

impl StoragePlan {
    pub fn from_system_directory(system_directory: PathBuf) -> Result<Self, String> {
        let executable =
            system_directory.join("WindowsPowerShell").join("v1.0").join("powershell.exe");
        if !executable.is_file() {
            return Err(format!("PowerShell introuvable : {}", executable.display()));
        }
        Ok(Self {
            executable,
            arguments: vec![
                "-NoLogo".to_owned(),
                "-NoProfile".to_owned(),
                "-NonInteractive".to_owned(),
                "-ExecutionPolicy".to_owned(),
                "Bypass".to_owned(),
                "-Command".to_owned(),
                OPTIMIZE_SCRIPT.to_owned(),
            ],
        })
    }
}
