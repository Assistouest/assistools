use crate::{
    backup::{
        self,
        create::{
            CompressionMode, CompressionSettings, CompressionSpeed, CreateProgress, CreateReport,
        },
        scan::ScanResult,
        sources::{BackupSource, Discovery},
    },
    ui::{
        icons::{self, Icon},
        theme,
    },
};
use chrono::{DateTime, Local};
use eframe::egui::{self, Color32, RichText, Ui};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant, SystemTime},
};

const DEFAULT_BACKUP_DIRECTORY: &str = r"C:\Backup";
const LIBRARY_REFRESH_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Clone, Debug)]
struct BackupArchive {
    path: PathBuf,
    name: String,
    created: SystemTime,
    size: u64,
}

#[derive(Serialize, Deserialize)]
struct BackupSettings {
    backup_directory: PathBuf,
}

#[derive(Clone, Copy)]
enum FolderAction {
    AddSource,
    SetBackupDirectory,
}

enum Event {
    Discovery(Discovery),
    FolderChosen(FolderAction, Result<Option<PathBuf>, String>),
    ScanProgress(usize, u64),
    ScanFinished(ScanResult),
    Progress(CreateProgress),
    Finished(Result<CreateReport, String>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Discovery,
    FolderSelection,
    Analysis,
    Creation,
}

pub struct BackupPage {
    sources: Vec<BackupSource>,
    warnings: Vec<String>,
    discovered: bool,
    task: Option<Receiver<Event>>,
    cancellation: Option<Arc<AtomicBool>>,
    operation: Option<Operation>,
    compression_mode: CompressionMode,
    compression_speed: CompressionSpeed,
    verify_after_creation: bool,
    scan: Option<ScanResult>,
    progress: Option<CreateProgress>,
    status: String,
    error: Option<String>,
    backup_directory: PathBuf,
    archives: Vec<BackupArchive>,
    library_error: Option<String>,
    library_last_refresh: Option<Instant>,
    pending_delete: Option<PathBuf>,
}

impl Default for BackupPage {
    fn default() -> Self {
        Self {
            sources: Vec::new(),
            warnings: Vec::new(),
            discovered: false,
            task: None,
            cancellation: None,
            operation: None,
            compression_mode: CompressionMode::Deflate,
            compression_speed: CompressionSpeed::Fast,
            verify_after_creation: false,
            scan: None,
            progress: None,
            status: String::new(),
            error: None,
            backup_directory: PathBuf::from(DEFAULT_BACKUP_DIRECTORY),
            archives: Vec::new(),
            library_error: None,
            library_last_refresh: None,
            pending_delete: None,
        }
    }
}

fn send(sender: &Sender<Event>, ctx: &egui::Context, event: Event) {
    let _ = sender.send(event);
    ctx.request_repaint();
}

impl BackupPage {
    pub fn new() -> Self {
        let mut page = Self::default();
        page.load_settings();
        page.ensure_backup_directory();
        page
    }

    pub fn is_running(&self) -> bool {
        self.task.is_some()
    }

    fn settings_path() -> Result<PathBuf, String> {
        Ok(crate::windows::paths::local_app_data_directory()?
            .join("Assistools")
            .join("backup-settings.json"))
    }

