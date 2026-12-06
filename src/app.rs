use std::{
    collections::{HashSet, VecDeque},
    path::PathBuf,
    time::{Duration, SystemTime},
};

use eframe::egui;

use crate::{
    logging::SessionLogger,
    maintenance::{
        MaintenanceEngine,
        cleanup_catalog::{
            CleanupAction, CleanupAnalysisEvent, CleanupAnalysisTask, CleanupCategory, CleanupItem,
        },
        cleanup_page::{
            CleanupCatalog, CleanupPageAction, CleanupPageEvent, CleanupPageTask, CleanupRunReport,
        },
        debloat::{
            APP_CATALOG, DebloatAction, DebloatConfirmation, DebloatEvent, DebloatTask,
            InstalledDebloatApp,
        },
        update_model::UpdateItem,
        update_task::{UpdateEvent, UpdateTask},
    },
    models::{
        AppState, CleanupStats, LogEntry, LogLevel, LogSource, MaintenanceEvent, MaintenanceReport,
        MaintenanceStage,
    },
    ui::{self, logs, maintenance, navigation},
    windows::hardware::HardwareSnapshot,
};

pub struct AssistoolsApp {
    sidebar_logo: egui::TextureHandle,
    computer_name: String,
    state: AppState,
    progress: Option<f32>,
    current_message: String,
    entries: VecDeque<LogEntry>,
    task: Option<crate::maintenance::MaintenanceTask>,
    cleanup_analysis_task: Option<CleanupAnalysisTask>,
    cleanup_items: Vec<CleanupItem>,
    cleanup_analysis_complete: bool,
    cleanup_analysis_status: String,
    cleanup_analysis_error: Option<String>,
    cleanup_analysis_warnings: Vec<String>,
    cleanup_refresh_pending: bool,
    cleanup_page_catalog: CleanupCatalog,
    cleanup_page_task: Option<CleanupPageTask>,
    cleanup_page_task_is_analysis: bool,
    cleanup_page_status: String,
    cleanup_page_error: Option<String>,
    cleanup_page_report: Option<CleanupRunReport>,
    cleanup_page_confirmation_open: bool,
    cleanup_page_refresh_pending: bool,
    dashboard_maintenance_start_pending: bool,
    dashboard_browser_after_maintenance: bool,
    dashboard_browser_cleanup_running: bool,
    dashboard_browser_confirmation_granted: bool,
    dashboard_restart_prompt_after_browser: bool,
    debloat_packages: Vec<InstalledDebloatApp>,
    debloat_inventory_loaded: bool,
    debloat_scan_pending: bool,
    debloat_scan_running: bool,
    debloat_selected: HashSet<String>,
    debloat_search: String,
    debloat_task: Option<DebloatTask>,
    debloat_status: String,
    debloat_error: Option<String>,
    debloat_confirmation: Option<DebloatConfirmation>,
    logger: Option<SessionLogger>,
    last_report: Option<MaintenanceReport>,
    startup_error: Option<String>,
    auto_scroll: bool,
    current_stage: Option<MaintenanceStage>,
    completed_stages: Vec<MaintenanceStage>,
    enabled_stages: [bool; MaintenanceStage::COUNT],
    live_stats: CleanupStats,
    started_at: Option<SystemTime>,
    elapsed: Duration,
    page: navigation::Page,
    backup_page: ui::backup::BackupPage,
    restart_prompt: bool,
    restart_prompt_for_updates: bool,
    hardware: HardwareSnapshot,
    hardware_rx: std::sync::mpsc::Receiver<HardwareSnapshot>,
    disk_usage_roots: Vec<PathBuf>,
    disk_usage_selected_root: Option<PathBuf>,
    disk_usage_space: Option<(u64, u64)>,
    disk_usage_space_rx: Option<std::sync::mpsc::Receiver<(PathBuf, Option<(u64, u64)>)>>,
    disk_usage_task: Option<crate::windows::disk_usage::DiskUsageTask>,
    disk_usage_watch_task: Option<crate::windows::disk_usage::DiskUsageWatchTask>,
    disk_usage: Option<crate::windows::disk_usage::DiskUsage>,
    disk_usage_progress: crate::windows::disk_usage::ScanProgress,
    disk_usage_selected_directory: usize,
    disk_usage_error: Option<String>,
    disk_usage_open_error: Option<String>,
    disk_usage_watch_status: String,
    disk_usage_pending_deletes: HashSet<u64>,
    disk_usage_rescan_requested: bool,
    update_items: Vec<UpdateItem>,
    updates_task: Option<UpdateTask>,
    updates_selected: HashSet<String>,
    updates_search: String,
    updates_status: String,
    updates_result: String,
    updates_operation: String,
    updates_is_upgrading: bool,
    updates_last_checked: Option<SystemTime>,
}

impl AssistoolsApp {
    pub fn new(
        creation_context: &eframe::CreationContext<'_>,
        elevation: Result<bool, String>,
    ) -> Self {
        let logger = SessionLogger::new().ok();
        let logo = eframe::icon_data::from_png_bytes(include_bytes!("../assets/app.png"))
            .expect("l'icône Assistools est invalide");
        let sidebar_logo = creation_context.egui_ctx.load_texture(
            "assistools-sidebar-logo",
            egui::ColorImage::from_rgba_unmultiplied(
                [logo.width as usize, logo.height as usize],
                &logo.rgba,
            ),
            egui::TextureOptions::LINEAR,
        );
        let computer_name = std::env::var("COMPUTERNAME")
            .ok()
            .filter(|name| !name.trim().is_empty())
            .or_else(|| std::env::var("HOSTNAME").ok())
            .unwrap_or_else(|| "Ordinateur".to_owned());
        let hardware_rx = crate::windows::hardware::spawn_collector();
        let mut app = Self {
            sidebar_logo,
            computer_name,
            state: AppState::Idle,
            progress: None,
            current_message: "Prêt".to_owned(),
            entries: VecDeque::new(),
            task: None,
            cleanup_analysis_task: None,
            cleanup_items: Vec::new(),
            cleanup_analysis_complete: false,
            cleanup_analysis_status: String::new(),
            cleanup_analysis_error: None,
            cleanup_analysis_warnings: Vec::new(),
            cleanup_refresh_pending: false,
            cleanup_page_catalog: CleanupCatalog::default(),
            cleanup_page_task: None,
            cleanup_page_task_is_analysis: false,
            cleanup_page_status: String::new(),
            cleanup_page_error: None,
            cleanup_page_report: None,
            cleanup_page_confirmation_open: false,
            cleanup_page_refresh_pending: false,
            dashboard_maintenance_start_pending: false,
            dashboard_browser_after_maintenance: false,
            dashboard_browser_cleanup_running: false,
            dashboard_browser_confirmation_granted: false,
            dashboard_restart_prompt_after_browser: false,
            debloat_packages: Vec::new(),
            debloat_inventory_loaded: false,
            debloat_scan_pending: false,
            debloat_scan_running: false,
            debloat_selected: HashSet::new(),
            debloat_search: String::new(),
            debloat_task: None,
            debloat_status: String::new(),
            debloat_error: None,
            debloat_confirmation: None,
            logger,
            last_report: None,
            startup_error: None,
            auto_scroll: true,
            current_stage: None,
            completed_stages: Vec::new(),
            enabled_stages: MaintenanceStage::default_enabled(),
            live_stats: CleanupStats::default(),
            started_at: None,
            elapsed: Duration::ZERO,
            page: navigation::Page::Maintenance,
            backup_page: ui::backup::BackupPage::new(),
            restart_prompt: false,
            restart_prompt_for_updates: false,
            hardware: HardwareSnapshot::default(),
            hardware_rx,
            disk_usage_roots: Vec::new(),
            disk_usage_selected_root: None,
            disk_usage_space: None,
            disk_usage_space_rx: None,
            disk_usage_task: None,
            disk_usage_watch_task: None,
            disk_usage: None,
            disk_usage_progress: crate::windows::disk_usage::ScanProgress::default(),
            disk_usage_selected_directory: 0,
            disk_usage_error: None,
            disk_usage_open_error: None,
            disk_usage_watch_status: String::new(),
            disk_usage_pending_deletes: HashSet::new(),
            disk_usage_rescan_requested: false,
            update_items: Vec::new(),
            updates_task: None,
            updates_selected: HashSet::new(),
            updates_search: String::new(),
            updates_status: String::new(),
            updates_result: String::new(),
            updates_operation: String::new(),
            updates_is_upgrading: false,
            updates_last_checked: None,
        };
        ui::theme::apply(&creation_context.egui_ctx);
        creation_context.egui_ctx.add_plugin(ui::widgets::SelectionMemory::default());
        creation_context.egui_ctx.add_plugin(ui::widgets::BrowserLinks);

        match elevation {
            Ok(true) => app.push_log(LogEntry::new(
                LogLevel::Success,
                LogSource::Windows,
                "Privilèges administrateur : OK",
            )),
            Ok(false) => {
                let message = "Assistools n'a pas obtenu un token administrateur élevé".to_owned();
                app.startup_error = Some(message.clone());
                app.push_log(LogEntry::new(LogLevel::Error, LogSource::Windows, message));
                app.state = AppState::Failed;
            }
            Err(error) => {
                app.startup_error = Some(error.clone());
                app.push_log(LogEntry::new(LogLevel::Error, LogSource::Windows, error));
                app.state = AppState::Failed;
            }
        }
        app.push_log(LogEntry::new(LogLevel::Info, LogSource::App, "Prêt"));
        if app.startup_error.is_none() {
            app.start_cleanup_analysis();
            app.start_cleanup_page_discovery();
        }
        app
    }

