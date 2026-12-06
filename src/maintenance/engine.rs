use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::SystemTime,
};

use crate::{
    maintenance::{
        cleanup_catalog::{CleanupAction, CleanupCategory, CleanupItem},
        defender::{self, DefenderPlan},
        dism::{self, DismPlan},
        restore_points,
        sfc::{self, SfcPlan},
        storage::StoragePlan,
    },
    models::{
        CleanupStats, LogEntry, LogLevel, LogSource, MaintenanceEvent, MaintenanceReport,
        MaintenanceStage, ProcessResult,
    },
    windows::{
        paths, privileges,
        process::{ProcessSpec, WindowsProcessRunner},
    },
};

type PreflightPlans = (PathBuf, DismPlan, SfcPlan, DefenderPlan, StoragePlan);

pub struct MaintenanceTask {
    pub events: Receiver<MaintenanceEvent>,
    cancel_requested: Arc<AtomicBool>,
}

impl MaintenanceTask {
    pub fn request_stop(&self) {
        self.cancel_requested.store(true, Ordering::Release);
    }
}

pub struct MaintenanceEngine {
    events: Sender<MaintenanceEvent>,
    cancel_requested: Arc<AtomicBool>,
    enabled_stages: [bool; MaintenanceStage::COUNT],
    cleanup_items: Vec<CleanupItem>,
}

impl MaintenanceEngine {
    pub fn spawn(
        mut enabled_stages: [bool; MaintenanceStage::COUNT],
        cleanup_items: Vec<CleanupItem>,
    ) -> MaintenanceTask {
        for category in CleanupCategory::ALL {
            enabled_stages[category.stage().index()] = cleanup_items.iter().any(|item| {
                item.selected
                    && item.category == category
                    && matches!(
                        &item.action,
                        CleanupAction::CleanmgrHandler { key_name }
                            if crate::maintenance::cleanmgr::handler_is_automatic(key_name)
                    )
            });
        }
        if enabled_stages[MaintenanceStage::Sfc.index()] {
            enabled_stages[MaintenanceStage::DismRestoreHealth.index()] = true;
        }
        let (events, receiver) = mpsc::channel();
        let cancel_requested = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel_requested);
        let engine = Self {
            events,
            cancel_requested: worker_cancel,
            enabled_stages,
            cleanup_items: cleanup_items
                .into_iter()
                .filter(|item| {
                    item.selected
                        && matches!(
                            &item.action,
                            CleanupAction::CleanmgrHandler { key_name }
                                if crate::maintenance::cleanmgr::handler_is_automatic(key_name)
                        )
                })
                .collect(),
        };
        thread::Builder::new()
            .name("assistools-maintenance".to_owned())
            .spawn(move || engine.run())
            .expect("impossible de créer le worker Assistools");