    fn load_settings(&mut self) {
        let path = match Self::settings_path() {
            Ok(path) => path,
            Err(error) => {
                self.error = Some(format!("Préférences de sauvegarde indisponibles : {error}"));
                return;
            }
        };
        match fs::read(&path) {
            Ok(data) => match serde_json::from_slice::<BackupSettings>(&data) {
                Ok(settings) if settings.backup_directory.is_absolute() => {
                    self.backup_directory = settings.backup_directory;
                }
                Ok(_) => {
                    self.error = Some(
                        "Le dossier de sauvegarde enregistré n’est pas un chemin absolu."
                            .to_owned(),
                    );
                }
                Err(error) => {
                    self.error = Some(format!("Préférences de sauvegarde illisibles : {error}"));
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                self.error = Some(format!("Préférences de sauvegarde inaccessibles : {error}"));
            }
        }
    }

    fn save_settings(&self) -> Result<(), String> {
        let path = Self::settings_path()?;
        let parent = path.parent().ok_or("Dossier des préférences invalide")?;
        fs::create_dir_all(parent)
            .map_err(|error| format!("Dossier des préférences impossible à créer : {error}"))?;
        let settings = BackupSettings { backup_directory: self.backup_directory.clone() };
        let data = serde_json::to_vec_pretty(&settings).map_err(|error| {
            format!("Préférences de sauvegarde impossibles à encoder : {error}")
        })?;
        fs::write(path, data).map_err(|error| {
            format!("Préférences de sauvegarde impossibles à enregistrer : {error}")
        })
    }

    fn ensure_backup_directory(&mut self) {
        match fs::create_dir_all(&self.backup_directory) {
            Ok(()) => self.library_error = None,
            Err(error) => {
                self.library_error = Some(format!(
                    "Dossier de sauvegarde impossible à créer ({}): {error}",
                    self.backup_directory.display()
                ));
            }
        }
    }

    fn refresh_library_if_due(&mut self) {
        if self.is_running() {
            return;
        }
        if self.library_last_refresh.is_none_or(|last| last.elapsed() >= LIBRARY_REFRESH_INTERVAL) {
            self.refresh_library();
        }
    }

    fn refresh_library(&mut self) {
        self.library_last_refresh = Some(Instant::now());
        if let Err(error) = fs::create_dir_all(&self.backup_directory) {
            self.archives.clear();
            self.library_error = Some(format!("Dossier de sauvegarde indisponible : {error}"));
            return;
        }
        let entries = match fs::read_dir(&self.backup_directory) {
            Ok(entries) => entries,
            Err(error) => {
                self.archives.clear();
                self.library_error = Some(format!("Bibliothèque illisible : {error}"));
                return;
            }
        };
        let mut archives = Vec::new();
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    self.library_error =
                        Some(format!("Entrée de bibliothèque illisible : {error}"));
                    continue;
                }
            };
            if !entry.file_type().is_ok_and(|kind| kind.is_file())
                || !entry.path().extension().is_some_and(|extension| {
                    extension.to_string_lossy().eq_ignore_ascii_case("zip")
                })
            {
                continue;
            }
            let path = entry.path();
            if fs::File::open(&path).ok().and_then(|file| zip::ZipArchive::new(file).ok()).is_none()
            {
                continue;
            }
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(_) => continue,
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            let created = metadata
                .created()
                .or_else(|_| metadata.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            archives.push(BackupArchive { path, name, created, size: metadata.len() });
        }
        archives.sort_by(|left, right| right.created.cmp(&left.created));
        self.archives = archives;
        self.library_error = None;
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        loop {
            let event = match self.task.as_ref().map(Receiver::try_recv) {
                Some(Ok(event)) => event,
                Some(Err(mpsc::TryRecvError::Disconnected)) => {
                    self.task = None;
                    self.cancellation = None;
                    self.operation = None;
                    self.error = Some("L’opération s’est interrompue sans résultat.".into());
                    self.refresh_library();
                    break;
                }
                _ => break,
            };
            match event {
                Event::Discovery(discovery) => {
                    if self.cancellation.as_ref().is_some_and(|flag| flag.load(Ordering::Acquire)) {
                        self.status = "Recherche annulée".to_owned();
                    } else {
                        self.sources = discovery.sources;
                        self.warnings = discovery.warnings;
                        self.status.clear();
                    }
                    self.discovered = true;
                    self.task = None;
                    self.cancellation = None;
                    self.operation = None;
                }
                Event::FolderChosen(action, result) => {
                    self.task = None;
                    self.cancellation = None;
                    self.operation = None;
                    match (action, result) {
                        (FolderAction::AddSource, Ok(Some(path))) => {
                            if self.sources.iter().any(|source| same_path(&source.path, &path)) {
                                self.status = "Ce dossier est déjà dans la sélection.".to_owned();
                            } else {
                                let name = path
                                    .file_name()
                                    .and_then(|value| value.to_str())
                                    .unwrap_or("Dossier personnalisé")
                                    .to_owned();
                                self.sources.push(BackupSource {
                                    name,
                                    path,
                                    selected: true,
                                    custom: true,
                                });
                                self.scan = None;
                                self.status =
                                    "Dossier ajouté · l’analyse reste facultative".to_owned();
                            }
                        }
                        (FolderAction::SetBackupDirectory, Ok(Some(path))) => {
                            self.backup_directory = path;
                            self.ensure_backup_directory();
                            match self.save_settings() {
                                Ok(()) => {
                                    self.error = None;
                                    self.status = "Emplacement enregistré".to_owned();
                                }
                                Err(error) => {
                                    self.error = Some(error);
                                    self.status =
                                        "Emplacement appliqué pour cette session".to_owned();
                                }
                            }
                            self.refresh_library();
                        }
                        (_, Ok(None)) => self.status = "Sélection de dossier annulée".to_owned(),
                        (_, Err(error)) => self.error = Some(error),
                    }
                }
                Event::ScanProgress(files, bytes) => {
                    self.status = format!("Analyse : {files} fichiers · {}", format_size(bytes));
                }
                Event::ScanFinished(scan) => {
                    if scan.cancelled {
                        self.status = "Analyse annulée".to_owned();
                    } else {
                        self.status = format!(
                            "{} fichiers · {}",
                            scan.files.len(),
                            format_size(scan.total_bytes)
                        );
                        self.scan = Some(scan);
                    }
                    self.task = None;
                    self.cancellation = None;
                    self.operation = None;
                }
                Event::Progress(progress) => {
                    self.status = progress.phase.to_owned();
                    self.progress = Some(progress);
                }
                Event::Finished(result) => {
                    let was_cancelled =
                        self.cancellation.as_ref().is_some_and(|flag| flag.load(Ordering::Acquire));
                    self.task = None;
                    self.cancellation = None;
                    self.operation = None;
                    self.progress = None;
                    match result {
                        Ok(report) => {
                            self.status = format!(
                                "Sauvegarde créée · {} fichiers · {}{} · {}",
                                report.files,
                                format_size(report.total_bytes),
                                if report.verified { " · CRC ZIP contrôlé" } else { "" },
                                report.path.display()
                            );
                            self.error = None;
                        }
                        Err(error) if was_cancelled => {
                            self.status = if error.contains("archive complète conservée") {
                                "Contrôle annulé · archive complète conservée, sans contrôle CRC."
                                    .to_owned()
                            } else {
                                "Sauvegarde annulée · archive incomplète supprimée".to_owned()
                            };
                            self.error = None;
                        }
                        Err(error) => {
                            self.status = "Sauvegarde non terminée".to_owned();
                            self.error = Some(error);
                        }
                    }
                    self.refresh_library();
                }
            }
        }
        if self.is_running() {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
    }