    fn push_log(&mut self, entry: LogEntry) {
        if let Some(logger) = &self.logger {
            let _ = logger.append(&entry);
        }
        self.entries.push_back(entry);
    }

    fn start_maintenance(&mut self, browser_run_confirmed: bool) {
        if self.backup_page.is_running() {
            return;
        }
        let browser_selected = self.cleanup_page_catalog.selected_browser_rule_count() > 0;
        if browser_selected {
            if !browser_run_confirmed {
                self.cleanup_page_confirmation_open = true;
                return;
            }
            self.dashboard_browser_confirmation_granted = true;
            if !self.cleanup_page_catalog.analysis_complete {
                self.dashboard_maintenance_start_pending = true;
                self.cleanup_page_status =
                    "Analyse des options navigateur sélectionnées…".to_owned();
                self.current_message = self.cleanup_page_status.clone();
                self.started_at = Some(SystemTime::now());
                self.elapsed = Duration::ZERO;
                self.progress = Some(0.0);
                self.start_cleanup_page_analysis();
                return;
            }
        }

        let has_maintenance_steps = self.enabled_stages.iter().any(|enabled| *enabled);
        if browser_selected && !has_maintenance_steps {
            self.dashboard_browser_after_maintenance = false;
            self.dashboard_restart_prompt_after_browser = false;
            self.start_dashboard_browser_cleanup(self.dashboard_browser_confirmation_granted);
            return;
        }

        self.dashboard_browser_after_maintenance = browser_selected;
        self.launch_maintenance(self.enabled_stages);
    }

    fn start_dashboard_browser_cleanup(&mut self, confirmed_sensitive: bool) {
        if self.cleanup_page_task.is_some()
            || !self.cleanup_page_catalog.analysis_complete
            || self.cleanup_page_catalog.selected_browser_rule_count() == 0
        {
            return;
        }
        self.cleanup_page_error = None;
        self.cleanup_page_report = None;
        self.cleanup_page_status = "Nettoyage des navigateurs sélectionnés…".to_owned();
        self.cleanup_page_task_is_analysis = false;
        self.dashboard_browser_cleanup_running = true;
        self.state = AppState::Cleaning;
        self.progress = Some(0.0);
        self.current_stage = None;
        self.current_message = self.cleanup_page_status.clone();
        self.started_at = Some(SystemTime::now());
        self.elapsed = Duration::ZERO;
        self.restart_prompt = false;
        self.cleanup_page_task =
            Some(self.cleanup_page_catalog.spawn_browser_run(confirmed_sensitive));
    }

    fn start_page_cleanup(&mut self, confirmed_sensitive: bool) {
        if self.backup_page.is_running()
            || self.cleanup_page_task.is_some()
            || self.task.is_some()
            || self.updates_task.is_some()
            || self.debloat_task.is_some()
            || self.cleanup_analysis_task.is_some()
            || !self.cleanup_analysis_complete
            || !self.cleanup_page_catalog.analysis_complete
            || self.startup_error.is_some()
            || self.cleanup_page_catalog.selected_rule_count() == 0
        {
            return;
        }
        self.cleanup_page_error = None;
        self.cleanup_page_report = None;
        self.cleanup_page_status = "Nettoyage des opérations sélectionnées…".to_owned();
        self.cleanup_page_task_is_analysis = false;
        self.cleanup_page_task = Some(self.cleanup_page_catalog.spawn_run(confirmed_sensitive));
    }

    fn launch_maintenance(&mut self, enabled_stages: [bool; MaintenanceStage::COUNT]) {
        if self.task.is_some()
            || self.updates_task.is_some()
            || self.debloat_task.is_some()
            || self.cleanup_page_task.is_some()
            || self.cleanup_analysis_task.is_some()
            || !self.cleanup_analysis_complete
            || self.state.is_running()
            || self.startup_error.is_some()
            || !enabled_stages.iter().any(|enabled| *enabled)
        {
            return;
        }
        self.last_report = None;
        self.cleanup_page_report = None;
        self.restart_prompt = false;
        self.restart_prompt_for_updates = false;
        self.progress = None;
        self.current_stage = None;
        self.completed_stages.clear();
        self.live_stats = CleanupStats::default();
        self.started_at = Some(SystemTime::now());
        self.elapsed = Duration::ZERO;
        self.current_message = "Préparation…".to_owned();
        self.state = AppState::Analyzing;
        self.task = Some(MaintenanceEngine::spawn(enabled_stages, self.cleanup_items.clone()));
    }

    fn start_cleanup_analysis(&mut self) {
        if self.cleanup_analysis_task.is_some() || self.execution_running() {
            return;
        }
        self.cleanup_analysis_error = None;
        self.cleanup_analysis_status =
            "Inventaire et analyse des éléments de nettoyage…".to_owned();
        if self.state == AppState::Idle {
            self.current_message = "Analyse préalable du nettoyage…".to_owned();
        }
        self.cleanup_analysis_task = Some(CleanupAnalysisTask::spawn());
    }

    fn start_cleanup_page_analysis(&mut self) {
        if self.cleanup_page_task.is_some()
            || self.task.is_some()
            || self.updates_task.is_some()
            || self.debloat_task.is_some()
        {
            return;
        }
        self.cleanup_page_error = None;
        self.cleanup_page_status = "Analyse non destructive des éléments sélectionnés…".to_owned();
        self.cleanup_page_catalog.analysis_progress = 0.0;
        self.cleanup_page_task_is_analysis = true;
        self.cleanup_page_task = Some(self.cleanup_page_catalog.spawn_analysis());
    }

    fn start_cleanup_page_discovery(&mut self) {
        if self.cleanup_page_task.is_some()
            || self.task.is_some()
            || self.updates_task.is_some()
            || self.debloat_task.is_some()
        {
            return;
        }
        self.cleanup_page_status = "Détection des règles de nettoyage…".to_owned();
        self.cleanup_page_task_is_analysis = true;
        self.cleanup_page_task = Some(CleanupCatalog::spawn_discovery());
    }