        MaintenanceTask { events: receiver, cancel_requested }
    }

    fn run(self) {
        let started_at = SystemTime::now();
        let mut report = MaintenanceReport::empty(started_at, false);
        report.enabled_stages = self.enabled_stages;
        self.send(MaintenanceEvent::Started);
        self.log(LogLevel::Info, LogSource::Engine, "Maintenance démarrée");

        if self.cancelled() {
            self.finish(report, true);
            return;
        }

        // The preflight is an internal safety prerequisite for every run.
        let (system_directory, dism_plan, sfc_plan, defender_plan, storage_plan) =
            match self.preflight() {
                Ok(plans) => plans,
                Err(error) => {
                    self.fail(error);
                    return;
                }
            };
        if self.cancelled() {
            self.finish(report, true);
            return;
        }
        match restore_points::create_before_maintenance(&system_directory) {
            Ok(status) => {
                report.restore_point_creation_status = status.clone();
                self.log(
                    LogLevel::Success,
                    LogSource::Windows,
                    format!("Point de restauration avant maintenance : {status}"),
                );
            }
            Err(error) => {
                report.restore_point_creation_status = format!("indisponible : {error}");
                self.log(
                    LogLevel::Warning,
                    LogSource::Windows,
                    format!("Point de restauration préventif indisponible : {error}."),
                );
            }
        }
        if self.cancelled() {
            self.finish(report, true);
            return;
        }
        let mut cleanup_stats = CleanupStats::default();
        if self.cancelled() {
            report.cleanup_stats = cleanup_stats;
            self.finish(report, true);
            return;
        }

        if self.is_enabled(MaintenanceStage::SystemVerification) {
            self.stage(MaintenanceStage::SystemVerification, 0);
            self.log(
                LogLevel::Info,
                LogSource::Dism,
                format!("Journal DISM dans {}", dism_plan.log_path.display()),
            );
            self.log(
                LogLevel::Info,
                LogSource::Dism,
                "Diagnostic DISM avant réparation : ScanHealth puis CheckHealth.",
            );
            report.dism_scan_result =
                self.run_tool(&dism_plan, &dism_plan.scan_health_args, LogSource::Dism, 0);
            if self.cancelled() {
                report.cleanup_stats = cleanup_stats;
                self.finish(report, true);
                return;
            }
            report.dism_check_result =
                self.run_tool(&dism_plan, &dism_plan.check_health_args, LogSource::Dism, 0);
            if self.cancelled() {
                report.cleanup_stats = cleanup_stats;
                self.finish(report, true);
                return;
            }
            self.stage_completed(MaintenanceStage::SystemVerification);
        }
        if self.cancelled() {
            report.cleanup_stats = cleanup_stats;
            self.finish(report, true);
            return;
        }

        let mut dism_restore_result = None;
        if self.is_enabled(MaintenanceStage::DismRestoreHealth) {
            self.stage(MaintenanceStage::DismRestoreHealth, 1);
            self.log(
                LogLevel::Info,
                LogSource::Dism,
                format!("Journal DISM dans {}", dism_plan.log_path.display()),
            );
            dism_restore_result =
                self.run_tool(&dism_plan, &dism_plan.restore_health_args, LogSource::Dism, 1);
            report.dism_restore_result = dism_restore_result.clone();
            if dism_restore_result.as_ref().is_some_and(|result| result.exit_code == 0) {
                self.stage_completed(MaintenanceStage::DismRestoreHealth);
            }
        }
        if self.cancelled() {
            report.cleanup_stats = cleanup_stats;
            report.dism_restore_result = dism_restore_result;
            self.finish(report, true);
            return;
        }

        let mut sfc_result = None;
        if self.is_enabled(MaintenanceStage::Sfc) {
            if dism_restore_result.as_ref().is_some_and(|result| result.exit_code == 0) {
                self.stage(MaintenanceStage::Sfc, 2);
                self.log(
                    LogLevel::Info,
                    LogSource::Sfc,
                    format!("Détails SFC dans {}", sfc_plan.cbs_log.display()),
                );
                sfc_result = self.run_tool(&sfc_plan, &sfc_plan.arguments, LogSource::Sfc, 2);
                if let Some(result) = &sfc_result {
                    let summary =
                        sfc::result_summary(result.exit_code, &result.stdout, &result.stderr);
                    let outcome =
                        sfc::outcome_from_output(&format!("{}\n{}", result.stdout, result.stderr));
                    let level = if result.exit_code != 0 {
                        LogLevel::Error
                    } else {
                        match outcome {
                            sfc::ScanOutcome::Clean | sfc::ScanOutcome::Repaired => {
                                LogLevel::Success
                            }
                            sfc::ScanOutcome::UnrepairedCorruption
                            | sfc::ScanOutcome::CouldNotComplete => LogLevel::Warning,
                            sfc::ScanOutcome::Unknown => LogLevel::Info,
                        }
                    };
                    self.log(level, LogSource::Sfc, summary);
                }
                report.sfc_result = sfc_result.clone();
                if sfc_result.is_some() {
                    self.stage_completed(MaintenanceStage::Sfc);
                }
            } else {
                self.log(
                    LogLevel::Error,
                    LogSource::Sfc,
                    "SFC ignoré : DISM /RestoreHealth n’a pas abouti. Corrigez l’erreur DISM puis relancez la réparation ; SFC doit suivre une réparation DISM réussie.",
                );
            }
        }
        if self.cancelled() {
            report.cleanup_stats = cleanup_stats;
            report.dism_restore_result = dism_restore_result;
            report.sfc_result = sfc_result;
            self.finish(report, true);
            return;
        }

        if self.is_enabled(MaintenanceStage::Cleanmgr) {
            self.stage(MaintenanceStage::Cleanmgr, 3);
            let handlers = self
                .cleanup_items
                .iter()
                .filter_map(|item| match &item.action {
                    CleanupAction::CleanmgrHandler { key_name } => Some(key_name.clone()),
                })
                .collect::<Vec<_>>();
            let total = handlers.len().max(1);
            for (index, key_name) in handlers.iter().enumerate() {
                if self.cancelled() {
                    break;
                }
                let label = crate::maintenance::cleanmgr::handler_spec(key_name)
                    .map(|handler| handler.name)
                    .unwrap_or(key_name);
                self.log(
                    LogLevel::Info,
                    LogSource::Cleanup,
                    format!("Cleanmgr : purge de {label}"),
                );
                match crate::maintenance::cleanmgr::purge_all_handler(
                    key_name,
                    &self.cancel_requested,
                ) {
                    Ok(result) => {
                        let bytes = result.freed_bytes;
                        if bytes.is_none() {
                            report.cleanup_unmeasured += 1;
                        }
                        cleanup_stats.bytes_freed =
                            cleanup_stats.bytes_freed.saturating_add(bytes.unwrap_or(0));
                        self.send(MaintenanceEvent::Stats(cleanup_stats.clone()));
                        self.log(
                            LogLevel::Success,
                            LogSource::Cleanup,
                            bytes.map_or_else(
                                || format!("{label} : nettoyage terminé, quantité non communiquée par Windows"),
                                |bytes| format!("{label} : environ {bytes} octet(s) signalé(s) par Cleanmgr"),
                            ),
                        );
                    }
                    Err(error) => {
                        cleanup_stats.errors = cleanup_stats.errors.saturating_add(1);
                        self.log(
                            LogLevel::Warning,
                            LogSource::Cleanup,
                            format!("{label} conservé : {error}"),
                        );
                    }
                }
                self.progress(3, (index + 1) as f32 / total as f32);
            }
            self.stage_completed(MaintenanceStage::Cleanmgr);
            self.progress(3, 1.0);
        }
        if self.cancelled() {
            report.cleanup_stats = cleanup_stats;
            self.finish(report, true);
            return;
        }

        let mut defender_status = "non sélectionnée".to_owned();
        let mut defender_result = None;
        if self.is_enabled(MaintenanceStage::DefenderQuickScan) {
            self.stage(MaintenanceStage::DefenderQuickScan, 4);
            (defender_status, defender_result) = match defender::detect(&defender_plan) {
                Ok(status) if status.available && status.active => {
                    self.log(
                        LogLevel::Success,
                        LogSource::Defender,
                        "Microsoft Defender est actif : lancement de l’analyse rapide.",
                    );
                    let result = match defender::DefenderScanPlan::discover() {
                        Ok(plan) => self.run_tool(&plan, &plan.arguments, LogSource::Defender, 4),
                        Err(error) => {
                            self.log(LogLevel::Error, LogSource::Defender, error);
                            None
                        }
                    };
                    let scan_status = match &result {
                        Some(result) if defender::scan_completed(result) => {
                            self.log(
                                LogLevel::Success,
                                LogSource::Defender,
                                "Analyse rapide Microsoft Defender terminée.",
                            );
                            "analyse rapide terminée".to_owned()
                        }
                        Some(result) if result.exit_code == 2 => {
                            "analyse terminée avec une menace nécessitant une action ou une erreur : consultez Sécurité Windows".to_owned()
                        }
                        Some(result) if result.exit_code != 0 => {
                            format!("échec de l’analyse rapide (code 0x{:08X})", result.exit_code)
                        }
                        Some(_) => {
                            self.log(
                                LogLevel::Warning,
                                LogSource::Defender,
                                "Fin de l’analyse rapide non confirmée par Microsoft Defender.",
                            );
                            "fin de l’analyse rapide non confirmée".to_owned()
                        }
                        None => "analyse rapide interrompue ou impossible à lancer".to_owned(),
                    };
                    (scan_status, result)
                }
                Ok(status) => {
                    let reason = if !status.available {
                        "Windows Defender indisponible"
                    } else if !status.active {
                        "Windows Defender n'est pas actif"
                    } else if !status.security_center_available {
                        "l'état des antivirus n'est pas vérifiable"
                    } else {
                        "un autre antivirus est enregistré"
                    };
                    self.log(
                        LogLevel::Info,
                        LogSource::Defender,
                        format!(
                            "Analyse rapide ignorée : {reason}{}",
                            if status.other_antivirus.is_empty() {
                                String::new()
                            } else {
                                format!(" ({})", status.other_antivirus.join(", "))
                            }
                        ),
                    );
                    (format!("ignorée : {reason}"), None)
                }
                Err(error) => {
                    self.log(
                        LogLevel::Warning,
                        LogSource::Defender,
                        format!("Détection de Windows Defender impossible : {error}"),
                    );
                    (format!("ignorée : {error}"), None)
                }
            };
            if defender_result.as_ref().is_some_and(defender::scan_completed)
                || defender_status.starts_with("ignorée :")
            {
                self.stage_completed(MaintenanceStage::DefenderQuickScan);
            }
            self.progress(4, 1.0);
        }
        if self.cancelled() {
            report.cleanup_stats = cleanup_stats;
            report.dism_restore_result = dism_restore_result;
            report.sfc_result = sfc_result;
            report.defender_result = defender_result;
            report.defender_status = defender_status;
            self.finish(report, true);
            return;
        }

        let mut disk_optimization_result = None;
        if self.is_enabled(MaintenanceStage::OptimizeDisks) {
            self.stage(MaintenanceStage::OptimizeDisks, 5);
            self.log(
                LogLevel::Info,
                LogSource::Storage,
                "Volumes fixes détectés : Windows choisira automatiquement TRIM ou défragmentation pour chaque volume",
            );
            disk_optimization_result =
                self.run_tool(&storage_plan, &storage_plan.arguments, LogSource::Storage, 5);
            self.stage_completed(MaintenanceStage::OptimizeDisks);
            self.progress(5, 1.0);
        }
        if self.cancelled() {
            report.cleanup_stats = cleanup_stats;
            report.dism_restore_result = dism_restore_result;
            report.sfc_result = sfc_result;
            report.defender_result = defender_result;
            report.defender_status = defender_status;
            report.disk_optimization_result = disk_optimization_result;
            self.finish(report, true);
            return;
        }

        report.cleanup_stats = cleanup_stats;
        report.dism_restore_result = dism_restore_result;
        report.sfc_result = sfc_result;
        report.defender_result = defender_result;
        report.defender_status = defender_status;
        report.disk_optimization_result = disk_optimization_result;
        // This workflow cleans and repairs Windows but does not install updates.
        // None of its tools returned a structured reboot-required result.
        report.reboot_recommended = false;
        self.log(
            LogLevel::Info,
            LogSource::Engine,
            "Maintenance terminée. Le bilan DISM/SFC est disponible sur l’écran Maintenance et les journaux détaillés sont dans le journal de session.",
        );
        self.finish(report, false);
    }

    fn preflight(&self) -> Result<PreflightPlans, String> {
        match privileges::elevation_status() {
            Ok(true) => {
                self.log(LogLevel::Success, LogSource::Windows, "Privilèges administrateur : OK")
            }
            Ok(false) => {
                return Err(
                    "Assistools doit être exécuté avec un token administrateur élevé".to_owned()
                );
            }
            Err(error) => return Err(error),
        }
        let system_directory = paths::system_directory()?;
        self.log(
            LogLevel::Info,
            LogSource::Windows,
            "Préparation du nettoyage des fichiers temporaires de votre ordinateur.",
        );
        Ok((
            system_directory.clone(),
            DismPlan::from_system_directory(system_directory.clone())?,
            SfcPlan::from_system_directory(system_directory)?,
            DefenderPlan::from_system_directory(paths::system_directory()?)?,
            StoragePlan::from_system_directory(paths::system_directory()?)?,
        ))
    }

    fn run_tool<P: AsRef<str>>(
        &self,
        plan: &impl ToolPlan,
        arguments: &[P],
        source: LogSource,
        _step: u32,
    ) -> Option<ProcessResult> {
        let spec = arguments.iter().fold(ProcessSpec::new(plan.executable()), |spec, argument| {
            spec.arg(argument.as_ref())
        });
        let command_line = std::iter::once(plan.executable().display().to_string())
            .chain(arguments.iter().map(|argument| argument.as_ref().to_owned()))
            .collect::<Vec<_>>()
            .join(" ");
        if matches!(source, LogSource::Defender) {
            self.log(LogLevel::Info, source, "Lancement de l’analyse rapide Microsoft Defender.");
        } else {
            self.log(LogLevel::Info, source, format!("Lancement de {command_line}"));
        }
        let runner = WindowsProcessRunner::new();
        if matches!(source, LogSource::Dism | LogSource::Sfc | LogSource::Defender) {
            self.send(MaintenanceEvent::ProgressCleared);
        }
        match runner.run_streaming(
            &spec,
            |line| {
                let native_progress = if matches!(source, LogSource::Sfc) {
                    sfc::progress_from_line(&line)
                } else if matches!(source, LogSource::Dism) {
                    dism::progress_from_line(&line)
                } else {
                    None
                };
                if let Some(progress) = native_progress {
                    self.send(MaintenanceEvent::Progress(progress));
                }
                self.log(LogLevel::Info, source, line.as_str());
            },
            &self.cancel_requested,
        ) {
            Ok(result) => {
                if result.exit_code == 0
                    && (!matches!(source, LogSource::Defender) || defender::scan_completed(&result))
                {
                    self.log(
                        LogLevel::Success,
                        source,
                        format!("Terminé en {} s", result.duration.as_secs()),
                    );
                } else if result.exit_code != 0 {
                    self.log(
                        LogLevel::Warning,
                        source,
                        format!(
                            "Terminé avec le code 0x{:08X} après {} s",
                            result.exit_code,
                            result.duration.as_secs()
                        ),
                    );
                    if matches!(source, LogSource::Dism) {
                        let description = dism::error_description(result.exit_code)
                            .unwrap_or("consultez les journaux DISM et CBS pour la cause précise.");
                        self.log(
                            LogLevel::Error,
                            source,
                            format!(
                                "Erreur DISM 0x{:08X} : {description} Journaux : %windir%\\Logs\\DISM\\dism.log et %windir%\\Logs\\CBS\\CBS.log.",
                                result.exit_code
                            ),
                        );
                    }
                }
                Some(result)
            }
            Err(crate::windows::process::ProcessError::Cancelled) => {
                self.log(
                    LogLevel::Warning,
                    source,
                    "Processus arrêté à la demande de l'utilisateur",
                );
                None
            }
            Err(error) => {
                self.log(LogLevel::Error, source, error.to_string());
                None
            }
        }
    }

    fn stage(&self, stage: MaintenanceStage, step: u32) {
        self.send(MaintenanceEvent::StageStarted(stage));
        if step <= 2 || stage == MaintenanceStage::DefenderQuickScan {
            self.send(MaintenanceEvent::ProgressCleared);
        } else {
            self.progress(step, 0.0);
        }
        self.log(LogLevel::Info, LogSource::Engine, stage.label());
    }

    fn stage_completed(&self, stage: MaintenanceStage) {
        self.send(MaintenanceEvent::StageCompleted(stage));
    }

    fn progress(&self, step: u32, fraction: f32) {
        let selected_before = MaintenanceStage::ALL
            .iter()
            .take(step as usize)
            .filter(|stage| self.is_enabled(**stage))
            .count();
        let selected_total = self.enabled_stages.iter().filter(|enabled| **enabled).count();
        let progress = if selected_total == 0 {
            1.0
        } else {
            (selected_before as f32 + fraction.clamp(0.0, 1.0)) / selected_total as f32
        };
        self.send(MaintenanceEvent::Progress(progress.clamp(0.0, 1.0)));
    }

    fn is_enabled(&self, stage: MaintenanceStage) -> bool {
        self.enabled_stages[stage.index()]
    }

    fn finish(&self, mut report: MaintenanceReport, cancelled: bool) {
        report.cancelled = cancelled;
        report.finished_at = SystemTime::now();
        report.duration = report.finished_at.duration_since(report.started_at).unwrap_or_default();
        self.send(MaintenanceEvent::Completed(Box::new(report)));
    }

    fn fail(&self, message: String) {
        self.send(MaintenanceEvent::Error(message.clone()));
        self.send(MaintenanceEvent::Failed(message));
    }

    fn cancelled(&self) -> bool {
        self.cancel_requested.load(Ordering::Acquire)
    }

    fn log(&self, level: LogLevel, source: LogSource, message: impl Into<String>) {
        self.send(MaintenanceEvent::Log(LogEntry::new(level, source, message)));
    }

    fn send(&self, event: MaintenanceEvent) {
        let _ = self.events.send(event);
    }
}

