use std::path::PathBuf;

pub const CHECK_HEALTH_ARGS: &[&str] = &["/Online", "/Cleanup-Image", "/CheckHealth"];
pub const SCAN_HEALTH_ARGS: &[&str] = &["/Online", "/Cleanup-Image", "/ScanHealth"];
pub const RESTORE_HEALTH_ARGS: &[&str] = &["/Online", "/Cleanup-Image", "/RestoreHealth"];

#[derive(Clone, Debug)]
pub struct DismPlan {
    pub executable: PathBuf,
    pub log_path: PathBuf,
    pub check_health_args: Vec<String>,
    pub scan_health_args: Vec<String>,
    pub restore_health_args: Vec<String>,
}

impl DismPlan {
    pub fn from_system_directory(system_directory: PathBuf) -> Result<Self, String> {
        if !system_directory.is_absolute() {
            return Err("le répertoire System32 doit être absolu".to_owned());
        }
        let executable = system_directory.join("dism.exe");
        let windows_directory = system_directory.parent().unwrap_or(&system_directory);
        let log_path = windows_directory.join("Logs").join("DISM").join("dism.log");
        Ok(Self {
            executable,
            log_path,
            check_health_args: CHECK_HEALTH_ARGS
                .iter()
                .map(|argument| (*argument).to_owned())
                .collect(),
            scan_health_args: SCAN_HEALTH_ARGS
                .iter()
                .map(|argument| (*argument).to_owned())
                .collect(),
            restore_health_args: RESTORE_HEALTH_ARGS
                .iter()
                .map(|argument| (*argument).to_owned())
                .collect(),
        })
    }
}

pub fn error_description(exit_code: u32) -> Option<&'static str> {
    match exit_code {
        0x800F_081F => Some(
            "les fichiers source nécessaires sont introuvables. Vérifiez la source Windows Update ou utilisez une source Windows correspondant à l’édition, à l’architecture, à la langue et à la version installées.",
        ),
        0x800F_0906 => Some(
            "le téléchargement des fichiers de réparation a échoué. Vérifiez l’accès à Windows Update et les stratégies WSUS ; une source Windows correspondante peut être utilisée.",
        ),
        0x800F_0831 => Some(
            "le magasin de composants Windows est endommagé. Consultez CBS.log pour identifier le package ou le manifeste concerné.",
        ),
        0x8007_0005 => Some(
            "accès refusé au magasin de composants ou à une ressource système. Vérifiez l’exécution élevée et consultez CBS.log avant de modifier des autorisations.",
        ),
        0x8007_0002 | 0x8007_0003 => Some(
            "un fichier ou un chemin requis est introuvable. Consultez le journal DISM et CBS.log.",
        ),
        0x8007_0570 => {
            Some("un fichier ou un répertoire est endommagé et illisible. Consultez CBS.log.")
        }
        _ => None,
    }
}

/// DISM affiche généralement sa progression dans une barre contenant un
/// pourcentage décimal, par exemple `65.0%`. Cette valeur est l'avancement de
/// l'outil, pas seulement un signal de vie.
pub fn progress_from_line(line: &str) -> Option<f32> {
    let percent = line.find('%')?;
    let digits = line[..percent]
        .chars()
        .rev()
        .take_while(|character| {
            character.is_ascii_digit() || *character == '.' || *character == ','
        })
        .collect::<String>();
    let value = digits.chars().rev().collect::<String>().replace(',', ".").parse::<f32>().ok()?;
    (0.0..=100.0).contains(&value).then_some(value / 100.0)
}

#[cfg(test)]
mod tests {
    use super::{DismPlan, error_description, progress_from_line};

    #[test]
    fn builds_health_diagnostic_and_repair_commands() {
        let plan = DismPlan::from_system_directory(std::env::temp_dir())
            .expect("absolute system directory");

        assert_eq!(plan.check_health_args, ["/Online", "/Cleanup-Image", "/CheckHealth"]);
        assert_eq!(plan.scan_health_args, ["/Online", "/Cleanup-Image", "/ScanHealth"]);
        assert_eq!(plan.restore_health_args, ["/Online", "/Cleanup-Image", "/RestoreHealth"]);
    }

    #[test]
    fn parses_dism_progress_bar() {
        assert_eq!(progress_from_line("[===========================65.0%=====]"), Some(0.65));
        assert_eq!(progress_from_line("[===========================65,5%=====]"), Some(0.655));
    }

    #[test]
    fn ignores_invalid_dism_progress() {
        assert_eq!(progress_from_line("Version : 10.0.26100.9549"), None);
    }

    #[test]
    fn explains_common_dism_repair_errors() {
        assert!(error_description(0x800F_081F).unwrap().contains("fichiers source"));
        assert!(error_description(0x800F_0906).unwrap().contains("téléchargement"));
        assert!(error_description(0x8007_0005).unwrap().contains("accès refusé"));
        assert_eq!(error_description(0xDEAD_BEEF), None);
    }
}