    fn poll_cleanup_page(&mut self, ctx: &egui::Context) {
        let mut events = Vec::new();
        if let Some(task) = &self.cleanup_page_task {
            while let Ok(event) = task.events.try_recv() {
                events.push(event);
            }
        }
        for event in events {
            match event {
                CleanupPageEvent::Progress { fraction, message } => {
                    self.cleanup_page_catalog.analysis_progress = fraction;
                    self.cleanup_page_status = message;
                    if self.dashboard_maintenance_start_pending {
                        self.progress = Some(fraction.clamp(0.0, 1.0));
                        self.current_message = self.cleanup_page_status.clone();
                    }
                }
                CleanupPageEvent::AnalysisFinished(catalog) => {
                    let warning_count = catalog.warnings.len();
                    let analysis_cancelled = catalog.analysis_message == "Analyse annulée";
                    let detailed_analysis_complete =
                        catalog.analysis_complete && !analysis_cancelled;
                    self.cleanup_page_catalog = catalog;
                    self.cleanup_page_catalog.analysis_complete = detailed_analysis_complete;
                    self.cleanup_page_status = if !detailed_analysis_complete {
                        if analysis_cancelled {
                            "Analyse annulée".to_owned()
                        } else if warning_count == 0 {
                            "Règles détectées · lancez Analyser pour mesurer les éléments"
                                .to_owned()
                        } else {
                            format!("Règles détectées · {warning_count} avertissement(s)")
                        }
                    } else if warning_count == 0 {
                        String::new()
                    } else {
                        format!("{warning_count} avertissement(s)")
                    };
                    self.cleanup_page_error = None;
                    self.cleanup_page_task = None;
                    self.cleanup_page_task_is_analysis = false;
                    self.sync_page_selection_to_dashboard();
                    if warning_count > 0 {
                        self.push_log(LogEntry::new(
                            LogLevel::Warning,
                            LogSource::Cleanup,
                            format!("Analyse détaillée : {warning_count} avertissement(s)"),
                        ));
                    }
                    if self.dashboard_maintenance_start_pending {
                        self.dashboard_maintenance_start_pending = false;
                        self.start_maintenance(self.dashboard_browser_confirmation_granted);
                    }
                }
                CleanupPageEvent::RunProgress { fraction, message } => {
                    self.cleanup_page_catalog.analysis_progress = fraction;
                    self.cleanup_page_status = message;
                    if self.dashboard_browser_cleanup_running {
                        self.progress = Some(fraction.clamp(0.0, 1.0));
                        self.current_message = self.cleanup_page_status.clone();
                    }
                }
                CleanupPageEvent::RunFinished(report) => {
                    let dashboard_browser_run = self.dashboard_browser_cleanup_running;
                    self.cleanup_page_status = if report.cancelled {
                        "Nettoyage interrompu proprement"
                    } else {
                        "Nettoyage terminé"
                    }
                    .to_owned();
                    self.cleanup_page_report = Some(report.clone());
                    self.cleanup_page_task = None;
                    self.cleanup_page_task_is_analysis = false;
                    self.cleanup_page_refresh_pending = true;
                    self.cleanup_refresh_pending = true;
                    if dashboard_browser_run {
                        self.dashboard_browser_cleanup_running = false;
                        self.state =
                            if report.cancelled { AppState::Idle } else { AppState::Completed };
                        self.current_stage = None;
                        self.progress = None;
                        self.current_message = if report.cancelled {
                            "Nettoyage des navigateurs interrompu".to_owned()
                        } else {
                            "Nettoyage des navigateurs terminé".to_owned()
                        };
                        self.elapsed = self
                            .started_at
                            .and_then(|started| started.elapsed().ok())
                            .unwrap_or(self.elapsed);
                        self.started_at = None;
                        if self.dashboard_restart_prompt_after_browser && !report.cancelled {
                            self.restart_prompt = true;
                        }
                        self.dashboard_restart_prompt_after_browser = false;
                        self.dashboard_browser_confirmation_granted = false;
                    }
                    self.push_log(LogEntry::new(
                        if !report.issues.is_empty() || report.operations_failed > 0 || report.operations_partial > 0 { LogLevel::Warning } else { LogLevel::Success },
                        LogSource::Cleanup,
                        format!("Nettoyage détaillé terminé : environ {} octet(s) récupéré(s); gain physique non mesuré.",
                            report.bytes_logical_deleted),
                    ));
                    for issue in &report.issues {
                        self.push_log(LogEntry::new(LogLevel::Warning, LogSource::Cleanup, issue));
                    }
                    for message in &report.messages {
                        self.push_log(LogEntry::new(LogLevel::Info, LogSource::Cleanup, message));
                    }
                }
                CleanupPageEvent::Failed(error) => {
                    self.cleanup_page_error = Some(error.clone());
                    self.cleanup_page_status = "Analyse du nettoyage impossible".to_owned();
                    self.cleanup_page_task = None;
                    self.cleanup_page_task_is_analysis = false;
                    if self.dashboard_maintenance_start_pending {
                        self.dashboard_maintenance_start_pending = false;
                        self.dashboard_browser_confirmation_granted = false;
                        self.progress = None;
                        self.started_at = None;
                        self.current_message = "Analyse des navigateurs impossible".to_owned();
                    }
                    if self.dashboard_browser_cleanup_running {
                        self.dashboard_browser_cleanup_running = false;
                        self.state = AppState::Failed;
                        self.current_stage = None;
                        self.progress = None;
                        self.current_message = "Nettoyage des navigateurs impossible".to_owned();
                        self.dashboard_restart_prompt_after_browser = false;
                        self.dashboard_browser_confirmation_granted = false;
                    }
                    self.push_log(LogEntry::new(
                        LogLevel::Warning,
                        LogSource::Cleanup,
                        format!("Analyse détaillée impossible : {error}"),
                    ));
                }
            }
        }
        if self.cleanup_page_refresh_pending && self.cleanup_page_task.is_none() {
            self.cleanup_page_refresh_pending = false;
            self.start_cleanup_page_discovery();
        }
        if self.cleanup_page_task.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn sync_page_selection_to_dashboard(&mut self) {
        synchronize_cleanup_selection(
            &self.cleanup_page_catalog,
            &mut self.cleanup_items,
            &mut self.enabled_stages,
        );
    }

    fn poll_cleanup_analysis(&mut self, ctx: &egui::Context) {
        let mut events = Vec::new();
        if let Some(task) = &self.cleanup_analysis_task {
            while let Ok(event) = task.events.try_recv() {
                events.push(event);
            }
        }
        for event in events {
            match event {
                CleanupAnalysisEvent::Completed(mut analysis) => {
                    let previous = self
                        .cleanup_items
                        .iter()
                        .map(|item| (item.id.clone(), item.selected))
                        .collect::<std::collections::HashMap<_, _>>();
                    for item in &mut analysis.items {
                        if let Some(selected) = previous.get(&item.id) {
                            item.selected = *selected;
                        }
                    }
                    let item_count = analysis.items.len();
                    self.cleanup_analysis_warnings = analysis.warnings;
                    let warning_count = self.cleanup_analysis_warnings.len();
                    self.cleanup_items = analysis.items;
                    self.cleanup_analysis_complete = true;
                    self.cleanup_analysis_error = None;
                    self.cleanup_analysis_status = if warning_count == 0 {
                        format!("Analyse terminée · {item_count} élément(s) détaillé(s)")
                    } else {
                        format!(
                            "Analyse terminée · {item_count} élément(s) · {warning_count} avertissement(s)"
                        )
                    };
                    if self.state == AppState::Idle {
                        self.current_message = "Prêt".to_owned();
                    }
                    self.cleanup_analysis_task = None;
                    for category in CleanupCategory::ALL {
                        self.enabled_stages[category.stage().index()] =
                            self.cleanup_items.iter().any(|item| {
                                item.category == category
                                    && item.selected
                                    && cleanup_item_is_automatic(item)
                            });
                    }
                    if !self.cleanup_page_catalog.rules.is_empty() {
                        self.sync_page_selection_to_dashboard();
                    }
                    if !self.cleanup_analysis_warnings.is_empty() {
                        let first_warning =
                            self.cleanup_analysis_warnings.first().cloned().unwrap_or_default();
                        self.push_log(LogEntry::new(
                            LogLevel::Warning,
                            LogSource::Cleanup,
                            format!(
                                "{} avertissement(s) pendant l’analyse du nettoyage : {}",
                                warning_count, first_warning
                            ),
                        ));
                    }
                }
                CleanupAnalysisEvent::Failed(error) => {
                    self.cleanup_analysis_error = Some(error.clone());
                    self.cleanup_analysis_status = "Analyse du nettoyage impossible".to_owned();
                    if self.state == AppState::Idle {
                        self.current_message = "Analyse du nettoyage impossible".to_owned();
                    }
                    self.cleanup_analysis_task = None;
                    self.push_log(LogEntry::new(
                        LogLevel::Warning,
                        LogSource::Cleanup,
                        format!("Analyse du nettoyage impossible : {error}"),
                    ));
                }
            }
        }
        if self.cleanup_analysis_task.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn stop_maintenance(&mut self) {
        if self.task.is_some() || self.updates_task.is_some() {
            self.push_log(LogEntry::new(
                LogLevel::Warning,
                LogSource::App,
                "Arrêt demandé : l'étape courante sera interrompue proprement",
            ));
        }
        if let Some(task) = &self.task {
            task.request_stop();
        }
    }

    fn execution_running(&self) -> bool {
        self.backup_page.is_running()
            || self.task.is_some()
            || self.updates_task.is_some()
            || self.debloat_task.is_some()
            || self.dashboard_maintenance_start_pending
            || (self.cleanup_page_task.is_some() && !self.cleanup_page_task_is_analysis)
            || self.state.is_running()
    }

    fn stop_execution(&mut self) {
        if self.dashboard_maintenance_start_pending {
            self.dashboard_maintenance_start_pending = false;
            self.dashboard_browser_confirmation_granted = false;
            self.progress = None;
            self.started_at = None;
            self.current_message = "Analyse des navigateurs annulée".to_owned();
        }
        if self.cleanup_page_task.is_some() {
            self.push_log(LogEntry::new(
                LogLevel::Warning,
                LogSource::Cleanup,
                if self.cleanup_page_task_is_analysis {
                    "Annulation de l'analyse du nettoyage demandée"
                } else {
                    "Arrêt du nettoyage détaillé demandé"
                },
            ));
            if let Some(task) = &self.cleanup_page_task {
                task.request_stop();
            }
        }
        if self.updates_task.is_some() {
            self.push_log(LogEntry::new(
                LogLevel::Warning,
                LogSource::Updates,
                "Arrêt des mises à jour demandé. Le processus en cours sera interrompu.",
            ));
            if let Some(task) = &self.updates_task {
                task.request_stop();
            }
        } else {
            self.stop_maintenance();
        }
    }

    fn start_update_scan(&mut self) {
        if self.execution_running() || self.startup_error.is_some() {
            return;
        }
        self.updates_result.clear();
        self.updates_status = "Recherche des mises à jour via WinGet…".to_owned();
        self.updates_operation = "Analyse WinGet".to_owned();
        self.updates_is_upgrading = false;
        self.started_at = Some(SystemTime::now());
        self.elapsed = Duration::ZERO;
        self.progress = None;
        self.push_log(LogEntry::new(
            LogLevel::Info,
            LogSource::Updates,
            "Recherche des mises à jour avec WinGet.",
        ));
        self.updates_task = Some(UpdateTask::scan());
    }

    fn start_debloat_scan(&mut self) {
        if self.execution_running()
            || self.cleanup_analysis_task.is_some()
            || self.cleanup_page_task.is_some()
            || self.startup_error.is_some()
        {
            return;
        }
        self.debloat_error = None;
        self.debloat_status = "Analyse des applications UWP/Appx…".to_owned();
        self.debloat_scan_pending = false;
        self.debloat_scan_running = true;
        self.debloat_task = Some(DebloatTask::scan());
    }

    fn start_debloat_remove(&mut self) {
        if self.execution_running()
            || self.cleanup_analysis_task.is_some()
            || self.cleanup_page_task.is_some()
            || self.startup_error.is_some()
        {
            return;
        }
        let app_ids = APP_CATALOG
            .iter()
            .filter(|app| {
                self.debloat_selected.contains(app.id) && app.can_remove(&self.debloat_packages)
            })
            .map(|app| app.id.to_owned())
            .collect::<Vec<_>>();
        if app_ids.is_empty() {
            return;
        }
        self.debloat_error = None;
        self.debloat_status = format!("Désinstallation de {} application(s)…", app_ids.len());
        self.push_log(LogEntry::new(
            LogLevel::Warning,
            LogSource::Debloat,
            format!("Désinstallation demandée pour {} application(s) reconnue(s).", app_ids.len()),
        ));
        self.debloat_task = Some(DebloatTask::remove(app_ids));
    }

    fn start_debloat_repair(&mut self) {
        if self.execution_running()
            || self.cleanup_analysis_task.is_some()
            || self.cleanup_page_task.is_some()
            || self.startup_error.is_some()
        {
            return;
        }
        self.debloat_error = None;
        self.debloat_status = "Réenregistrement des applications UWP présentes…".to_owned();
        self.push_log(LogEntry::new(
            LogLevel::Warning,
            LogSource::Debloat,
            "Réenregistrement des manifestes Appx présents pour le compte actuellement connecté.",
        ));
        self.debloat_task = Some(DebloatTask::repair());
    }

    fn poll_debloat(&mut self, ctx: &egui::Context) {
        let mut events = Vec::new();
        if let Some(task) = &self.debloat_task {
            while let Ok(event) = task.events.try_recv() {
                events.push(event);
            }
        }
        for event in events {
            match event {
                DebloatEvent::Inventory { packages } => {
                    let was_loaded = self.debloat_inventory_loaded;
                    self.debloat_packages = packages;
                    self.debloat_inventory_loaded = true;
                    self.debloat_status.clear();
                    let inventory = &self.debloat_packages;
                    self.debloat_selected.retain(|id| {
                        APP_CATALOG
                            .iter()
                            .any(|app| app.id == id.as_str() && app.can_remove(inventory))
                    });
                    for app in APP_CATALOG {
                        if app.selected_by_default
                            && app.can_remove(&self.debloat_packages)
                            && (!was_loaded || self.debloat_selected.contains(app.id))
                        {
                            self.debloat_selected.insert(app.id.to_owned());
                        }
                    }
                    let installed = APP_CATALOG
                        .iter()
                        .filter(|app| !app.installed_packages(&self.debloat_packages).is_empty())
                        .count();
                    let removable = APP_CATALOG
                        .iter()
                        .filter(|app| app.can_remove(&self.debloat_packages))
                        .count();
                    self.debloat_error = None;
                    self.push_log(LogEntry::new(
                        LogLevel::Info,
                        LogSource::Debloat,
                        format!("Inventaire Debloat : {installed} application(s) UWP reconnue(s), {removable} supprimable(s)."),
                    ));
                }
                DebloatEvent::Progress { action, current, total, name } => {
                    let label = APP_CATALOG
                        .iter()
                        .find(|app| {
                            app.package_names
                                .iter()
                                .any(|candidate| candidate.eq_ignore_ascii_case(&name))
                        })
                        .map(|app| app.name)
                        .unwrap_or(name.as_str());
                    let verb = match action {
                        DebloatAction::Remove => "Désinstallation",
                        DebloatAction::Repair => "Réenregistrement",
                        DebloatAction::Scan => "Analyse",
                    };
                    self.debloat_status = format!("{verb} {current}/{total} : {label}");
                }
                DebloatEvent::Finished { action, succeeded, failed, skipped } => {
                    self.debloat_task = None;
                    self.debloat_scan_running = false;
                    match action {
                        DebloatAction::Scan => {}
                        DebloatAction::Remove => {
                            let result = format!(
                                "Désinstallation terminée : {succeeded} réussite(s), {failed} échec(s), {skipped} paquet(s) protégé(s) ignoré(s)."
                            );
                            self.push_log(LogEntry::new(
                                if failed > 0 { LogLevel::Warning } else { LogLevel::Success },
                                LogSource::Debloat,
                                result,
                            ));
                            self.start_debloat_scan();
                        }
                        DebloatAction::Repair => {
                            let result = format!(
                                "Réenregistrement terminé : {succeeded} réussite(s), {failed} échec(s), {skipped} paquet(s) sans manifeste ignoré(s)."
                            );
                            self.push_log(LogEntry::new(
                                if failed > 0 { LogLevel::Warning } else { LogLevel::Success },
                                LogSource::Debloat,
                                result,
                            ));
                        }
                    }
                }
                DebloatEvent::Failed { action, error } => {
                    self.debloat_task = None;
                    self.debloat_scan_running = false;
                    self.debloat_status.clear();
                    self.debloat_error = Some(format!("Opération Debloat impossible : {error}"));
                    self.push_log(LogEntry::new(
                        LogLevel::Error,
                        LogSource::Debloat,
                        format!("Échec {action:?} : {error}"),
                    ));
                }
            }
        }
        if self.debloat_task.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn start_selected_updates(&mut self) {
        if self.execution_running() || self.startup_error.is_some() {
            return;
        }
        let items = self
            .update_items
            .iter()
            .filter(|item| {
                item.can_update() && self.updates_selected.contains(&item.selection_key())
            })
            .cloned()
            .collect::<Vec<_>>();
        if items.is_empty() {
            return;
        }
        self.updates_result.clear();
        self.updates_status = format!("Préparation de {} mise(s) à jour…", items.len());
        self.updates_operation = "Mise à jour WinGet".to_owned();
        self.updates_is_upgrading = true;
        self.restart_prompt = false;
        self.restart_prompt_for_updates = false;
        self.started_at = Some(SystemTime::now());
        self.elapsed = Duration::ZERO;
        self.progress = Some(0.0);
        self.push_log(LogEntry::new(
            LogLevel::Info,
            LogSource::Updates,
            format!("Lancement séquentiel de {} mise(s) à jour sélectionnée(s).", items.len()),
        ));
        self.updates_task = Some(UpdateTask::upgrade(items));
    }

    fn poll_update_events(&mut self) {
        let mut events = Vec::new();
        if let Some(task) = &self.updates_task {
            while let Ok(event) = task.events.try_recv() {
                events.push(event);
            }
        }
        for event in events {
            match event {
                UpdateEvent::Log(entry) => self.push_log(entry),
                UpdateEvent::Items(items) => {
                    self.updates_selected.retain(|key| {
                        items.iter().any(|item| item.can_update() && &item.selection_key() == key)
                    });
                    self.update_items = items;
                    self.updates_last_checked = Some(SystemTime::now());
                }
                UpdateEvent::Progress { index, total, percent, name } => {
                    self.updates_status = match percent {
                        Some(percent) => format!("{name} · {percent:.0} %"),
                        None => format!("Mise à jour {index}/{total} : {name}"),
                    };
                    self.progress = percent
                        .map(|value| value / 100.0)
                        .or_else(|| (total > 0).then_some(index as f32 / total as f32));
                }
                UpdateEvent::Finished { updated, failed, cancelled, reboot_required } => {
                    self.updates_task = None;
                    self.progress = None;
                    if !cancelled {
                        self.updates_last_checked = Some(SystemTime::now());
                    }
                    if self.updates_is_upgrading {
                        self.updates_selected.clear();
                        let updated_text = if updated == 1 {
                            "1 mise à jour confirmée".to_owned()
                        } else {
                            format!("{updated} mises à jour confirmées")
                        };
                        let failed_text = if failed == 1 {
                            "1 échec".to_owned()
                        } else {
                            format!("{failed} échecs")
                        };
                        self.updates_result = if cancelled {
                            format!("Opération interrompue : {updated_text}, {failed_text}.")
                        } else if failed == 0 {
                            format!("Mises à jour terminées : {updated_text}.")
                        } else {
                            format!("Mises à jour terminées : {updated_text}, {failed_text}.")
                        };
                        if reboot_required {
                            self.updates_result.push_str(
                                " Une installation signale qu’un redémarrage est nécessaire pour terminer ou reprendre l’opération.",
                            );
                        }
                        if updated > 0 || reboot_required {
                            self.restart_prompt = true;
                            self.restart_prompt_for_updates = true;
                        }
                    } else if cancelled {
                        self.updates_result = "Recherche interrompue.".to_owned();
                    } else {
                        let entries =
                            self.update_items.iter().filter(|item| !item.is_unverifiable()).count();
                        let updates = self
                            .update_items
                            .iter()
                            .filter(|item| !item.is_unverifiable() && item.has_update())
                            .count();
                        let entries_text = if entries == 1 {
                            "1 entrée détectée".to_owned()
                        } else {
                            format!("{entries} entrées détectées")
                        };
                        let updates_text = if updates == 1 {
                            "1 mise à jour disponible".to_owned()
                        } else {
                            format!("{updates} mises à jour disponibles")
                        };
                        self.updates_result = format!("{entries_text} ; {updates_text}.");
                    }
                    self.updates_status.clear();
                    self.updates_operation.clear();
                    self.updates_is_upgrading = false;
                }
            }
        }
    }

    fn poll_events(&mut self) {
        let mut events = Vec::new();
        if let Some(task) = &self.task {
            for _ in 0..128 {
                match task.events.try_recv() {
                    Ok(event) => events.push(event),
                    Err(_) => break,
                }
            }
        }
        for event in events {
            self.handle_event(event);
        }
        self.poll_update_events();
    }

    fn poll_hardware(&mut self, ctx: &egui::Context) {
        let mut received = false;
        while let Ok(snapshot) = self.hardware_rx.try_recv() {
            self.hardware = snapshot;
            received = true;
        }
        if received {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn start_disk_usage_scan(&mut self) {
        if self.disk_usage_task.is_some() {
            return;
        }
        let root = self.disk_usage_root();
        self.refresh_disk_usage_space();
        self.disk_usage_error = None;
        self.disk_usage_open_error = None;
        self.disk_usage_progress = crate::windows::disk_usage::ScanProgress::default();
        self.disk_usage_selected_directory = 0;
        self.disk_usage_watch_task = None;
        self.disk_usage_pending_deletes.clear();
        self.disk_usage_rescan_requested = false;
        match crate::windows::disk_usage::DiskUsageWatchTask::spawn(root.clone()) {
            Ok(task) => {
                self.disk_usage_watch_task = Some(task);
                self.disk_usage_watch_status = "Suivi des suppressions actif via NTFS".to_owned();
            }
            Err(error) => {
                self.disk_usage_watch_status = disk_usage_watch_unavailable_status(&error);
            }
        }
        match crate::windows::disk_usage::DiskUsageTask::spawn(root) {
            Ok(task) => self.disk_usage_task = Some(task),
            Err(error) => self.disk_usage_error = Some(error),
        }
    }

    fn disk_usage_root(&self) -> PathBuf {
        self.disk_usage_selected_root.clone().unwrap_or_else(|| {
            if self.hardware.storage.root.trim().is_empty() {
                std::env::var("SystemDrive")
                    .map(|drive| PathBuf::from(format!("{drive}\\")))
                    .unwrap_or_else(|_| PathBuf::from(r"C:\"))
            } else {
                PathBuf::from(&self.hardware.storage.root)
            }
        })
    }

    fn refresh_disk_usage_space(&mut self) {
        let root = self.disk_usage_root();
        self.disk_usage_space = None;
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let space = crate::windows::disk_usage::drive_space(&root);
            let _ = sender.send((root, space));
        });
        self.disk_usage_space_rx = Some(receiver);
    }

    fn refresh_disk_usage_roots(&mut self) {
        self.disk_usage_roots = crate::windows::disk_usage::visible_drive_roots();
        if self
            .disk_usage_selected_root
            .as_ref()
            .is_some_and(|root| !self.disk_usage_roots.contains(root))
        {
            self.disk_usage_selected_root = None;
            self.disk_usage_task = None;
            self.disk_usage_watch_task = None;
            self.disk_usage = None;
            self.disk_usage_progress = crate::windows::disk_usage::ScanProgress::default();
            self.disk_usage_error = None;
            self.disk_usage_watch_status.clear();
            self.disk_usage_pending_deletes.clear();
            self.disk_usage_rescan_requested = false;
        }
    }

    fn poll_disk_usage(&mut self, ctx: &egui::Context) {
        if let Some(receiver) = &self.disk_usage_space_rx {
            match receiver.try_recv() {
                Ok((root, space)) => {
                    if root == self.disk_usage_root() {
                        self.disk_usage_space = space;
                    }
                    self.disk_usage_space_rx = None;
                    ctx.request_repaint();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.disk_usage_space_rx = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(250))
                }
            }
        }
        let mut events = Vec::new();
        if let Some(task) = &self.disk_usage_task {
            while let Ok(event) = task.events.try_recv() {
                events.push(event);
            }
        }
        let mut watch_events = Vec::new();
        if let Some(task) = &self.disk_usage_watch_task {
            while let Ok(event) = task.events.try_recv() {
                watch_events.push(event);
            }
        }
        for event in events {
            match event {
                crate::windows::disk_usage::DiskUsageEvent::Progress(progress) => {
                    self.disk_usage_progress = progress;
                }
                crate::windows::disk_usage::DiskUsageEvent::Completed(usage) => {
                    self.refresh_disk_usage_space();
                    self.disk_usage_selected_directory = 0;
                    self.disk_usage_progress = crate::windows::disk_usage::ScanProgress {
                        scanned_files: usage.scanned_files,
                        scanned_directories: usage.scanned_directories,
                        skipped_entries: usage.skipped_entries,
                        size_bytes: usage.size_bytes,
                        ..Default::default()
                    };
                    self.disk_usage = Some(usage);
                    self.disk_usage_error = None;
                    self.disk_usage_task = None;
                }
                crate::windows::disk_usage::DiskUsageEvent::Cancelled => {
                    self.disk_usage_task = None;
                    if self.disk_usage.is_none() {
                        self.disk_usage_watch_task = None;
                    }
                }
                crate::windows::disk_usage::DiskUsageEvent::Failed(error) => {
                    self.disk_usage_error = Some(error);
                    self.disk_usage_task = None;
                    if self.disk_usage.is_none() {
                        self.disk_usage_watch_task = None;
                    }
                }
            }
        }
        for event in watch_events {
            match event {
                crate::windows::disk_usage::DiskUsageWatchEvent::DeletedDirectory(file_id) => {
                    self.disk_usage_pending_deletes.insert(file_id);
                }
                crate::windows::disk_usage::DiskUsageWatchEvent::RescanRequired(reason) => {
                    self.disk_usage_watch_task = None;
                    self.disk_usage_watch_status =
                        format!("Nouvelle analyse nécessaire : {reason}");
                    self.disk_usage_rescan_requested = true;
                }
                crate::windows::disk_usage::DiskUsageWatchEvent::Unavailable(reason) => {
                    self.disk_usage_watch_task = None;
                    self.disk_usage_watch_status = disk_usage_watch_unavailable_status(&reason);
                }
            }
        }
        if self.disk_usage_task.is_none() && !self.disk_usage_pending_deletes.is_empty() {
            if let Some(usage) = &mut self.disk_usage {
                if usage.remove_directories_by_file_id(&self.disk_usage_pending_deletes) {
                    self.disk_usage_selected_directory = 0;
                    self.disk_usage_watch_status =
                        "Carte mise à jour après la suppression d’un dossier".to_owned();
                    self.refresh_disk_usage_space();
                    ctx.request_repaint();
                }
            }
            self.disk_usage_pending_deletes.clear();
        }
        if self.disk_usage_rescan_requested && self.disk_usage_task.is_none() {
            self.disk_usage_rescan_requested = false;
            self.start_disk_usage_scan();
        }
        if self.disk_usage_task.is_some() {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
    }

    fn handle_event(&mut self, event: MaintenanceEvent) {
        match event {
            MaintenanceEvent::Started => {
                self.started_at = Some(SystemTime::now());
                self.elapsed = Duration::ZERO;
                self.live_stats = CleanupStats::default();
                self.completed_stages.clear();
                self.state = AppState::Analyzing;
                self.current_message = "Maintenance démarrée".to_owned();
            }
            MaintenanceEvent::StageStarted(stage) => self.handle_stage_started(stage),
            MaintenanceEvent::StageCompleted(stage) => {
                if !self.completed_stages.contains(&stage) {
                    self.completed_stages.push(stage);
                }
            }
            MaintenanceEvent::Log(entry) => self.push_log(entry),
            MaintenanceEvent::Progress(progress) => self.progress = Some(progress.clamp(0.0, 1.0)),
            MaintenanceEvent::ProgressCleared => self.progress = None,
            MaintenanceEvent::Stats(stats) => self.live_stats = stats,
            MaintenanceEvent::Error(message) => {
                self.push_log(LogEntry::new(LogLevel::Error, LogSource::Engine, message));
            }
            MaintenanceEvent::Failed(message) => {
                self.state = AppState::Failed;
                self.current_message = message;
                self.current_stage = None;
                self.task = None;
                self.dashboard_browser_after_maintenance = false;
                self.dashboard_browser_confirmation_granted = false;
                self.dashboard_restart_prompt_after_browser = false;
                self.cleanup_refresh_pending = true;
            }
            MaintenanceEvent::Completed(report) => {
                let has_health_errors = crate::maintenance::report::has_health_errors(&report);
                let was_cancelled = report.cancelled;
                let run_dashboard_browsers =
                    self.dashboard_browser_after_maintenance && !was_cancelled;
                self.dashboard_browser_after_maintenance = false;
                self.state = if was_cancelled { AppState::Idle } else { AppState::Completed };
                self.progress = None;
                self.current_message = if was_cancelled {
                    "Maintenance arrêtée proprement".to_owned()
                } else if has_health_errors {
                    "Maintenance terminée avec des erreurs".to_owned()
                } else {
                    "Maintenance terminée".to_owned()
                };
                self.live_stats = report.cleanup_stats.clone();
                self.elapsed = report.duration;
                self.last_report = Some(*report);
                self.restart_prompt_for_updates = false;
                self.restart_prompt = !was_cancelled && !run_dashboard_browsers;
                self.current_stage = None;
                self.task = None;
                self.cleanup_refresh_pending = true;
                if run_dashboard_browsers {
                    self.dashboard_restart_prompt_after_browser = true;
                    self.start_dashboard_browser_cleanup(
                        self.dashboard_browser_confirmation_granted,
                    );
                } else {
                    self.dashboard_browser_confirmation_granted = false;
                }
            }
        }
    }

    fn handle_stage_started(&mut self, stage: MaintenanceStage) {
        self.state = stage.app_state();
        self.current_stage = Some(stage);
        self.progress = self.progress.or(Some(0.0));
        self.current_message = stage.label().to_owned();
    }

    fn copy_log(&self, ctx: &egui::Context) {
        let text = self
            .entries
            .iter()
            .map(|entry| {
                format!(
                    "{} [{}] [{}] {}",
                    crate::logging::format_timestamp(entry.timestamp),
                    entry.level.label(),
                    entry.source.label(),
                    entry.message
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        ctx.copy_text(text);
    }

    fn export_log(&mut self) {
        let result = self
            .logger
            .as_ref()
            .ok_or_else(|| "le journal de session n'est pas disponible".to_owned())
            .and_then(|logger| {
                logger.export_snapshot(&self.entries).map_err(|error| error.to_string())
            });
        match result {
            Ok(path) => self.push_log(LogEntry::new(
                LogLevel::Success,
                LogSource::App,
                format!("Journal exporté : {}", path.display()),
            )),
            Err(error) => self.push_log(LogEntry::new(
                LogLevel::Error,
                LogSource::App,
                format!("Export du journal impossible : {error}"),
            )),
        }
    }

    fn show_restart_prompt(&mut self, ctx: &egui::Context) {
        if !self.restart_prompt {
            return;
        }
        let mut action = None;
        let completion_message = if self.restart_prompt_for_updates {
            "Les mises à jour sont terminées."
        } else {
            "La maintenance est terminée."
        };
        let restart_message = if self.restart_prompt_for_updates {
            "Redémarrez maintenant pour finaliser les mises à jour en attente."
        } else {
            "Souhaitez-vous redémarrer Windows maintenant ?"
        };
        let summary = if self.restart_prompt_for_updates {
            Vec::new()
        } else {
            self.last_report
                .as_ref()
                .map(|report| {
                    crate::maintenance::report::concise_report(
                        report,
                        self.cleanup_page_report.as_ref(),
                    )
                })
                .unwrap_or_default()
        };
        let completion_message = if summary.iter().any(|row| row.attention) {
            "La maintenance est terminée. Certains points sont à vérifier."
        } else {
            completion_message
        };
        egui::Modal::new(egui::Id::unique("restart-prompt"))
            .backdrop_color(egui::Color32::from_black_alpha(72))
            .frame(
                egui::Frame::new()
                    .fill(crate::ui::theme::CARD)
                    .stroke(egui::Stroke::new(1.0, crate::ui::theme::BORDER))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(26, 22)),
            )
            .show(ctx, |ui| {
                ui.set_min_width(430.0);
                ui.vertical_centered(|ui| {
                    crate::ui::widgets::selectable_rich_label(
                        ui,
                        "Redémarrage recommandé",
                        egui::RichText::new("Redémarrage recommandé")
                            .size(21.0)
                            .strong()
                            .color(crate::ui::theme::TEXT),
                    );
                    ui.add_space(12.0);
                    crate::ui::widgets::selectable_rich_label(
                        ui,
                        completion_message,
                        egui::RichText::new(completion_message)
                            .size(14.0)
                            .color(crate::ui::theme::TEXT),
                    );
                    if !summary.is_empty() {
                        ui.add_space(18.0);
                        egui::ScrollArea::vertical()
                            .max_height((ctx.content_rect().height() - 300.0).clamp(80.0, 280.0))
                            .show(ui, |ui| {
                                ui.set_min_width(430.0);
                                ui.set_max_width(430.0);
                                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                                    ui.label(
                                        egui::RichText::new("Bilan de la maintenance")
                                            .size(14.0)
                                            .strong()
                                            .color(crate::ui::theme::TEXT),
                                    );
                                    ui.add_space(8.0);
                                    for (index, row) in summary.iter().enumerate() {
                                        if index > 0 {
                                            ui.separator();
                                        }
                                        ui.add_space(3.0);
                                        ui.columns(2, |columns| {
                                            columns[0].label(
                                                egui::RichText::new(&row.label)
                                                    .size(13.0)
                                                    .strong()
                                                    .color(crate::ui::theme::TEXT),
                                            );
                                            columns[1].label(
                                                egui::RichText::new(&row.value).size(13.0).color(
                                                    if row.attention {
                                                        crate::ui::theme::ALERT
                                                    } else {
                                                        crate::ui::theme::TEXT_SECONDARY
                                                    },
                                                ),
                                            );
                                        });
                                        ui.add_space(3.0);
                                    }
                                });
                            });
                        ui.add_space(16.0);
                    }
                    ui.add_space(4.0);
                    crate::ui::widgets::selectable_rich_label(
                        ui,
                        restart_message,
                        egui::RichText::new(restart_message)
                            .size(13.0)
                            .color(crate::ui::theme::TEXT_SECONDARY),
                    );
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("Redémarrer maintenant")
                                        .strong()
                                        .color(egui::Color32::WHITE),
                                )
                                .fill(crate::ui::theme::ACCENT)
                                .corner_radius(egui::CornerRadius::same(4))
                                .min_size(egui::vec2(210.0, 40.0)),
                            )
                            .clicked()
                        {
                            action = Some(true);
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("Plus tard").color(crate::ui::theme::TEXT),
                                )
                                .fill(crate::ui::theme::ACCENT_SOFT)
                                .stroke(egui::Stroke::new(1.0, crate::ui::theme::BORDER))
                                .corner_radius(egui::CornerRadius::same(4))
                                .min_size(egui::vec2(110.0, 40.0)),
                            )
                            .clicked()
                        {
                            action = Some(false);
                        }
                    });
                });
            });
        if let Some(restart_now) = action {
            self.restart_prompt = false;
            if restart_now {
                match crate::windows::restart::request_restart() {
                    Ok(()) => self.push_log(LogEntry::new(
                        LogLevel::Info,
                        LogSource::Windows,
                        "Redémarrage demandé",
                    )),
                    Err(error) => self.push_log(LogEntry::new(
                        LogLevel::Error,
                        LogSource::Windows,
                        format!("Redémarrage impossible : {error}"),
                    )),
                }
            } else {
                self.push_log(LogEntry::new(
                    LogLevel::Info,
                    LogSource::Windows,
                    "Redémarrage reporté par l'utilisateur",
                ));
            }
        }
    }
}

