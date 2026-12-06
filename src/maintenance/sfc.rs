use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScanOutcome {
    Clean,
    Repaired,
    UnrepairedCorruption,
    CouldNotComplete,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct SfcPlan {
    pub executable: PathBuf,
    pub arguments: Vec<String>,
    pub cbs_log: PathBuf,
}

impl SfcPlan {
    pub fn from_system_directory(system_directory: PathBuf) -> Result<Self, String> {
        if !system_directory.is_absolute() {
            return Err("le répertoire System32 doit être absolu".to_owned());
        }
        Ok(Self {
            executable: system_directory.join("sfc.exe"),
            arguments: vec!["/scannow".to_owned()],
            cbs_log: system_directory
                .parent()
                .unwrap_or(&system_directory)
                .join("Logs")
                .join("CBS")
                .join("CBS.log"),
        })
    }
}

/// SFC writes its determinate progress to stdout, usually as a carriage-return
/// update rather than a newline. The process reader normalizes both separators;
/// this parser turns the native percentage into a UI fraction.
pub fn progress_from_line(line: &str) -> Option<f32> {
    let percent = line.find('%')?;
    let digits = line[..percent]
        .chars()
        .rev()
        .skip_while(|character| character.is_whitespace())
        .take_while(|character| character.is_ascii_digit())
        .collect::<String>();
    let value = digits.chars().rev().collect::<String>().parse::<u8>().ok()?;
    (value <= 100).then_some(f32::from(value) / 100.0)
}

pub fn outcome_from_output(output: &str) -> ScanOutcome {
    let output = output.to_lowercase().replace('’', "'").replace('‘', "'");

    if output.contains("did not find any integrity violations")
        || output.contains("n'a trouvé aucune violation d'intégrité")
        || output.contains("n'a detecte aucune violation d'integrite")
    {
        ScanOutcome::Clean
    } else if output.contains("could not perform the requested operation")
        || output.contains("could not start the repair service")
        || output.contains("n'a pas pu effectuer l'opération demandée")
        || output.contains("n'a pas pu effectuer l'operation demandee")
        || output.contains("n'a pas pu démarrer le service de réparation")
        || output.contains("n'a pas pu demarrer le service de reparation")
    {
        ScanOutcome::CouldNotComplete
    } else if output.contains("found corrupt files but was unable to fix")
        || (output.contains("n'a pas pu réparer") && output.contains("fichier"))
        || (output.contains("n'a pas pu reparer") && output.contains("fichier"))
    {
        ScanOutcome::UnrepairedCorruption
    } else if output.contains("found corrupt files and successfully repaired")
        || output.contains("les a réparés")
        || output.contains("les a repares")
        || (output.contains("a réparé") && output.contains("fichier"))
        || (output.contains("a repare") && output.contains("fichier"))
    {
        ScanOutcome::Repaired
    } else {
        ScanOutcome::Unknown
    }
}

pub fn outcome_summary(outcome: ScanOutcome) -> &'static str {
    match outcome {
        ScanOutcome::Clean => "Aucune violation d’intégrité détectée.",
        ScanOutcome::Repaired => "SFC a réparé les fichiers endommagés détectés.",
        ScanOutcome::UnrepairedCorruption => {
            "SFC a trouvé des fichiers endommagés non réparés ; consultez CBS.log."
        }
        ScanOutcome::CouldNotComplete => {
            "SFC n’a pas pu terminer ; Microsoft recommande un nouvel essai en mode sans échec et la vérification de WinSxS\\Temp."
        }
        ScanOutcome::Unknown => "Résultat SFC natif à consulter dans le journal.",
    }
}

pub fn result_summary(exit_code: u32, stdout: &str, stderr: &str) -> String {
    let combined = format!("{stdout}\n{stderr}");
    let outcome = outcome_from_output(&combined);
    if outcome != ScanOutcome::Unknown {
        let summary = outcome_summary(outcome);
        return if exit_code == 0 {
            summary.to_owned()
        } else {
            format!("Échec SFC avec le code 0x{exit_code:08X} ; {summary}")
        };
    }
    if exit_code != 0 {
        return format!("Échec SFC avec le code 0x{exit_code:08X} ; consultez CBS.log.");
    }
    outcome_summary(ScanOutcome::Unknown).to_owned()
}

#[cfg(test)]
mod tests {
    use super::{ScanOutcome, outcome_from_output, progress_from_line, result_summary};

    #[test]
    fn parses_native_percentage_output() {
        assert_eq!(progress_from_line("Verification 42% complete."), Some(0.42));
    }

    #[test]
    fn parses_localized_percentage_output() {
        assert_eq!(progress_from_line("Vérification 87 % terminée."), Some(0.87));
    }

    #[test]
    fn ignores_lines_without_a_percentage() {
        assert_eq!(progress_from_line("Beginning system scan"), None);
    }

    #[test]
    fn classifies_native_sfc_results_in_english_and_french() {
        assert_eq!(
            outcome_from_output(
                "Windows Resource Protection did not find any integrity violations."
            ),
            ScanOutcome::Clean
        );
        assert_eq!(
            outcome_from_output(
                "La Protection des ressources Windows a réparé les fichiers endommagés."
            ),
            ScanOutcome::Repaired
        );
        assert_eq!(
            outcome_from_output(
                "Windows Resource Protection found corrupt files but was unable to fix some of them."
            ),
            ScanOutcome::UnrepairedCorruption
        );
        assert_eq!(
            outcome_from_output(
                "Windows Resource Protection could not perform the requested operation."
            ),
            ScanOutcome::CouldNotComplete
        );
    }

    #[test]
    fn reports_unknown_sfc_exit_codes_in_hexadecimal() {
        assert!(result_summary(5, "", "").contains("0x00000005"));
    }
}
