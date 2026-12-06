use std::time::{Duration, SystemTime};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppState {
    Idle,
    Analyzing,
    Cleaning,
    DismRepair,
    Sfc,
    DefenderScan,
    OptimizeDisks,
    Completed,
    Failed,
}

impl AppState {
    pub const fn is_running(self) -> bool {
        !matches!(self, Self::Idle | Self::Completed | Self::Failed)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MaintenanceStage {
    SystemVerification,
    DismRestoreHealth,
    Sfc,
    Cleanmgr,
    DefenderQuickScan,
    OptimizeDisks,
}

impl MaintenanceStage {
    pub const ALL: [Self; 6] = [
        Self::SystemVerification,
        Self::DismRestoreHealth,
        Self::Sfc,
        Self::Cleanmgr,
        Self::DefenderQuickScan,
        Self::OptimizeDisks,
    ];

    pub const COUNT: usize = Self::ALL.len();

    pub const fn default_enabled() -> [bool; Self::COUNT] {
        [true; Self::COUNT]
    }

    pub const fn index(self) -> usize {
        match self {
            Self::SystemVerification => 0,
            Self::DismRestoreHealth => 1,
            Self::Sfc => 2,
            Self::Cleanmgr => 3,
            Self::DefenderQuickScan => 4,
            Self::OptimizeDisks => 5,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::SystemVerification => "Diagnostic du magasin de composants (DISM)",
            Self::DismRestoreHealth => "Réparation de l'image Windows (DISM)",
            Self::Sfc => "Réparation des fichiers système (SFC)",
            Self::Cleanmgr => "Nettoyage Windows (Cleanmgr)",
            Self::DefenderQuickScan => "Analyse rapide avec Microsoft Defender",
            Self::OptimizeDisks => "Optimisation des lecteurs (TRIM / défragmentation)",
        }
    }

    pub const fn app_state(self) -> AppState {
        match self {
            Self::SystemVerification => AppState::Analyzing,
            Self::Cleanmgr => AppState::Cleaning,
            Self::DismRestoreHealth => AppState::DismRepair,
            Self::Sfc => AppState::Sfc,
            Self::DefenderQuickScan => AppState::DefenderScan,
            Self::OptimizeDisks => AppState::OptimizeDisks,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LogLevel {
    Info,
    Success,
    Warning,
    Error,
}

impl LogLevel {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Success => "OK",
            Self::Warning => "WARN",
            Self::Error => "ERROR",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LogSource {
    App,
    Engine,
    Cleanup,
    Dism,
    Sfc,
    Defender,
    Storage,
    Debloat,
    Winget,
    Updates,
    Windows,
}

impl LogSource {
    pub const fn label(self) -> &'static str {
        match self {
            Self::App => "APP",
            Self::Engine => "ENGINE",
            Self::Cleanup => "CLEANUP",
            Self::Dism => "DISM",
            Self::Sfc => "SFC",
            Self::Defender => "DEFENDER",
            Self::Storage => "STORAGE",
            Self::Debloat => "DEBLOAT",
            Self::Winget => "WINGET",
            Self::Updates => "UPDATES",
            Self::Windows => "WINDOWS",
        }
    }
}

#[derive(Clone, Debug)]
pub struct LogEntry {
    pub timestamp: SystemTime,
    pub level: LogLevel,
    pub source: LogSource,
    pub message: String,
}

impl LogEntry {
    pub fn new(level: LogLevel, source: LogSource, message: impl Into<String>) -> Self {
        Self { timestamp: SystemTime::now(), level, source, message: message.into() }
    }
}

#[derive(Clone, Debug, Default)]
pub struct CleanupStats {
    pub files_found: u64,
    pub bytes_found: u64,
    pub files_deleted: u64,
    pub bytes_freed: u64,
    pub files_skipped: u64,
    pub errors: u64,
}

#[derive(Clone, Debug)]
pub struct ProcessResult {
    pub exit_code: u32,
    pub stdout: String,
    pub stderr: String,
    pub duration: Duration,
}

#[derive(Clone, Debug)]
pub struct MaintenanceReport {
    pub enabled_stages: [bool; MaintenanceStage::COUNT],
    pub cleanup_unmeasured: usize,
    pub started_at: SystemTime,
    pub finished_at: SystemTime,
    pub duration: Duration,
    pub cleanup_stats: CleanupStats,
    pub dism_check_result: Option<ProcessResult>,
    pub dism_scan_result: Option<ProcessResult>,
    pub dism_restore_result: Option<ProcessResult>,
    pub sfc_result: Option<ProcessResult>,
    pub defender_result: Option<ProcessResult>,
    pub defender_status: String,
    pub disk_optimization_result: Option<ProcessResult>,
    pub restore_point_creation_status: String,
    pub reboot_recommended: bool,
    pub cancelled: bool,
}

impl MaintenanceReport {
    pub fn empty(started_at: SystemTime, cancelled: bool) -> Self {
        let finished_at = SystemTime::now();
        let duration = finished_at.duration_since(started_at).unwrap_or(Duration::ZERO);
        Self {
            enabled_stages: [false; MaintenanceStage::COUNT],
            cleanup_unmeasured: 0,
            started_at,
            finished_at,
            duration,
            cleanup_stats: CleanupStats::default(),
            dism_check_result: None,
            dism_scan_result: None,
            dism_restore_result: None,
            sfc_result: None,
            defender_result: None,
            defender_status: "non évalué".to_owned(),
            disk_optimization_result: None,
            restore_point_creation_status: "non évalué".to_owned(),
            reboot_recommended: false,
            cancelled,
        }
    }
}

#[derive(Clone, Debug)]
pub enum MaintenanceEvent {
    Started,
    StageStarted(MaintenanceStage),
    Log(LogEntry),
    Progress(f32),
    ProgressCleared,
    Stats(CleanupStats),
    StageCompleted(MaintenanceStage),
    Error(String),
    Completed(Box<MaintenanceReport>),
    Failed(String),
}