fn disk_usage_watch_unavailable_status(reason: &str) -> String {
    let expected_unavailability = reason
        == "Le suivi rapide des suppressions nécessite un volume NTFS"
        || (reason.starts_with("Lecture du journal USN impossible : ")
            && reason.contains("(os error 1179)"));
    if expected_unavailability {
        String::new()
    } else {
        format!("Mise à jour automatique indisponible : {reason}")
    }
}

fn synchronize_cleanup_selection(
    catalog: &CleanupCatalog,
    cleanup_items: &mut [CleanupItem],
    enabled_stages: &mut [bool; MaintenanceStage::COUNT],
) {
    if catalog.rules.is_empty() {
        return;
    }
    for item in cleanup_items.iter_mut() {
        item.selected = match &item.action {
            CleanupAction::CleanmgrHandler { key_name } => catalog.rules.iter().any(|rule| {
                rule.selected
                    && rule.is_available()
                    && matches!(&rule.action, CleanupPageAction::CleanmgrHandler { key_name: value } if value.eq_ignore_ascii_case(key_name))
                    && crate::maintenance::cleanmgr::handler_is_automatic(key_name)
            }),
        };
    }
    let category = CleanupCategory::Cleanmgr;
    let items_exist = cleanup_items.iter().any(|item| item.category == category);
    let selected_items = cleanup_items
        .iter()
        .any(|item| item.category == category && item.selected && cleanup_item_is_automatic(item));
    enabled_stages[category.stage().index()] = if items_exist {
        selected_items
    } else {
        catalog.sync_dashboard_category(category).unwrap_or(false)
    };
}

