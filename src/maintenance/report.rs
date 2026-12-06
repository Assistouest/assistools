use crate::maintenance::{dism, sfc};
use crate::{
    logging::format_timestamp,
    models::{MaintenanceReport, MaintenanceStage},
};

#[derive(Debug)]
pub struct SummaryRow {
    pub label: String,
    pub value: String,
    pub attention: bool,
}

fn row(label: impl Into<String>, value: impl Into<String>, attention: bool) -> SummaryRow {
    SummaryRow { label: label.into(), value: value.into(), attention }
}

pub fn concise_report(
    report: &MaintenanceReport,
    browsers: Option<&crate::maintenance::cleanup_page::CleanupRunReport>,
) -> Vec<SummaryRow> {
    let mut lines = Vec::new();
    let enabled = |stage: MaintenanceStage| report.enabled_stages[stage.index()];
    if enabled(MaintenanceStage::Cleanmgr) {
        let incomplete = report.cleanup_stats.errors > 0;
        lines.push(row(
            "Nettoyage Windows",
            if incomplete { "Incomplet · voir le journal" } else { "Terminé" },
            incomplete,
        ));
    }
    if let Some(browsers) = browsers {
        let incomplete = browsers.operations_failed > 0
            || browsers.operations_partial > 0
            || !browsers.issues.is_empty();
        for (browser, bytes) in &browsers.browser_bytes {
            let value = if *bytes > 0 {
                format!("{} de fichiers supprimés", format_size(*bytes))
            } else if incomplete {
                "À vérifier dans le journal".to_owned()
            } else {
                "Aucun fichier supprimé".to_owned()
            };
            lines.push(row(browser, value, incomplete));
        }
        if incomplete {
            lines.push(row("Navigateurs", "Nettoyage incomplet · voir le journal", true));
        }
    }
    if enabled(MaintenanceStage::SystemVerification) {
        let ok = [report.dism_scan_result.as_ref(), report.dism_check_result.as_ref()]
            .iter()
            .all(|result| result.is_some_and(|r| r.exit_code == 0));
        lines.push(row(
            "Diagnostic Windows",
            if ok { "Terminé" } else { "À vérifier dans le journal" },
            !ok,
        ));
    }
    if enabled(MaintenanceStage::DismRestoreHealth) {
        let ok = report.dism_restore_result.as_ref().is_some_and(|r| r.exit_code == 0);
        lines.push(row(
            "Réparation Windows",
            if ok { "Terminée" } else { "À vérifier dans le journal" },
            !ok,
        ));
    }
    if enabled(MaintenanceStage::Sfc) {
        let status = match report.sfc_result.as_ref() {
            Some(r) if r.exit_code != 0 => ("Échec · voir le journal", true),
            Some(r) => match sfc::outcome_from_output(&format!("{}\n{}", r.stdout, r.stderr)) {
                sfc::ScanOutcome::Clean => ("Aucune anomalie détectée", false),
                sfc::ScanOutcome::Repaired => ("Fichiers réparés", false),
                sfc::ScanOutcome::UnrepairedCorruption => {
                    ("Fichiers non réparés · voir le journal", true)
                }
                sfc::ScanOutcome::CouldNotComplete => {
                    ("Analyse incomplète · voir le journal", true)
                }
                sfc::ScanOutcome::Unknown => ("Résultat à vérifier dans le journal", true),
            },
            None => ("Non exécuté ou résultat indisponible", true),
        };
        lines.push(row("Fichiers système", status.0, status.1));
    }
    if enabled(MaintenanceStage::DefenderQuickScan) {
        let (status, attention) = if report.defender_status == "analyse rapide terminée" {
            ("Analyse rapide terminée", false)
        } else if report.defender_status.starts_with("ignorée :") {
            ("Analyse ignorée · voir le journal", true)
        } else {
            ("Analyse à vérifier dans le journal", true)
        };
        lines.push(row("Microsoft Defender", status, attention));
    }
    if enabled(MaintenanceStage::OptimizeDisks) {
        let ok = report.disk_optimization_result.as_ref().is_some_and(|r| {
            r.exit_code == 0
                && r.stdout.contains("ASSISTOOLS_STORAGE|DONE|")
                && !r.stdout.contains("ASSISTOOLS_STORAGE|FAILED|")
                && !r.stderr.contains("ASSISTOOLS_STORAGE|FAILED|")
        });
        lines.push(row(
            "Lecteurs",
            if ok { "Optimisation terminée" } else { "À vérifier dans le journal" },
            !ok,
        ));
    }
    let restore = &report.restore_point_creation_status;
    if restore.starts_with("créé (") {
        lines.push(row("Point de restauration", "Créé", false));
    } else if restore.starts_with("point récent réutilisé") {
        lines.push(row("Point de restauration", "Point récent réutilisé", false));
    } else if restore != "non évalué" {
        lines.push(row("Point de restauration", "Indisponible · voir le journal", true));
    }
    lines
}

fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} o");
    }
    let mut value = bytes as f64;
    let mut unit = "o";
    for next in ["Ko", "Mo", "Go", "To"] {
        if value < 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = next;
    }
    format!("{value:.1} {unit}").replace('.', ",")
}