trait ToolPlan {
    fn executable(&self) -> PathBuf;
}

impl ToolPlan for DismPlan {
    fn executable(&self) -> PathBuf {
        self.executable.clone()
    }
}

impl ToolPlan for SfcPlan {
    fn executable(&self) -> PathBuf {
        self.executable.clone()
    }
}

impl ToolPlan for DefenderPlan {
    fn executable(&self) -> PathBuf {
        self.executable.clone()
    }
}

impl ToolPlan for defender::DefenderScanPlan {
    fn executable(&self) -> PathBuf {
        self.executable.clone()
    }
}

impl ToolPlan for StoragePlan {
    fn executable(&self) -> PathBuf {
        self.executable.clone()
    }
}

#[cfg(all(test, windows))]
mod native_stream_tests {
    use super::*;

    struct FakePlan(PathBuf);
    impl ToolPlan for FakePlan {
        fn executable(&self) -> PathBuf {
            self.0.clone()
        }
    }

    #[test]
    fn maintenance_forwards_native_progress_and_errors_without_estimates() {
        let (sender, events) = mpsc::channel();
        let engine = MaintenanceEngine {
            events: sender,
            cancel_requested: Arc::new(AtomicBool::new(false)),
            enabled_stages: [true; MaintenanceStage::COUNT],
            cleanup_items: Vec::new(),
        };
        let plan = FakePlan(
            PathBuf::from(std::env::var_os("SystemRoot").unwrap())
                .join("System32/WindowsPowerShell/v1.0/powershell.exe"),
        );
        for (source, text) in
            [(LogSource::Dism, "[===42.0%===]"), (LogSource::Sfc, "Verification 37% complete")]
        {
            let script = format!(
                "[Console]::Out.Write('{text}`r'); [Console]::Error.WriteLine('erreur native'); exit 5"
            );
            let result =
                engine.run_tool(&plan, &["-NoProfile", "-Command", &script], source, 1).unwrap();
            assert_eq!(result.exit_code, 5);
            assert!(result.stderr.contains("erreur native"));
        }
        let events: Vec<_> = events.try_iter().collect();
        assert!(events.iter().any(|event| matches!(event, MaintenanceEvent::Progress(value) if (*value - 0.42).abs() < 0.001)));
        assert!(events.iter().any(|event| matches!(event, MaintenanceEvent::Progress(value) if (*value - 0.37).abs() < 0.001)));
        assert!(events.iter().any(|event| matches!(event, MaintenanceEvent::Log(entry) if entry.message.contains("[===42.0%===]"))));
        assert!(events.iter().any(|event| matches!(event, MaintenanceEvent::Log(entry) if entry.message.contains("erreur native"))));
    }