fn cleanup_item_is_automatic(item: &CleanupItem) -> bool {
    match &item.action {
        CleanupAction::CleanmgrHandler { key_name } => {
            crate::maintenance::cleanmgr::handler_is_automatic(key_name)
        }
    }
}

impl eframe::App for AssistoolsApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.backup_page.poll(ctx);
        self.poll_events();
        self.poll_cleanup_analysis(ctx);
        self.poll_cleanup_page(ctx);
        self.poll_debloat(ctx);
        if self.debloat_scan_pending && self.page == navigation::Page::Debloat {
            self.start_debloat_scan();
        }
        if self.cleanup_refresh_pending
            && self.task.is_none()
            && self.cleanup_analysis_task.is_none()
            && !self.backup_page.is_running()
        {
            self.cleanup_refresh_pending = false;
            self.start_cleanup_analysis();
        }
        self.poll_hardware(ctx);
        self.poll_disk_usage(ctx);
        if self.task.is_some()
            || self.updates_task.is_some()
            || self.debloat_task.is_some()
            || self.dashboard_maintenance_start_pending
            || self.dashboard_browser_cleanup_running
        {
            if let Some(started_at) = self.started_at {
                self.elapsed = started_at.elapsed().unwrap_or_default();
            }
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        let selected_page = self.page;
        let execution_running = self.execution_running();
        let stoppable_execution =
            self.task.is_some() || self.updates_task.is_some() || self.cleanup_page_task.is_some();
        let mut requested_page = None;
        let mut stop_requested = false;
        egui::Panel::left("navigation")
            .resizable(false)
            .exact_size(220.0)
            .frame(
                egui::Frame::new()
                    .fill(crate::ui::theme::SIDEBAR)
                    .inner_margin(egui::Margin::symmetric(18, 0)),
            )
            .show(ui, |ui| {
                let response = navigation::show(
                    ui,
                    &self.sidebar_logo,
                    &self.computer_name,
                    selected_page,
                    stoppable_execution,
                    self.current_stage,
                    &self.current_message,
                );
                requested_page = response.page;
                stop_requested = response.stop_requested;
            });

        if selected_page != navigation::Page::Journal
            && execution_running
            && !self.backup_page.is_running()
        {
            let mut open_journal_requested = false;
            let mut banner_stop_requested = false;
            let latest_message =
                if self.cleanup_page_task.is_some() && !self.cleanup_page_task_is_analysis {
                    self.cleanup_page_status.as_str()
                } else if self.debloat_task.is_some() {
                    self.debloat_status.as_str()
                } else if self.updates_task.is_some() {
                    self.updates_status.as_str()
                } else {
                    self.entries
                        .back()
                        .map(|entry| entry.message.as_str())
                        .unwrap_or("Maintenance en cours")
                };
            let current_stage =
                if self.cleanup_page_task.is_some() && !self.cleanup_page_task_is_analysis {
                    "Nettoyage détaillé"
                } else if self.debloat_task.is_some() {
                    "Debloat"
                } else if self.updates_task.is_some() {
                    self.updates_operation.as_str()
                } else {
                    self.current_stage.map(MaintenanceStage::label).unwrap_or("Maintenance")
                };

            egui::Panel::bottom("execution-banner")
                .resizable(false)
                .exact_size(64.0)
                .frame(
                    egui::Frame::new()
                        .fill(crate::ui::theme::CARD)
                        .stroke(egui::Stroke::new(1.0, crate::ui::theme::BORDER))
                        .inner_margin(egui::Margin::symmetric(18, 8)),
                )
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        crate::ui::widgets::selectable_rich_label(
                            ui,
                            "EXÉCUTION",
                            egui::RichText::new("EXÉCUTION")
                                .size(10.0)
                                .strong()
                                .color(crate::ui::theme::MUTED),
                        );
                        ui.separator();
                        ui.vertical(|ui| {
                            crate::ui::widgets::selectable_rich_label(
                                ui,
                                current_stage,
                                egui::RichText::new(current_stage)
                                    .size(13.0)
                                    .strong()
                                    .color(crate::ui::theme::TEXT),
                            );
                            crate::ui::widgets::selectable_rich_label(
                                ui,
                                latest_message,
                                egui::RichText::new(latest_message)
                                    .size(11.0)
                                    .color(crate::ui::theme::TEXT_SECONDARY),
                            );
                        });
                        if let Some(progress) = self.progress
                            && !matches!(
                                self.current_stage,
                                Some(
                                    MaintenanceStage::SystemVerification
                                        | MaintenanceStage::DismRestoreHealth
                                        | MaintenanceStage::Sfc
                                )
                            )
                        {
                            ui.add_space(18.0);
                            ui.add(
                                egui::ProgressBar::new(progress.clamp(0.0, 1.0))
                                    .text(format!("{:.0} %", progress * 100.0))
                                    .desired_width(150.0)
                                    .desired_height(16.0)
                                    .fill(crate::ui::theme::TEXT)
                                    .corner_radius(3),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if stoppable_execution {
                                if ui
                                    .add(
                                        egui::Button::new("Arrêter")
                                            .fill(crate::ui::theme::ACCENT_SOFT)
                                            .stroke(egui::Stroke::new(
                                                1.0,
                                                crate::ui::theme::BORDER,
                                            ))
                                            .corner_radius(egui::CornerRadius::same(4)),
                                    )
                                    .clicked()
                                {
                                    banner_stop_requested = true;
                                }
                            }
                            if ui.button("Voir le journal").clicked() {
                                open_journal_requested = true;
                            }
                        });
                    });
                });

            if open_journal_requested {
                requested_page = Some(navigation::Page::Journal);
            }
            if banner_stop_requested {
                stop_requested = true;
            }
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(crate::ui::theme::BACKGROUND)
                    .inner_margin(egui::Margin::symmetric(14, 10)),
            )
            .show(ui, |ui| {
                if let Some(error) = &self.startup_error {
                    crate::ui::widgets::selectable_rich_label(
                        ui,
                        error.clone(),
                        egui::RichText::new(error).color(crate::ui::theme::TEXT),
                    );
                    ui.add_space(8.0);
                }

                match selected_page {
                    navigation::Page::Maintenance => {
                        let previous_cleanup_selection = self
                            .cleanup_items
                            .iter()
                            .map(|item| (item.id.clone(), item.selected))
                            .collect::<std::collections::HashMap<_, _>>();
                        let previous_browser_selection = (
                            self.cleanup_page_catalog
                                .rules
                                .iter()
                                .map(|rule| (rule.id.clone(), rule.selected))
                                .collect::<Vec<_>>(),
                            self.cleanup_page_catalog
                                .browser_profiles
                                .iter()
                                .map(|profile| (profile.id.clone(), profile.selected))
                                .collect::<Vec<_>>(),
                        );
                        let response = maintenance::show(
                            ui,
                            self.state,
                            self.updates_task.is_some()
                                || self.backup_page.is_running()
                                || self.cleanup_page_task.is_some()
                                || self.cleanup_analysis_task.is_some()
                                || !self.cleanup_analysis_complete,
                            self.progress,
                            &self.current_message,
                            self.current_stage,
                            &self.completed_stages,
                            &mut self.enabled_stages,
                            &mut self.cleanup_items,
                            &mut self.cleanup_page_catalog,
                            self.cleanup_page_confirmation_open,
                            &self.live_stats,
                            self.elapsed,
                            self.last_report.as_ref(),
                            &self.hardware,
                        );
                        let mut cleanup_selection_changed = false;
                        for item in &self.cleanup_items {
                            if previous_cleanup_selection.get(&item.id) == Some(&item.selected) {
                                continue;
                            }
                            let CleanupAction::CleanmgrHandler { key_name } = &item.action;
                            self.cleanup_page_catalog.set_dashboard_item(
                                item.category,
                                key_name,
                                item.selected,
                            );
                            cleanup_selection_changed = true;
                        }
                        if cleanup_selection_changed {
                            let _ = self.cleanup_page_catalog.save_selection();
                            self.sync_page_selection_to_dashboard();
                        }
                        let browser_selection_changed = previous_browser_selection.0
                            != self
                                .cleanup_page_catalog
                                .rules
                                .iter()
                                .map(|rule| (rule.id.clone(), rule.selected))
                                .collect::<Vec<_>>()
                            || previous_browser_selection.1
                                != self
                                    .cleanup_page_catalog
                                    .browser_profiles
                                    .iter()
                                    .map(|profile| (profile.id.clone(), profile.selected))
                                    .collect::<Vec<_>>();
                        if browser_selection_changed {
                            let _ = self.cleanup_page_catalog.save_selection();
                            self.sync_page_selection_to_dashboard();
                        }
                        if response.browser_run_confirmation_cancelled {
                            self.cleanup_page_confirmation_open = false;
                        }
                        if response.browser_run_confirmation_accepted {
                            self.cleanup_page_confirmation_open = false;
                            self.start_maintenance(true);
                        } else if response.start_requested {
                            self.start_maintenance(false);
                        }
                        if response.stop_requested {
                            self.stop_execution();
                        }
                        if response.storage_open_requested {
                            requested_page = Some(navigation::Page::Storage);
                            if self.disk_usage.is_none() && self.disk_usage_task.is_none() {
                                self.start_disk_usage_scan();
                            }
                        }
                    }
                    navigation::Page::Backup => {
                        let external_busy = self.task.is_some()
                            || self.updates_task.is_some()
                            || self.debloat_task.is_some()
                            || self.cleanup_page_task.is_some()
                            || self.dashboard_maintenance_start_pending
                            || self.state.is_running();
                        self.backup_page.show(ui, external_busy, &self.computer_name);
                    }
                    navigation::Page::Cleanup => {
                        let response = ui::cleanup::show(
                            ui,
                            &mut self.cleanup_page_catalog,
                            execution_running,
                            self.cleanup_page_task.is_some() && self.cleanup_page_task_is_analysis,
                            self.cleanup_page_task.is_some() && !self.cleanup_page_task_is_analysis,
                            &self.cleanup_page_status,
                            self.cleanup_page_error.as_deref(),
                            self.cleanup_page_report.as_ref(),
                            self.cleanup_page_confirmation_open,
                        );
                        if response.analyze_requested {
                            self.start_cleanup_page_analysis();
                        }
                        if response.cancel_requested {
                            if let Some(task) = &self.cleanup_page_task {
                                task.request_stop();
                            }
                        }
                        if response.select_recommended {
                            self.cleanup_page_catalog.select_recommended();
                            self.cleanup_page_catalog.invalidate_analysis();
                            let _ = self.cleanup_page_catalog.save_selection();
                            self.sync_page_selection_to_dashboard();
                        }
                        if response.deselect_all {
                            self.cleanup_page_catalog.deselect_all();
                            self.cleanup_page_catalog.invalidate_analysis();
                            let _ = self.cleanup_page_catalog.save_selection();
                            self.sync_page_selection_to_dashboard();
                        }
                        if response.analysis_required {
                            self.cleanup_page_catalog.analysis_complete = false;
                            self.cleanup_page_status =
                                "Profil activé · relancez l’analyse avant le nettoyage".to_owned();
                        }
                        if response.selection_changed {
                            self.cleanup_page_catalog.invalidate_analysis();
                            if let Some(rule_id) = &response.changed_rule {
                                self.cleanup_page_catalog.resolve_rule_conflicts(rule_id);
                            }
                            let _ = self.cleanup_page_catalog.save_selection();
                            self.sync_page_selection_to_dashboard();
                        }
                        if response.confirmation_requested {
                            self.cleanup_page_confirmation_open = true;
                        }
                        if response.cancel_confirmation {
                            self.cleanup_page_confirmation_open = false;
                        }
                        if response.run_requested {
                            let confirmed_sensitive = self.cleanup_page_confirmation_open
                                || !self.cleanup_page_catalog.has_unconfirmed_sensitive_selection();
                            self.cleanup_page_confirmation_open = false;
                            self.start_page_cleanup(confirmed_sensitive);
                        }
                    }
                    navigation::Page::Updates => {
                        let response = ui::update_center::show(
                            ui,
                            &self.update_items,
                            &mut self.updates_selected,
                            &mut self.updates_search,
                            execution_running,
                            self.startup_error.is_none(),
                            &self.updates_status,
                            &self.updates_result,
                            self.updates_last_checked,
                        );
                        if response.refresh_requested {
                            self.start_update_scan();
                        }
                        if response.run_requested {
                            self.start_selected_updates();
                        }
                    }
                    navigation::Page::Storage => {
                        let selected_root = self.disk_usage_root();
                        let response = ui::disk_usage::show(
                            ui,
                            &self.disk_usage_roots,
                            &selected_root,
                            self.disk_usage_space,
                            self.disk_usage.as_ref(),
                            self.disk_usage_task.is_some(),
                            &self.disk_usage_progress,
                            self.disk_usage_selected_directory,
                            self.disk_usage_error.as_deref(),
                            &self.disk_usage_watch_status,
                            self.disk_usage_open_error.as_deref(),
                        );
                        if let Some(root) = response.selected_root
                            && root != self.disk_usage_root()
                        {
                            self.disk_usage_selected_root = Some(root);
                            self.disk_usage_task = None;
                            self.disk_usage_watch_task = None;
                            self.disk_usage = None;
                            self.disk_usage_progress =
                                crate::windows::disk_usage::ScanProgress::default();
                            self.disk_usage_selected_directory = 0;
                            self.disk_usage_error = None;
                            self.disk_usage_open_error = None;
                            self.disk_usage_watch_status.clear();
                            self.disk_usage_pending_deletes.clear();
                            self.disk_usage_rescan_requested = false;
                            self.start_disk_usage_scan();
                        }
                        if response.scan_requested {
                            self.start_disk_usage_scan();
                        }
                        if response.stop_requested {
                            if let Some(task) = &self.disk_usage_task {
                                task.request_stop();
                            }
                        }
                        if let Some(directory) = response.navigate_to {
                            self.disk_usage_selected_directory = directory;
                        }
                        if let Some(path) = response.open_folder {
                            match crate::windows::shell::open_folder(&path) {
                                Ok(()) => self.disk_usage_open_error = None,
                                Err(error) => self.disk_usage_open_error = Some(error),
                            }
                        }
                    }
                    navigation::Page::Debloat => {
                        let response = ui::debloat::show(
                            ui,
                            &self.debloat_packages,
                            self.debloat_inventory_loaded,
                            self.debloat_scan_pending,
                            &mut self.debloat_selected,
                            &mut self.debloat_search,
                            execution_running,
                            self.startup_error.is_none()
                                && self.cleanup_analysis_task.is_none()
                                && self.cleanup_page_task.is_none(),
                            self.debloat_error.as_deref(),
                            self.debloat_confirmation,
                        );
                        if response.refresh_requested {
                            self.start_debloat_scan();
                        }
                        if response.confirmation_requested.is_some() {
                            self.debloat_confirmation = response.confirmation_requested;
                        }
                        if response.cancel_confirmation {
                            self.debloat_confirmation = None;
                        }
                        if let Some(confirmed) = response.confirmed {
                            self.debloat_confirmation = None;
                            match confirmed {
                                DebloatConfirmation::Remove => self.start_debloat_remove(),
                                DebloatConfirmation::Repair => self.start_debloat_repair(),
                            }
                        }
                    }
                    navigation::Page::Journal => {
                        let response = logs::show_full(
                            ui,
                            &self.entries,
                            &mut self.auto_scroll,
                            self.logger.as_ref().map(|logger| logger.path()),
                        );
                        if response.copy_requested {
                            self.copy_log(&ctx);
                        }
                        if response.export_requested {
                            self.export_log();
                        }
                        if response.clear_requested {
                            self.entries.clear();
                            self.auto_scroll = true;
                        }
                    }
                    navigation::Page::About => ui::about::show(ui),
                }
            });

        if selected_page == navigation::Page::Updates
            && self.updates_task.is_some()
            && !self.updates_is_upgrading
        {
            ui::update_center::show_loading_overlay(&ctx, &self.updates_status);
        }
        if selected_page == navigation::Page::Debloat && self.debloat_scan_running {
            ui::debloat::show_loading_overlay(&ctx);
        }

        if let Some(page) = requested_page {
            let entering_cleanup =
                page == navigation::Page::Cleanup && self.page != navigation::Page::Cleanup;
            let entering_debloat =
                page == navigation::Page::Debloat && self.page != navigation::Page::Debloat;
            let entering_updates =
                page == navigation::Page::Updates && self.page != navigation::Page::Updates;
            let entering_storage =
                page == navigation::Page::Storage && self.page != navigation::Page::Storage;
            self.page = page;
            if entering_cleanup
                && self.cleanup_page_task.is_none()
                && self.task.is_none()
                && self.updates_task.is_none()
            {
                self.start_cleanup_page_discovery();
            }
            if entering_debloat && self.startup_error.is_none() && !self.debloat_scan_running {
                self.debloat_error = None;
                self.debloat_scan_pending = true;
                self.start_debloat_scan();
            }
            if page != navigation::Page::Debloat {
                self.debloat_scan_pending = false;
            }
            if entering_updates
                && self.updates_last_checked.is_none()
                && self.updates_task.is_none()
            {
                self.start_update_scan();
            }
            if entering_storage {
                self.refresh_disk_usage_roots();
                if self.disk_usage.is_none() && self.disk_usage_task.is_none() {
                    self.start_disk_usage_scan();
                } else {
                    self.refresh_disk_usage_space();
                }
            }
        }
        if stop_requested {
            self.stop_execution();
        }
        self.show_restart_prompt(&ctx);
        ui::widgets::show_browser_error(&ctx);
    }
}