    fn discover(&mut self, ctx: &egui::Context) {
        let (sender, receiver) = mpsc::channel();
        self.task = Some(receiver);
        self.operation = Some(Operation::Discovery);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.cancellation = Some(Arc::clone(&cancelled));
        self.status = "Recherche des dossiers personnels…".into();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            if cancelled.load(Ordering::Acquire) {
                send(&sender, &ctx, Event::Discovery(Discovery::default()));
                return;
            }
            send(&sender, &ctx, Event::Discovery(backup::sources::discover()));
        });
    }

    fn analyze(&mut self, ctx: &egui::Context) {
        let sources = self.sources.clone();
        let exclusions = vec![self.backup_directory.clone()];
        let (sender, receiver) = mpsc::channel();
        self.task = Some(receiver);
        self.operation = Some(Operation::Analysis);
        self.scan = None;
        self.progress = None;
        self.error = None;
        let cancelled = Arc::new(AtomicBool::new(false));
        self.cancellation = Some(Arc::clone(&cancelled));
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut last = Instant::now();
            let scan = backup::scan::scan_cancellable_excluding(
                &sources,
                &exclusions,
                &cancelled,
                |files, bytes| {
                    if last.elapsed() >= Duration::from_millis(150) {
                        send(&sender, &ctx, Event::ScanProgress(files, bytes));
                        last = Instant::now();
                    }
                },
            );
            send(&sender, &ctx, Event::ScanFinished(scan));
        });
    }

    fn create(&mut self, ctx: &egui::Context, computer: &str) {
        self.ensure_backup_directory();
        if let Some(error) = &self.library_error {
            self.error = Some(error.clone());
            return;
        }
        let safe_name: String = computer
            .chars()
            .map(|character| {
                if character.is_control()
                    || matches!(character, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
                {
                    '_'
                } else {
                    character
                }
            })
            .collect();
        let suggested = format!(
            "Assistools-Backup-{}-{}.zip",
            safe_name,
            Local::now().format("%Y-%m-%d_%H-%M-%S")
        );
        let path = match crate::windows::dialogs::save_zip_file(&self.backup_directory, &suggested)
        {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let sources = self.sources.clone();
        let exclusions = vec![self.backup_directory.clone()];
        let compression =
            CompressionSettings { mode: self.compression_mode, speed: self.compression_speed };
        let verify_after_creation = self.verify_after_creation;
        let (sender, receiver) = mpsc::channel();
        self.task = Some(receiver);
        self.operation = Some(Operation::Creation);
        self.cancellation = Some(Arc::new(AtomicBool::new(false)));
        let cancelled = Arc::clone(self.cancellation.as_ref().expect("token d’annulation créé"));
        self.progress = None;
        self.scan = None;
        self.error = None;
        self.status = "Préparation de la sauvegarde…".to_owned();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut last = Instant::now();
            let scan = backup::scan::scan_cancellable_excluding(
                &sources,
                &exclusions,
                &cancelled,
                |files, bytes| {
                    if last.elapsed() >= Duration::from_millis(150) {
                        send(&sender, &ctx, Event::ScanProgress(files, bytes));
                        last = Instant::now();
                    }
                },
            );
            let result = backup::create::create_archive_cancellable(
                &path,
                &sources,
                scan,
                &exclusions,
                &cancelled,
                compression,
                verify_after_creation,
                |progress| send(&sender, &ctx, Event::Progress(progress)),
            );
            send(&sender, &ctx, Event::Finished(result));
        });
    }

    fn choose_folder(&mut self, ctx: &egui::Context, action: FolderAction) {
        #[cfg(windows)]
        let owner =
            unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() } as usize;
        #[cfg(not(windows))]
        let owner = 0;
        let (sender, receiver) = mpsc::channel();
        self.task = Some(receiver);
        self.cancellation = None;
        self.operation = Some(Operation::FolderSelection);
        self.status = match action {
            FolderAction::AddSource => "Choisissez un dossier à inclure dans la sauvegarde…",
            FolderAction::SetBackupDirectory => "Choisissez le dossier de sauvegarde par défaut…",
        }
        .to_owned();
        self.error = None;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = crate::windows::dialogs::choose_folder(owner);
            send(&sender, &ctx, Event::FolderChosen(action, result));
        });
    }

    fn delete_archive(&mut self, path: &Path) {
        let directory = match fs::canonicalize(&self.backup_directory) {
            Ok(path) => path,
            Err(error) => {
                self.error = Some(format!("Dossier de sauvegarde inaccessible : {error}"));
                return;
            }
        };
        let archive = match fs::canonicalize(path) {
            Ok(path) if path.starts_with(&directory) => path,
            Ok(_) => {
                self.error =
                    Some("Suppression refusée : l’archive est hors de la bibliothèque.".into());
                return;
            }
            Err(error) => {
                self.error = Some(format!("Archive introuvable : {error}"));
                return;
            }
        };
        match fs::remove_file(&archive) {
            Ok(()) => {
                self.status = "Sauvegarde supprimée".to_owned();
                self.error = None;
                self.refresh_library();
            }
            Err(error) => {
                self.error = Some(format!("Suppression de l’archive impossible : {error}"))
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, external_busy: bool, computer: &str) {
        if !self.discovered && self.task.is_none() {
            self.discover(ui.ctx());
        }
        self.refresh_library_if_due();
        let busy = external_busy || self.is_running();
        let mut analyze = false;
        let mut create = false;
        let mut add_source = false;
        let mut change_directory = false;
        let mut remove_source = None;
        let mut selection_changed = false;
        let mut cancel_requested = false;
        egui::ScrollArea::vertical().id_salt("backup-page").show(ui, |ui| {
            ui.label(RichText::new("Sauvegarde").size(26.0).strong().color(theme::NAVY));
            ui.label(
                RichText::new("Créez des archives ZIP64 complètes et autonomes de vos dossiers.")
                    .color(theme::TEXT_SECONDARY),
            );
            ui.add_space(16.0);

            egui::Frame::new()
                .fill(theme::CARD)
                .stroke(egui::Stroke::new(1.0, theme::BORDER))
                .corner_radius(egui::CornerRadius::same(6))
                .inner_margin(egui::Margin::same(18))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Créer une sauvegarde").size(18.0).strong());
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| show_mode_button(ui, &mut self.compression_mode, &mut self.compression_speed, !busy),
                        );
                    });
                    ui.label(
                        RichText::new("Sélectionnez les dossiers du profil Windows actif à inclure.")
                            .color(theme::TEXT_SECONDARY),
                    );
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        icons::show(ui, Icon::Archive, 18.0, theme::TEXT_SECONDARY);
                        ui.vertical(|ui| {
                            ui.label(RichText::new("Emplacement par défaut").strong());
                            ui.label(
                                RichText::new(self.backup_directory.display().to_string())
                                    .small()
                                    .color(theme::TEXT_SECONDARY),
                            );
                        });
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                change_directory = ui
                                    .add_enabled(!busy, egui::Button::new("Modifier…"))
                                    .clicked();
                            },
                        );
                    });
                    ui.add_space(8.0);
                    ui.add_enabled_ui(!busy, |ui| {
                        ui.checkbox(
                            &mut self.verify_after_creation,
                            "Contrôler le CRC ZIP après la création",
                        )
                        .on_hover_text(
                            "Relit l’archive complète après sa création. Cette lecture peut prendre du temps.",
                        );
                    });
                    ui.add_space(8.0);

                    egui::ScrollArea::vertical()
                        .id_salt("backup-sources")
                        .max_height(240.0)
                        .show(ui, |ui| {
                            for (index, source) in self.sources.iter_mut().enumerate() {
                                let (icon, color) = source_visual(source);
                                egui::Frame::new()
                                    .fill(theme::BACKGROUND)
                                    .stroke(egui::Stroke::new(1.0, theme::BORDER))
                                    .corner_radius(egui::CornerRadius::same(5))
                                    .inner_margin(egui::Margin::symmetric(9, 5))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            let response = ui.add_enabled_ui(!busy, |ui| {
                                                ui.checkbox(&mut source.selected, "")
                                            });
                                            selection_changed |= response.inner.changed();
                                            icons::show(ui, icon, 18.0, color);
                                            ui.vertical(|ui| {
                                                ui.label(RichText::new(&source.name).strong());
                                                let path = source.path.display().to_string();
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&path)
                                                            .small()
                                                            .color(theme::TEXT_SECONDARY),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(path);
                                            });
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if source.custom
                                                        && ui
                                                            .add_enabled(
                                                                !busy,
                                                                egui::Button::new("Retirer"),
                                                            )
                                                            .clicked()
                                                    {
                                                        remove_source = Some(index);
                                                    }
                                                },
                                            );
                                        });
                                    });
                                ui.add_space(4.0);
                            }
                        });
                    if self.sources.is_empty() && self.discovered {
                        ui.label("Aucun dossier détecté. Vous pouvez en ajouter un.");
                    }
                    for warning in &self.warnings {
                        ui.colored_label(theme::ALERT, warning);
                    }

                    if self.operation == Some(Operation::Creation) {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Sauvegarde en cours…").strong());
                        });
                    } else if matches!(
                        self.operation,
                        Some(Operation::Discovery | Operation::FolderSelection | Operation::Analysis)
                    ) {
                        ui.add_space(8.0);
                        cancel_requested |= show_operation_progress(
                            ui,
                            &self.status,
                            self.progress.as_ref(),
                            self.cancellation
                                .as_ref()
                                .is_some_and(|flag| flag.load(Ordering::Acquire)),
                            (self.operation != Some(Operation::FolderSelection)).then_some(
                                if self.operation == Some(Operation::Analysis) {
                                    "Annuler l’analyse"
                                } else {
                                    "Annuler l’opération"
                                },
                            ),
                        );
                    } else {
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            add_source = ui
                                .add_enabled(!busy, egui::Button::new("Ajouter un dossier…"))
                                .clicked();
                            analyze = ui
                                .add_enabled(
                                    !busy && self.sources.iter().any(|source| source.selected),
                                    egui::Button::new("Analyser la sélection"),
                                )
                                .clicked();
                            create = ui
                                .add_enabled(
                                    !busy && self.sources.iter().any(|source| source.selected),
                                    egui::Button::new(
                                        RichText::new("Créer la sauvegarde…")
                                            .color(Color32::WHITE),
                                    )
                                    .fill(theme::ACCENT),
                                )
                                .clicked();
                        });
                    }

                    if let Some(scan) = &self.scan {
                        ui.add_space(8.0);
                        ui.label(format!(
                            "{} fichiers · {} à sauvegarder",
                            scan.files.len(),
                            format_size(scan.total_bytes)
                        ));
                        if !scan.issues.is_empty() {
                            ui.colored_label(
                                theme::ALERT,
                                format!("{} élément(s) empêchent une sauvegarde complète.", scan.issues.len()),
                            );
                            egui::CollapsingHeader::new("Voir les éléments à corriger").show(
                                ui,
                                |ui| {
                                    for issue in &scan.issues {
                                        ui.colored_label(theme::ALERT, issue);
                                    }
                                },
                            );
                        }
                    }
                });

            ui.add_space(12.0);
            show_library(ui, self, busy);

            if !self.is_running() && self.scan.is_none() && !self.status.is_empty() {
                ui.add_space(10.0);
                ui.label(RichText::new(&self.status).strong());
            }
            if let Some(error) = &self.error {
                ui.add_space(8.0);
                ui.colored_label(theme::ALERT, error);
            }
        });

        if let Some(index) = remove_source {
            self.sources.remove(index);
            selection_changed = true;
        }
        if selection_changed {
            self.scan = None;
            self.status = "Sélection modifiée · l’analyse reste facultative".to_owned();
        }
        if add_source {
            self.choose_folder(ui.ctx(), FolderAction::AddSource);
        }
        if change_directory {
            self.choose_folder(ui.ctx(), FolderAction::SetBackupDirectory);
        }
        if cancel_requested {
            if let Some(cancelled) = &self.cancellation {
                cancelled.store(true, Ordering::Release);
                self.status = "Annulation en cours…".to_owned();
                ui.ctx().request_repaint();
            }
        }
        if analyze {
            self.analyze(ui.ctx());
        }
        if create {
            self.create(ui.ctx(), computer);
        }
        self.show_creation_popup(ui.ctx());
        self.show_delete_confirmation(ui.ctx());
    }

    fn show_creation_popup(&mut self, ctx: &egui::Context) {
        if self.operation != Some(Operation::Creation) {
            return;
        }
        let mut cancel_requested = false;
        let cancellation_pending =
            self.cancellation.as_ref().is_some_and(|flag| flag.load(Ordering::Acquire));
        egui::Modal::new(egui::Id::unique("backup-creation-progress"))
            .backdrop_color(Color32::from_black_alpha(88))
            .frame(
                egui::Frame::new()
                    .fill(theme::CARD)
                    .stroke(egui::Stroke::new(1.0, theme::BORDER))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(24, 20)),
            )
            .show(ctx, |ui| {
                ui.set_min_width(420.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("Sauvegarde en cours").size(20.0).strong());
                    ui.add_space(12.0);
                });
                if self.progress.as_ref().is_none_or(|progress| progress.total == 0) {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new(&self.status).strong());
                    });
                } else {
                    ui.label(RichText::new(&self.status).strong());
                }
                if let Some(progress) = &self.progress {
                    if progress.total > 0 {
                        ui.add(
                            egui::ProgressBar::new(
                                (progress.done as f64 / progress.total as f64).clamp(0.0, 1.0)
                                    as f32,
                            )
                            .show_percentage(),
                        );
                    }
                    if progress.bytes_per_second > 0.0 {
                        let eta = progress
                            .remaining
                            .map(|duration| {
                                format!(
                                    " · environ {} min {:02} s restantes",
                                    duration.as_secs() / 60,
                                    duration.as_secs() % 60
                                )
                            })
                            .unwrap_or_default();
                        ui.label(format!(
                            "{}/s{eta}",
                            format_size(progress.bytes_per_second as u64)
                        ));
                    }
                }
                ui.add_space(12.0);
                if cancellation_pending {
                    ui.label(RichText::new("Annulation en cours…").color(theme::TEXT_SECONDARY));
                } else {
                    cancel_requested = ui.button("Annuler la sauvegarde").clicked();
                }
            });
        if cancel_requested {
            if let Some(cancelled) = &self.cancellation {
                cancelled.store(true, Ordering::Release);
                self.status = "Annulation en cours…".to_owned();
                ctx.request_repaint();
            }
        }
    }

    fn show_delete_confirmation(&mut self, ctx: &egui::Context) {
        let Some(path) = self.pending_delete.clone() else { return };
        let name =
            path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let mut confirm = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("backup-delete-confirmation"))
            .backdrop_color(Color32::from_black_alpha(88))
            .frame(
                egui::Frame::new()
                    .fill(theme::CARD)
                    .stroke(egui::Stroke::new(1.0, theme::BORDER))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(24, 20)),
            )
            .show(ctx, |ui| {
                ui.set_min_width(360.0);
                ui.label(RichText::new("Supprimer cette sauvegarde ?").size(18.0).strong());
                ui.add_space(8.0);
                ui.label(name);
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    cancel = ui.button("Annuler").clicked();
                    confirm = ui
                        .add(
                            egui::Button::new(
                                RichText::new("Supprimer").strong().color(Color32::WHITE),
                            )
                            .fill(theme::ALERT),
                        )
                        .clicked();
                });
            });
        if cancel {
            self.pending_delete = None;
        } else if confirm {
            self.pending_delete = None;
            self.delete_archive(&path);
        }
    }
}