    #[test]
    fn maintenance_reports_real_unelevated_windows_tool_errors() {
        if crate::windows::privileges::elevation_status().expect("statut administrateur") {
            return;
        }
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        for (exe, arguments, source) in [
            ("dism.exe", vec!["/Online", "/Cleanup-Image", "/CheckHealth"], LogSource::Dism),
            ("sfc.exe", vec!["/verifyonly"], LogSource::Sfc),
        ] {
            let plan = FakePlan(system.join(exe));
            let direct = std::process::Command::new(&plan.0).args(&arguments).output().unwrap();
            let (sender, events) = mpsc::channel();
            let engine = MaintenanceEngine {
                events: sender,
                cancel_requested: Arc::new(AtomicBool::new(false)),
                enabled_stages: [true; MaintenanceStage::COUNT],
                cleanup_items: Vec::new(),
            };
            let result = engine.run_tool(&plan, &arguments, source, 0).unwrap();
            assert_ne!(result.exit_code, 0, "{exe} doit refuser sans privilèges");
            assert_eq!(result.exit_code, direct.status.code().unwrap() as u32);
            assert!(!result.stdout.is_empty() || !result.stderr.is_empty());
            let messages: Vec<_> = events
                .try_iter()
                .filter_map(|event| match event {
                    MaintenanceEvent::Log(entry) => Some(entry.message),
                    _ => None,
                })
                .collect();
            assert!(
                messages
                    .iter()
                    .any(|message| message.contains(&format!("0x{:08X}", result.exit_code)))
            );
            assert!(
                result
                    .stdout
                    .lines()
                    .chain(result.stderr.lines())
                    .filter(|line| !line.is_empty())
                    .all(|line| messages.iter().any(|message| message.contains(line)))
            );
        }
    }
}