#[cfg(test)]
mod cleanup_selection_tests {
    use super::*;

    #[test]
    fn expected_disk_watch_unavailability_is_silent() {
        assert!(disk_usage_watch_unavailable_status(
            "Lecture du journal USN impossible : Le journal de modification du volume n’est pas actif. (os error 1179)"
        ).is_empty());
        assert!(
            disk_usage_watch_unavailable_status(
                "Le suivi rapide des suppressions nécessite un volume NTFS"
            )
            .is_empty()
        );
        assert!(
            disk_usage_watch_unavailable_status(
                "Lecture du journal USN impossible : Accès refusé (os error 5)"
            )
            .starts_with("Mise à jour automatique indisponible :")
        );
    }
    use crate::maintenance::cleanup_page::{
        CleanupRisk, CleanupRule, CleanupSection, RuleAnalysis,
    };

    fn rule(id: &str, key_name: &str, selected: bool) -> CleanupRule {
        let sensitive = !crate::maintenance::cleanmgr::handler_is_automatic(key_name);
        CleanupRule {
            id: id.to_owned(),
            section: CleanupSection::WindowsNativeCleanup,
            group_id: None,
            name: id.to_owned(),
            description: String::new(),
            consequence: String::new(),
            location: Vec::new(),
            selected_by_default: selected,
            selected,
            risk: if sensitive { CleanupRisk::Sensitive } else { CleanupRisk::Routine },
            unavailable_reason: None,
            confirmation: sensitive.then(|| "Confirmation requise".to_owned()),
            dashboard_category: Some(CleanupCategory::Cleanmgr),
            windows_compatibility: String::new(),
            required_privileges: String::new(),
            exclusions: Vec::new(),
            dependencies: Vec::new(),
            conflicts: Vec::new(),
            references: Vec::new(),
            action: CleanupPageAction::CleanmgrHandler { key_name: key_name.to_owned() },
            analysis: RuleAnalysis::default(),
        }
    }