fn show_mode_button(
    ui: &mut Ui,
    mode: &mut CompressionMode,
    speed: &mut CompressionSpeed,
    enabled: bool,
) {
    let selected = match (*mode, *speed) {
        (CompressionMode::Stored, _) => "Sans compression · Stored",
        (CompressionMode::Deflate, CompressionSpeed::Fast) => "Rapide (par défaut) · Deflate 1",
        (CompressionMode::Deflate, CompressionSpeed::Balanced) => "Équilibré · Deflate 6",
        (CompressionMode::Deflate, CompressionSpeed::Maximum) => "Maximale · Deflate 9",
    };
    ui.add_enabled_ui(enabled, |ui| {
        egui::ComboBox::from_id_salt("backup-compression-mode").selected_text(selected).show_ui(
            ui,
            |ui| {
                for (choice, label) in [
                    (
                        (CompressionMode::Deflate, CompressionSpeed::Fast),
                        "Rapide (par défaut) · Deflate 1",
                    ),
                    (
                        (CompressionMode::Deflate, CompressionSpeed::Balanced),
                        "Équilibré · Deflate 6",
                    ),
                    ((CompressionMode::Deflate, CompressionSpeed::Maximum), "Maximale · Deflate 9"),
                    ((CompressionMode::Stored, *speed), "Sans compression · Stored"),
                ] {
                    let is_selected = *mode == choice.0 && *speed == choice.1;
                    if ui.selectable_label(is_selected, label).clicked() {
                        *mode = choice.0;
                        *speed = choice.1;
                    }
                }
            },
        );
    });
}