#[allow(dead_code)]
pub fn format_report(report: &MaintenanceReport) -> String {
    let status = if report.cancelled {
        "Maintenance arrêtée"
    } else if has_health_errors(report) {
        "Maintenance terminée avec des erreurs"
    } else {
        "Maintenance terminée"
    };
    format!(
        "{status}\n\nNettoyage Cleanmgr : environ {} octet(s) récupérable(s)\nPoint de restauration avant maintenance : {}\nDISM ScanHealth : {}\nDISM CheckHealth : {}\nDISM RestoreHealth : {}\nSFC : {}\nWindows Defender : {} ({})\nOptimisation des disques : {}\nRedémarrage recommandé : {}\nDurée : {}\nDémarrée : {}\nTerminée : {}",
        report.cleanup_stats.bytes_freed,
        report.restore_point_creation_status,
        format_dism_result(report.dism_scan_result.as_ref()),
        format_dism_result(report.dism_check_result.as_ref()),
        format_dism_result(report.dism_restore_result.as_ref()),
        format_sfc_result(report.sfc_result.as_ref()),
        format_process_result(report.defender_result.as_ref()),
        report.defender_status,
        format_process_result(report.disk_optimization_result.as_ref()),
        if report.reboot_recommended { "oui" } else { "non" },
        format_duration(report.duration),
        format_timestamp(report.started_at),
        format_timestamp(report.finished_at),
    )
}

pub fn has_health_errors(report: &MaintenanceReport) -> bool {
    [
        report.dism_scan_result.as_ref(),
        report.dism_check_result.as_ref(),
        report.dism_restore_result.as_ref(),
    ]
    .into_iter()
    .flatten()
    .any(|result| result.exit_code != 0)
        || report.cleanup_stats.errors > 0
        || report.sfc_result.as_ref().is_some_and(|result| {
            result.exit_code != 0
                || matches!(
                    sfc::outcome_from_output(&format!("{}\n{}", result.stdout, result.stderr)),
                    sfc::ScanOutcome::UnrepairedCorruption | sfc::ScanOutcome::CouldNotComplete
                )
        })
}

fn format_dism_result(result: Option<&crate::models::ProcessResult>) -> String {
    match result {
        Some(result) if result.exit_code == 0 => "OK".to_owned(),
        Some(result) => format!(
            "Échec 0x{:08X} : {} Journaux : %windir%\\Logs\\DISM\\dism.log et %windir%\\Logs\\CBS\\CBS.log",
            result.exit_code,
            dism::error_description(result.exit_code)
                .unwrap_or("consultez les journaux DISM et CBS pour la cause précise.")
        ),
        None => "non exécuté".to_owned(),
    }
}

fn format_process_result(result: Option<&crate::models::ProcessResult>) -> String {
    match result {
        Some(result) if result.exit_code == 0 => "OK".to_owned(),
        Some(result) => format!("code 0x{:08X}", result.exit_code),
        None => "non exécuté".to_owned(),
    }
}

fn format_sfc_result(result: Option<&crate::models::ProcessResult>) -> String {
    match result {
        Some(result) => {
            let summary = sfc::result_summary(result.exit_code, &result.stdout, &result.stderr);
            let outcome =
                sfc::outcome_from_output(&format!("{}\n{}", result.stdout, result.stderr));
            if result.exit_code != 0
                || matches!(
                    outcome,
                    sfc::ScanOutcome::UnrepairedCorruption | sfc::ScanOutcome::CouldNotComplete
                )
            {
                format!("{summary} Journal : %windir%\\Logs\\CBS\\CBS.log")
            } else {
                summary
            }
        }
        None => "non exécuté".to_owned(),
    }
}

fn format_duration(duration: std::time::Duration) -> String {
    let seconds = duration.as_secs();
    format!("{} min {:02} s", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::{concise_report, format_dism_result};
    use crate::{
        maintenance::cleanup_page::CleanupRunReport,
        models::{MaintenanceReport, MaintenanceStage, ProcessResult},
    };
    use std::time::{Duration, SystemTime};

    #[test]
    fn summary_only_reports_confirmed_outcomes() {
        let mut report = MaintenanceReport::empty(SystemTime::now(), false);
        report.enabled_stages[MaintenanceStage::Cleanmgr.index()] = true;
        report.enabled_stages[MaintenanceStage::Sfc.index()] = true;
        report.enabled_stages[MaintenanceStage::OptimizeDisks.index()] = true;
        report.cleanup_stats.bytes_freed = 1024 * 1024;
        report.cleanup_unmeasured = 1;
        report.disk_optimization_result = Some(ProcessResult {
            exit_code: 0,
            stdout: String::new(),
            stderr: String::new(),
            duration: Duration::ZERO,
        });
        let mut browsers = CleanupRunReport::default();
        browsers.browser_bytes.insert("Brave".to_owned(), 2 * 1024 * 1024);
        browsers.browser_bytes.insert("Chrome".to_owned(), 0);
        browsers.operations_partial = 1;
        let rows = concise_report(&report, Some(&browsers));
        let find = |name: &str| rows.iter().find(|row| row.label == name).unwrap();
        assert_eq!(find("Nettoyage Windows").value, "Terminé");
        assert_eq!(find("Brave").value, "2,0 Mo de fichiers supprimés");
        assert!(find("Chrome").attention);
        assert!(find("Navigateurs").attention);
        assert!(find("Fichiers système").attention);
        assert!(find("Lecteurs").attention);
        assert!(!rows.iter().any(|row| row.label == "Microsoft Defender"));
        browsers.operations_partial = 0;
        let rows = concise_report(&report, Some(&browsers));
        assert_eq!(
            rows.iter().find(|row| row.label == "Chrome").unwrap().value,
            "Aucun fichier supprimé"
        );
    }

    #[test]
    fn identifies_missing_dism_repair_source() {
        let result = ProcessResult {
            exit_code: 0x800F_081F,
            stdout: String::new(),
            stderr: String::new(),
            duration: Duration::ZERO,
        };

        let summary = format_dism_result(Some(&result));

        assert!(summary.contains("0x800F081F"));
        assert!(summary.contains("fichiers source"));
    }
}