    fn item(id: &str, key_name: &str) -> CleanupItem {
        CleanupItem {
            id: id.to_owned(),
            category: CleanupCategory::Cleanmgr,
            action: CleanupAction::CleanmgrHandler { key_name: key_name.to_owned() },
            selected: false,
        }
    }

    #[test]
    fn page_selection_syncs_only_automatic_cleanmgr_handlers_to_maintenance() {
        let mut catalog = CleanupCatalog::default();
        catalog.rules = vec![
            rule("cleanmgr.update", "Update Cleanup", true),
            rule("cleanmgr.windows-old", "Previous Installations", true),
        ];
        let mut items = vec![
            item("cleanmgr-update", "Update Cleanup"),
            item("cleanmgr-windows-old", "Previous Installations"),
        ];
        let mut stages = [false; MaintenanceStage::COUNT];

        synchronize_cleanup_selection(&catalog, &mut items, &mut stages);
        assert_eq!(items.iter().map(|item| item.selected).collect::<Vec<_>>(), [true, false]);
        assert!(stages[MaintenanceStage::Cleanmgr.index()]);

        catalog.rules[0].selected = false;
        synchronize_cleanup_selection(&catalog, &mut items, &mut stages);
        assert_eq!(items.iter().map(|item| item.selected).collect::<Vec<_>>(), [false, false]);
        assert!(!stages[MaintenanceStage::Cleanmgr.index()]);
    }
}