fn show_library(ui: &mut Ui, page: &mut BackupPage, busy: bool) {
    egui::Frame::new()
        .fill(theme::CARD)
        .stroke(egui::Stroke::new(1.0, theme::BORDER))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::same(18))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new("Mes sauvegardes").size(18.0).strong());
            let total_bytes =
                page.archives.iter().fold(0u64, |sum, archive| sum.saturating_add(archive.size));
            ui.label(format!(
                "{} sauvegarde(s) · {} occupés",
                page.archives.len(),
                format_size(total_bytes)
            ));
            ui.label(
                RichText::new(page.backup_directory.display().to_string())
                    .small()
                    .color(theme::TEXT_SECONDARY),
            );
            if let Some(error) = &page.library_error {
                ui.colored_label(theme::ALERT, error);
            } else if page.archives.is_empty() {
                ui.add_space(8.0);
                ui.label("Aucune archive ZIP dans ce dossier pour le moment.");
            }
            ui.add_space(8.0);
            egui::ScrollArea::vertical().id_salt("backup-library").max_height(380.0).show(
                ui,
                |ui| {
                    for archive in page.archives.clone() {
                        egui::Frame::new()
                            .fill(theme::BACKGROUND)
                            .stroke(egui::Stroke::new(1.0, theme::BORDER))
                            .corner_radius(egui::CornerRadius::same(5))
                            .inner_margin(egui::Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    icons::show(ui, Icon::Archive, 20.0, theme::TEXT_SECONDARY);
                                    ui.vertical(|ui| {
                                        ui.label(RichText::new(&archive.name).strong());
                                        let created: DateTime<Local> = archive.created.into();
                                        ui.label(
                                            RichText::new(format!(
                                                "{} · {}",
                                                created.format("%d/%m/%Y à %H:%M:%S"),
                                                format_size(archive.size)
                                            ))
                                            .small()
                                            .color(theme::TEXT_SECONDARY),
                                        );
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .add_enabled(!busy, egui::Button::new("Supprimer"))
                                                .clicked()
                                            {
                                                page.pending_delete = Some(archive.path.clone());
                                            }
                                            if ui
                                                .add_enabled(
                                                    !busy,
                                                    egui::Button::new("Emplacement"),
                                                )
                                                .clicked()
                                            {
                                                let result = archive
                                                    .path
                                                    .parent()
                                                    .ok_or_else(|| {
                                                        "Emplacement de l’archive invalide"
                                                            .to_owned()
                                                    })
                                                    .and_then(crate::windows::shell::open_folder);
                                                if let Err(error) = result {
                                                    page.error = Some(error);
                                                }
                                            }
                                            if ui
                                                .add_enabled(!busy, egui::Button::new("Ouvrir"))
                                                .clicked()
                                            {
                                                if let Err(error) =
                                                    crate::windows::shell::open_file(&archive.path)
                                                {
                                                    page.error = Some(error);
                                                }
                                            }
                                        },
                                    );
                                });
                            });
                        ui.add_space(4.0);
                    }
                },
            );
        });
}

fn show_operation_progress(
    ui: &mut Ui,
    status: &str,
    progress: Option<&CreateProgress>,
    cancellation_pending: bool,
    cancel_label: Option<&str>,
) -> bool {
    ui.horizontal(|ui| {
        if progress.is_none_or(|value| value.total == 0) {
            ui.spinner();
        }
        ui.label(RichText::new(status).strong());
    });
    if cancellation_pending {
        ui.label(RichText::new("Annulation en cours…").color(theme::TEXT_SECONDARY));
        false
    } else {
        cancel_label.is_some_and(|label| ui.button(label).clicked())
    }
}

fn source_visual(source: &BackupSource) -> (Icon, Color32) {
    let name = source.name.to_lowercase();
    match name.as_str() {
        "bureau" | "desktop" => (Icon::AppWindow, Color32::from_rgb(55, 104, 151)),
        "documents" | "document" => (Icon::FileText, Color32::from_rgb(83, 106, 128)),
        "images" | "image" | "pictures" => (Icon::Image, Color32::from_rgb(39, 111, 176)),
        "vidéos" | "videos" => (Icon::Film, Color32::from_rgb(113, 79, 165)),
        "musique" | "music" => (Icon::Music, Color32::from_rgb(160, 74, 128)),
        "téléchargements" | "downloads" => (Icon::Archive, Color32::from_rgb(179, 105, 35)),
        _ => (Icon::Folder, Color32::from_rgb(105, 111, 119)),
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    {
        left.to_string_lossy().eq_ignore_ascii_case(&right.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        left == right
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_page_renders_at_the_minimum_window_size() {
        let ctx = egui::Context::default();
        let mut page = BackupPage {
            discovered: true,
            library_last_refresh: Some(Instant::now()),
            sources: vec![BackupSource {
                name: "Documents".to_owned(),
                path: PathBuf::from(r"C:\Users\Exemple\Documents"),
                selected: true,
                custom: false,
            }],
            ..BackupPage::default()
        };
        let output = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(740.0, 540.0),
                )),
                ..Default::default()
            },
            |ctx| ctx.root_ui(|ui| page.show(ui, false, "TEST")),
        );
        assert!(!output.shapes.is_empty());
        output.drop_without_applying_deltas();
    }
}
