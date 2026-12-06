use std::{
    path::{Path, PathBuf},
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
};

use chrono::NaiveDate;

use crate::{
    maintenance::update_model::{UpdateAction, UpdateItem, UpdateProvider, UpdateState},
    models::{LogEntry, LogLevel, LogSource, ProcessResult},
    windows::process::{ProcessSpec, WindowsProcessRunner},
};

#[derive(Clone, Debug)]
pub struct InstalledPackage {
    pub name: String,
    pub id: String,
    pub installed_version: String,
    pub available_version: Option<String>,
    pub last_updated: Option<NaiveDate>,
    pub source: Option<String>,
}

impl InstalledPackage {
    pub fn has_update(&self) -> bool {
        !self.installed_version.trim().is_empty()
            && !self.installed_version.trim().eq_ignore_ascii_case("unknown")
            && self.available_version.as_deref().is_some_and(|version| {
                !version.trim().is_empty() && !version.trim().eq_ignore_ascii_case("unknown")
            })
    }

    pub fn can_update(&self) -> bool {
        self.has_update()
            && !self.id.trim().is_empty()
            && self.source.as_deref().is_some_and(|source| !source.trim().is_empty())
    }

    pub fn is_comparable(&self) -> bool {
        self.source.as_deref().is_some_and(|source| !source.trim().is_empty())
            && !self.installed_version.trim().is_empty()
            && !self.installed_version.trim().eq_ignore_ascii_case("unknown")
            && self.available_version.as_deref().is_none_or(|version| {
                version.trim().is_empty() || version.trim().eq_ignore_ascii_case("unknown")
            })
    }

    pub fn update_kind(&self) -> UpdateKind {
        let Some(available) = self.available_version.as_deref() else {
            return UpdateKind::Unknown;
        };
        let Some(installed) = numeric_version(&self.installed_version) else {
            return UpdateKind::Unknown;
        };
        let Some(available) = numeric_version(available) else {
            return UpdateKind::Unknown;
        };

        let count = installed.len().max(available.len());
        for index in 0..count {
            let old = installed.get(index).copied().unwrap_or(0);
            let new = available.get(index).copied().unwrap_or(0);
            if old != new {
                return match index {
                    0 => UpdateKind::Major,
                    1 => UpdateKind::Minor,
                    _ => UpdateKind::Patch,
                };
            }
        }
        UpdateKind::Other
    }

    pub fn into_update_item(self) -> UpdateItem {
        let kind = self.update_kind().into();
        let state = if self.has_update() {
            UpdateState::Available
        } else if self.is_comparable() {
            UpdateState::Current
        } else {
            UpdateState::Unverifiable
        };
        let action = if self.can_update() {
            Some(UpdateAction::WingetUpgrade {
                package_id: self.id.clone(),
                version: self.available_version.clone().unwrap_or_default(),
            })
        } else {
            None
        };
        let detail = (state == UpdateState::Unverifiable).then(|| {
            if self.id.eq_ignore_ascii_case("CreativeTechnology.OpenAL") {
                "WinGet indique une version installée inconnue pour OpenAL ; par sécurité, Assistools masque la mise à jour."
                    .to_owned()
            } else {
                "La version installée n’est pas vérifiable avec WinGet ; par sécurité, Assistools masque la mise à jour."
                    .to_owned()
            }
        });
        UpdateItem {
            name: self.name,
            id: self.id,
            installed_version: self.installed_version,
            available_version: self.available_version,
            last_updated: self.last_updated,
            provider: UpdateProvider::Winget,
            kind,
            state,
            detail,
            action,
        }
    }
}
impl From<UpdateKind> for crate::maintenance::update_model::UpdateKind {
    fn from(value: UpdateKind) -> Self {
        match value {
            UpdateKind::Major => Self::Major,
            UpdateKind::Minor => Self::Minor,
            UpdateKind::Patch => Self::Patch,
            UpdateKind::Other => Self::Other,
            UpdateKind::Unknown => Self::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateKind {
    Major,
    Minor,
    Patch,
    Other,
    Unknown,
}

#[derive(Debug)]
pub enum WingetEvent {
    Log(LogEntry),
    Packages(Vec<InstalledPackage>),
    Progress { index: usize, total: usize, name: String },
    Finished { updated: usize, failed: usize, cancelled: bool, reboot_required: bool },
    Failed(String),
}
pub struct WingetTask {
    pub events: Receiver<WingetEvent>,
    cancel_requested: Arc<AtomicBool>,
}

impl WingetTask {
    pub fn scan_winget() -> Self {
        Self::spawn(move |sender, cancel| match scan_packages(sender, cancel) {
            Ok(packages) => {
                let _ = sender.send(WingetEvent::Packages(packages));
                let _ = sender.send(WingetEvent::Finished {
                    updated: 0,
                    failed: 0,
                    cancelled: cancel.load(Ordering::Acquire),
                    reboot_required: false,
                });
            }
            Err(error) if cancel.load(Ordering::Acquire) => {
                log(sender, LogLevel::Warning, "Analyse WinGet interrompue.");
                let _ = sender.send(WingetEvent::Finished {
                    updated: 0,
                    failed: 0,
                    cancelled: true,
                    reboot_required: false,
                });
                let _ = error;
            }
            Err(error) => {
                log(sender, LogLevel::Error, &error);
                let _ = sender.send(WingetEvent::Failed(error));
            }
        })
    }

    pub fn upgrade(packages: Vec<InstalledPackage>) -> Self {
        Self::spawn(move |sender, cancel| {
            let total = packages.len();
            let mut updated = 0;
            let mut failed = 0;
            let mut reboot_required = false;

            let executable = match find_winget_executable() {
                Ok(path) => path,
                Err(error) => {
                    log(sender, LogLevel::Error, &error);
                    let _ = sender.send(WingetEvent::Failed(error));
                    return;
                }
            };

            for (position, package) in packages.iter().enumerate() {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let index = position + 1;
                let _ =
                    sender.send(WingetEvent::Progress { index, total, name: package.name.clone() });
                log(
                    sender,
                    LogLevel::Info,
                    &format!(
                        "Mise à jour {index}/{total} : {} ({}), {} → {}.",
                        package.name,
                        package.id,
                        package.installed_version,
                        package.available_version.as_deref().unwrap_or("inconnue")
                    ),
                );

                match upgrade_package(&executable, package, sender, cancel) {
                    Ok(result) if result.exit_code == 0 => updated += 1,
                    Ok(result) => match result.exit_code {
                        0x8A15_0109 => {
                            updated += 1;
                            reboot_required = true;
                            log(
                                sender,
                                LogLevel::Warning,
                                &format!(
                                    "WinGet indique qu’un redémarrage est nécessaire pour terminer l’installation de {} (code 0x{:08X}).",
                                    package.name, result.exit_code
                                ),
                            );
                        }
                        0x8A15_010A => {
                            failed += 1;
                            reboot_required = true;
                            log(
                                sender,
                                LogLevel::Warning,
                                &format!(
                                    "WinGet n’a pas confirmé la mise à jour de {} et demande un redémarrage avant une nouvelle tentative (code 0x{:08X}).",
                                    package.name, result.exit_code
                                ),
                            );
                        }
                        0x8A15_010B => {
                            updated += 1;
                            reboot_required = true;
                            log(
                                sender,
                                LogLevel::Warning,
                                &format!(
                                    "WinGet indique qu’un redémarrage a déjà été lancé pour terminer l’installation de {} (code 0x{:08X}).",
                                    package.name, result.exit_code
                                ),
                            );
                        }
                        _ => failed += 1,
                    },
                    Err(error) if cancel.load(Ordering::Acquire) => {
                        log(sender, LogLevel::Warning, "Arrêt demandé pendant l'opération WinGet.");
                        let _ = error;
                        break;
                    }
                    Err(error) => {
                        failed += 1;
                        log(sender, LogLevel::Error, &error);
                    }
                }
            }

            let cancelled = cancel.load(Ordering::Acquire);
            let _ =
                sender.send(WingetEvent::Finished { updated, failed, cancelled, reboot_required });
        })
    }

    fn spawn<F>(work: F) -> Self
    where
        F: FnOnce(&Sender<WingetEvent>, &AtomicBool) + Send + 'static,
    {
        let (sender, events) = mpsc::channel();
        let cancel_requested = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel_requested);
        thread::spawn(move || work(&sender, &worker_cancel));
        Self { events, cancel_requested }
    }

    pub fn request_stop(&self) {
        self.cancel_requested.store(true, Ordering::Release);
    }
}

fn scan_packages(
    sender: &Sender<WingetEvent>,
    cancel: &AtomicBool,
) -> Result<Vec<InstalledPackage>, String> {
    const SOURCE: &str = "winget";
    log(sender, LogLevel::Info, "Analyse des logiciels installés via WinGet (source winget).");
    let executable = find_winget_executable()?;
    let mut arguments = vec![
        "list".to_owned(),
        "--accept-source-agreements".to_owned(),
        "--disable-interactivity".to_owned(),
        "--output-locale".to_owned(),
        "en-US".to_owned(),
        "--verbose-logs".to_owned(),
    ];
    arguments.extend(["--source".to_owned(), SOURCE.to_owned()]);
    let mut result = run_command(&executable, &arguments, sender, cancel)?;
    if result.exit_code != 0 && rejects_output_locale(&result) {
        log(
            sender,
            LogLevel::Warning,
            "Cette version de WinGet ne reconnaît pas --output-locale ; nouvelle tentative avec la langue système.",
        );
        arguments.retain(|argument| argument != "--output-locale" && argument != "en-US");
        result = run_command(&executable, &arguments, sender, cancel)?;
    }
    if result.exit_code != 0 {
        return Err(format!(
            "winget list s'est terminé avec le code {} (0x{:08X}). Consultez les lignes WinGet précédentes dans le journal.",
            result.exit_code, result.exit_code
        ));
    }

    let output = if result.stdout.trim().is_empty() { &result.stderr } else { &result.stdout };
    let mut packages = parse_list_output(output, SOURCE)?;
    let registry_entries = installed_registry_entries();
    let firefox_before = packages.iter().filter(|package| is_firefox_package(&package.id)).count();
    filter_firefox_channels_by_installed_version(&mut packages, &registry_entries);
    label_firefox_channels(&mut packages);
    let firefox_after = packages.iter().filter(|package| is_firefox_package(&package.id)).count();
    if firefox_after < firefox_before {
        log(
            sender,
            LogLevel::Info,
            &format!(
                "WinGet a proposé {firefox_before} canaux Firefox; les entrées ambiguës sont gardées visibles faute de preuve locale suffisante."
            ),
        );
    }
    attach_install_dates(&mut packages, &registry_entries);
    Ok(packages)
}

fn upgrade_package(
    executable: &PathBuf,
    package: &InstalledPackage,
    sender: &Sender<WingetEvent>,
    cancel: &AtomicBool,
) -> Result<ProcessResult, String> {
    if !package.can_update() {
        return Err(format!(
            "Mise à jour ignorée : ID, source ou version cible absent pour {}.",
            package.name
        ));
    }
    let arguments = vec![
        "upgrade".to_owned(),
        "--id".to_owned(),
        package.id.clone(),
        "--exact".to_owned(),
        "--source".to_owned(),
        package.source.clone().unwrap_or_default(),
        "--version".to_owned(),
        package.available_version.clone().unwrap_or_default(),
        "--accept-source-agreements".to_owned(),
        "--accept-package-agreements".to_owned(),
        "--disable-interactivity".to_owned(),
        "--silent".to_owned(),
        "--verbose-logs".to_owned(),
    ];
    let result = run_command(executable, &arguments, sender, cancel)?;
    if result.exit_code != 0 {
        log(
            sender,
            if is_reboot_related_exit(result.exit_code) {
                LogLevel::Warning
            } else {
                LogLevel::Error
            },
            &format!(
                "Résultat WinGet pour {} : code {} (0x{:08X}) après {:.1} s.",
                package.name,
                result.exit_code,
                result.exit_code,
                result.duration.as_secs_f64()
            ),
        );
    }
    Ok(result)
}

fn run_command(
    executable: &PathBuf,
    arguments: &[String],
    sender: &Sender<WingetEvent>,
    cancel: &AtomicBool,
) -> Result<ProcessResult, String> {
    let display_arguments =
        arguments.iter().map(|argument| format!("{argument:?}")).collect::<Vec<_>>().join(" ");
    log(
        sender,
        LogLevel::Info,
        &format!("Commande : {} {display_arguments}", executable.display()),
    );
    let spec = arguments
        .iter()
        .fold(ProcessSpec::new(executable.clone()), |spec, argument| spec.arg(argument.as_str()));
    let runner = WindowsProcessRunner::new();
    let result = runner.run_streaming(&spec, |line| log(sender, LogLevel::Info, &line), cancel);
    match result {
        Ok(result) => {
            log(
                sender,
                if result.exit_code == 0 {
                    LogLevel::Success
                } else if is_reboot_related_exit(result.exit_code) {
                    LogLevel::Warning
                } else {
                    LogLevel::Error
                },
                &format!(
                    "Fin de commande : code {}, durée {:.1} s.",
                    result.exit_code,
                    result.duration.as_secs_f64()
                ),
            );
            Ok(result)
        }
        Err(error) => Err(format!("Impossible d'exécuter WinGet : {error}")),
    }
}

fn is_reboot_related_exit(exit_code: u32) -> bool {
    matches!(exit_code, 0x8A15_0109..=0x8A15_010B)
}

fn find_winget_executable() -> Result<PathBuf, String> {
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        let alias = PathBuf::from(local_app_data).join("Microsoft\\WindowsApps\\winget.exe");
        if alias.is_file() {
            return Ok(alias);
        }
    }

    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        let windows_apps = PathBuf::from(program_files).join("WindowsApps");
        if let Ok(entries) = std::fs::read_dir(windows_apps) {
            let mut candidates = entries
                .flatten()
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("Microsoft.DesktopAppInstaller_")
                })
                .map(|entry| entry.path().join("winget.exe"))
                .filter(|path| path.is_file())
                .collect::<Vec<_>>();
            candidates.sort();
            if let Some(path) = candidates.pop() {
                return Ok(path);
            }
        }
    }

    Err(
        "WinGet est introuvable. Vérifiez que le composant App Installer est installé et enregistré pour cet utilisateur.".to_owned(),
    )
}

fn rejects_output_locale(result: &ProcessResult) -> bool {
    const INVALID_COMMAND_LINE_ARGUMENTS: u32 = 0x8A15_0002;
    if result.exit_code == INVALID_COMMAND_LINE_ARGUMENTS {
        return true;
    }

    let output = format!("{}\n{}", result.stdout, result.stderr).to_ascii_lowercase();
    output.contains("--output-locale")
        && ["unknown argument", "unknown option", "unrecognized", "unexpected argument"]
            .iter()
            .any(|marker| output.contains(marker))
}

fn parse_list_output(output: &str, fallback_source: &str) -> Result<Vec<InstalledPackage>, String> {
    let lines = output.lines().collect::<Vec<_>>();
    let Some((header_index, header, columns)) = lines
        .iter()
        .enumerate()
        .find_map(|(index, line)| parse_header(line).map(|columns| (index, *line, columns)))
    else {
        let normalized = output.trim().to_ascii_lowercase();
        if normalized.contains("no installed package found")
            || normalized.contains("aucun package install")
            || normalized.contains("aucun paquet install")
        {
            return Ok(Vec::new());
        }
        return Err(
            "Le tableau renvoyé par winget list n'a pas le format attendu. Le journal contient la sortie brute de WinGet.".to_owned(),
        );
    };

    let separator_index = lines
        .iter()
        .enumerate()
        .skip(header_index + 1)
        .find(|(_, line)| line.chars().filter(|character| *character == '-').count() >= 3)
        .map(|(index, _)| index)
        .ok_or_else(|| "La séparation des colonnes WinGet est absente.".to_owned())?;
    let _ = header;

    let mut packages = Vec::new();
    for line in lines.iter().skip(separator_index + 1) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.to_ascii_lowercase().starts_with("found ") {
            continue;
        }
        let name = table_cell(line, 0, Some(columns.id));
        let id = table_cell(line, columns.id, Some(columns.version));
        let installed_version = table_cell(line, columns.version, columns.next_after_version());
        if id.is_empty() || name.is_empty() {
            continue;
        }
        let available_version = columns
            .available
            .map(|start| table_cell(line, start, columns.next_after_available()))
            .filter(|value| !value.is_empty());
        let source = columns
            .source
            .map(|start| table_cell(line, start, None))
            .filter(|value| !value.is_empty())
            .or_else(|| Some(fallback_source.to_owned()));
        packages.push(InstalledPackage {
            name,
            id,
            installed_version,
            available_version,
            last_updated: None,
            source,
        });
    }
    Ok(packages)
}

#[derive(Clone, Copy)]
struct TableColumns {
    id: usize,
    version: usize,
    available: Option<usize>,
    source: Option<usize>,
}

impl TableColumns {
    fn next_after_version(self) -> Option<usize> {
        [self.available, self.source].into_iter().flatten().min()
    }

    fn next_after_available(self) -> Option<usize> {
        self.source
    }
}

fn parse_header(header: &str) -> Option<TableColumns> {
    let mut starts = Vec::new();
    let mut in_word = false;
    let mut word_start = 0;
    for (character_index, character) in header.chars().enumerate() {
        if character.is_whitespace() {
            if in_word {
                starts.push((word_start, character_index));
                in_word = false;
            }
        } else if !in_word {
            word_start = character_index;
            in_word = true;
        }
    }
    if in_word {
        starts.push((word_start, header.chars().count()));
    }

    let mut id = None;
    let mut version = None;
    let mut available = None;
    let mut source = None;
    for (start, end) in starts {
        let token = header.chars().skip(start).take(end - start).collect::<String>();
        match token.to_ascii_lowercase().as_str() {
            "id" | "identifier" | "identifiant" | "identificateur" => id = Some(start),
            "version" => {
                if version.is_none() {
                    version = Some(start);
                }
            }
            "available" | "disponible" | "verfügbar" | "disponibile" | "disponível" => {
                available = Some(start)
            }
            "source" | "origine" => source = Some(start),
            _ => {}
        }
    }
    Some(TableColumns { id: id?, version: version?, available, source })
}

fn table_cell(line: &str, start: usize, end: Option<usize>) -> String {
    let characters = line.chars().collect::<Vec<_>>();
    if start >= characters.len() {
        return String::new();
    }
    let end = end.unwrap_or(characters.len()).min(characters.len());
    characters[start.min(end)..end].iter().collect::<String>().trim().to_owned()
}

#[derive(Clone, Debug)]
struct RegistryInstallEntry {
    display_name: String,
    display_version: Option<String>,
    install_date: Option<NaiveDate>,
    install_location: Option<String>,
    uninstall_string: Option<String>,
    display_icon: Option<String>,
}

fn attach_install_dates(packages: &mut [InstalledPackage], entries: &[RegistryInstallEntry]) {
    for package in packages {
        package.last_updated = select_install_date(package, entries);
    }
}

fn is_firefox_package(id: &str) -> bool {
    id.eq_ignore_ascii_case("Mozilla.Firefox") || id.eq_ignore_ascii_case("Mozilla.Firefox.ESR")
}

fn is_firefox_registry_entry(entry: &RegistryInstallEntry) -> bool {
    let name = normalize_package_name(&entry.display_name);
    name.starts_with("mozillafirefox") || name.starts_with("firefox")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FirefoxUpdateChannel {
    Release,
    Esr,
}

fn firefox_package_channel(id: &str) -> Option<FirefoxUpdateChannel> {
    if id.eq_ignore_ascii_case("Mozilla.Firefox.ESR") {
        Some(FirefoxUpdateChannel::Esr)
    } else if id.eq_ignore_ascii_case("Mozilla.Firefox") {
        Some(FirefoxUpdateChannel::Release)
    } else {
        None
    }
}

fn filter_firefox_channels_by_installed_version(
    packages: &mut Vec<InstalledPackage>,
    registry_entries: &[RegistryInstallEntry],
) {
    let installed_channels = registry_entries
        .iter()
        .filter(|entry| is_firefox_registry_entry(entry))
        .filter_map(|entry| {
            let channel = firefox_registry_channel(entry)?;
            Some((channel, entry.display_version.as_deref()))
        })
        .collect::<Vec<_>>();
    if installed_channels.is_empty() {
        // The channel cannot be proven from registry metadata on every install. Keep WinGet's
        // exact package IDs visible rather than making an installed Firefox disappear.
        return;
    }

    let original = packages.clone();
    packages.retain(|package| {
        let Some(channel) = firefox_package_channel(&package.id) else { return true };
        let matching_channel = installed_channels
            .iter()
            .filter(|(installed, _)| *installed == channel)
            .collect::<Vec<_>>();
        if matching_channel.is_empty() {
            return false;
        }
        let versioned =
            matching_channel.iter().filter_map(|(_, version)| *version).collect::<Vec<_>>();
        versioned.is_empty()
            || versioned.iter().any(|version| versions_match(version, &package.installed_version))
    });
    if original.iter().any(|package| is_firefox_package(&package.id))
        && packages.iter().all(|package| !is_firefox_package(&package.id))
    {
        // Registry display versions are not always formatted like WinGet's version column.
        // If that prevents a match, preserve Firefox entries rather than filtering every channel.
        packages.extend(original.into_iter().filter(|package| is_firefox_package(&package.id)));
    }
}

fn firefox_registry_channel(entry: &RegistryInstallEntry) -> Option<FirefoxUpdateChannel> {
    let install_directory = firefox_install_directory(entry);
    let has_install_path = entry
        .install_location
        .as_deref()
        .map(|value| PathBuf::from(expand_environment_variables(value.trim())))
        .is_some_and(|path| path.is_absolute())
        || [entry.uninstall_string.as_deref(), entry.display_icon.as_deref()]
            .into_iter()
            .flatten()
            .filter_map(executable_from_command)
            .any(|path| path.is_absolute());

    if has_install_path && install_directory.is_none() {
        return None;
    }
    if let Some(directory) = &install_directory {
        if let Some(channel) = read_firefox_update_channel(directory) {
            return channel;
        }
    }

    let identity = format!(
        "{} {}",
        entry.display_name,
        install_directory.as_deref().unwrap_or_else(|| Path::new("")).display()
    );
    infer_firefox_update_channel(&identity)
}

fn infer_firefox_update_channel(identity: &str) -> Option<FirefoxUpdateChannel> {
    let normalized = normalize_package_name(identity);
    if !normalized.contains("firefox") {
        return None;
    }
    if ["beta", "developer", "devedition", "nightly", "aurora"]
        .iter()
        .any(|marker| normalized.contains(marker))
    {
        return None;
    }
    if normalized.contains("esr") {
        Some(FirefoxUpdateChannel::Esr)
    } else if normalized.contains("mozillafirefox") {
        Some(FirefoxUpdateChannel::Release)
    } else {
        None
    }
}

fn read_firefox_update_channel(install_directory: &Path) -> Option<Option<FirefoxUpdateChannel>> {
    let path = install_directory.join("defaults\\pref\\channel-prefs.js");
    let content = std::fs::read_to_string(path).ok()?;
    for line in content.lines() {
        let Some((_, value)) = line.split_once("app.update.channel") else { continue };
        let Some((_, value)) = value.split_once(',') else { continue };
        let value = value.trim();
        let quote = value.chars().next()?;
        if quote != '\'' && quote != '"' {
            continue;
        }
        let channel = value[quote.len_utf8()..].split(quote).next()?.trim().to_ascii_lowercase();
        return Some(match channel.as_str() {
            "release" => Some(FirefoxUpdateChannel::Release),
            "esr" => Some(FirefoxUpdateChannel::Esr),
            _ => None,
        });
    }
    None
}

fn firefox_install_directory(entry: &RegistryInstallEntry) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(location) = entry.install_location.as_deref() {
        let location = expand_environment_variables(location.trim());
        if !location.is_empty() {
            candidates.push(PathBuf::from(location));
        }
    }
    for command in
        [entry.uninstall_string.as_deref(), entry.display_icon.as_deref()].into_iter().flatten()
    {
        if let Some(executable) = executable_from_command(command) {
            candidates.push(executable);
        }
    }

    for candidate in candidates {
        if candidate.join("firefox.exe").is_file() {
            return Some(candidate);
        }
        if candidate.file_name().is_some_and(|name| name.eq_ignore_ascii_case("firefox.exe")) {
            if let Some(directory) =
                candidate.parent().filter(|path| path.join("firefox.exe").is_file())
            {
                return Some(directory.to_path_buf());
            }
        }
        if let Some(parent) = candidate.parent() {
            if parent.join("firefox.exe").is_file() {
                return Some(parent.to_path_buf());
            }
            if let Some(install_root) = parent.parent() {
                if install_root.join("firefox.exe").is_file() {
                    return Some(install_root.to_path_buf());
                }
            }
        }
    }
    None
}

fn executable_from_command(command: &str) -> Option<PathBuf> {
    let command = expand_environment_variables(command.trim());
    let executable = if let Some(quoted) = command.strip_prefix('"') {
        quoted.split_once('"')?.0
    } else {
        command.split_whitespace().next()?.trim_end_matches(',')
    };
    let executable = executable.split(',').next()?.trim();
    (!executable.is_empty()).then(|| PathBuf::from(executable))
}

fn expand_environment_variables(value: &str) -> String {
    let mut expanded = String::with_capacity(value.len());
    let mut remaining = value;
    while let Some(start) = remaining.find('%') {
        expanded.push_str(&remaining[..start]);
        let after_start = &remaining[start + 1..];
        let Some(end) = after_start.find('%') else {
            expanded.push_str(&remaining[start..]);
            return expanded;
        };
        let variable = &after_start[..end];
        if let Ok(value) = std::env::var(variable) {
            expanded.push_str(&value);
        } else {
            expanded.push('%');
            expanded.push_str(variable);
            expanded.push('%');
        }
        remaining = &after_start[end + 1..];
    }
    expanded.push_str(remaining);
    expanded
}

fn label_firefox_channels(packages: &mut [InstalledPackage]) {
    for package in packages {
        if package.id.eq_ignore_ascii_case("Mozilla.Firefox.ESR") {
            package.name = "Mozilla Firefox ESR".to_owned();
        } else if package.id.eq_ignore_ascii_case("Mozilla.Firefox") {
            package.name = "Mozilla Firefox (standard)".to_owned();
        }
    }
}

#[cfg(windows)]
fn installed_registry_entries() -> Vec<RegistryInstallEntry> {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegEnumKeyExW,
        RegOpenKeyExW,
    };

    let roots: [(HKEY, &str); 3] = [
        (HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
        (HKEY_LOCAL_MACHINE, "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
        (
            HKEY_LOCAL_MACHINE,
            "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        ),
    ];
    let mut entries = Vec::new();

    for (root, path) in roots {
        let path = wide_null(path);
        let mut uninstall_key: HKEY = null_mut();
        if unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, KEY_READ, &mut uninstall_key) } != 0 {
            continue;
        }

        for index in 0..4096 {
            let mut child_name = [0u16; 512];
            let mut child_name_len = child_name.len() as u32;
            let result = unsafe {
                RegEnumKeyExW(
                    uninstall_key,
                    index,
                    child_name.as_mut_ptr(),
                    &mut child_name_len,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            if result != 0 {
                break;
            }

            let child_path =
                wide_null(&String::from_utf16_lossy(&child_name[..child_name_len as usize]));
            let mut child_key: HKEY = null_mut();
            if unsafe {
                RegOpenKeyExW(uninstall_key, child_path.as_ptr(), 0, KEY_READ, &mut child_key)
            } != 0
            {
                continue;
            }

            let display_name = registry_string(child_key, "DisplayName");
            if let Some(display_name) = display_name {
                let display_version = registry_string(child_key, "DisplayVersion");
                let install_location = registry_string(child_key, "InstallLocation");
                let uninstall_string = registry_string(child_key, "UninstallString");
                let display_icon = registry_string(child_key, "DisplayIcon");
                let install_date = registry_string(child_key, "InstallDate")
                    .as_deref()
                    .and_then(parse_install_date);
                entries.push(RegistryInstallEntry {
                    display_name,
                    display_version,
                    install_date,
                    install_location,
                    uninstall_string,
                    display_icon,
                });
            }
            unsafe { RegCloseKey(child_key) };
        }

        unsafe { RegCloseKey(uninstall_key) };
    }

    entries
}

#[cfg(not(windows))]
fn installed_registry_entries() -> Vec<RegistryInstallEntry> {
    Vec::new()
}

#[cfg(windows)]
fn wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn registry_string(key: windows_sys::Win32::System::Registry::HKEY, name: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{REG_EXPAND_SZ, REG_SZ, RegQueryValueExW};

    let name = wide_null(name);
    let mut value_type = 0;
    let mut byte_count = 0;
    let query_result = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            null_mut(),
            &mut value_type,
            std::ptr::null_mut(),
            &mut byte_count,
        )
    };
    if query_result != 0 || !matches!(value_type, REG_SZ | REG_EXPAND_SZ) || byte_count < 2 {
        return None;
    }

    let mut buffer = vec![0u16; (byte_count as usize).div_ceil(2)];
    let query_result = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            null_mut(),
            &mut value_type,
            buffer.as_mut_ptr().cast::<u8>(),
            &mut byte_count,
        )
    };
    if query_result != 0 {
        return None;
    }
    let end = buffer.iter().position(|character| *character == 0).unwrap_or(buffer.len());
    String::from_utf16(&buffer[..end]).ok()
}

fn parse_install_date(value: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(value.trim(), "%Y%m%d").ok()
}

fn select_install_date(
    package: &InstalledPackage,
    entries: &[RegistryInstallEntry],
) -> Option<NaiveDate> {
    let package_name = normalize_package_name(&package.name);
    let exact = entries
        .iter()
        .filter(|entry| normalize_package_name(&entry.display_name) == package_name)
        .collect::<Vec<_>>();
    let candidates = if exact.is_empty() {
        let fuzzy = entries
            .iter()
            .filter(|entry| {
                let name = normalize_package_name(&entry.display_name);
                let shorter = name.len().min(package_name.len());
                shorter >= 6 && (name.starts_with(&package_name) || package_name.starts_with(&name))
            })
            .collect::<Vec<_>>();
        if fuzzy.len() == 1 { fuzzy } else { Vec::new() }
    } else {
        exact
    };

    let version_matches = candidates
        .iter()
        .filter(|entry| {
            entry
                .display_version
                .as_deref()
                .is_some_and(|version| versions_match(version, &package.installed_version))
        })
        .copied()
        .collect::<Vec<_>>();
    let candidates = if version_matches.is_empty() { candidates } else { version_matches };
    candidates.iter().filter_map(|entry| entry.install_date).max()
}

fn normalize_package_name(value: &str) -> String {
    value.chars().filter(char::is_ascii_alphanumeric).flat_map(char::to_lowercase).collect()
}

fn versions_match(left: &str, right: &str) -> bool {
    let left = left.trim();
    let right = right.trim();
    left.eq_ignore_ascii_case(right)
        || left.strip_prefix(right).is_some_and(|suffix| suffix.starts_with('.'))
        || right.strip_prefix(left).is_some_and(|suffix| suffix.starts_with('.'))
}

fn numeric_version(version: &str) -> Option<Vec<u64>> {
    let value = version.trim().trim_start_matches(['v', 'V']);
    let core = value.split(['-', '+']).next()?;
    let parts = core.split('.').collect::<Vec<_>>();
    if parts.is_empty()
        || parts
            .iter()
            .any(|part| part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return None;
    }
    parts.into_iter().map(|part| part.parse::<u64>().ok()).collect()
}
fn log(sender: &Sender<WingetEvent>, level: LogLevel, message: &str) {
    let _ = sender.send(WingetEvent::Log(LogEntry::new(level, LogSource::Winget, message)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_openal_version_is_never_offered_as_a_verified_update() {
        let package = InstalledPackage {
            name: "OpenAL".to_owned(),
            id: "CreativeTechnology.OpenAL".to_owned(),
            installed_version: "Unknown".to_owned(),
            available_version: Some("1.1".to_owned()),
            last_updated: None,
            source: Some("winget".to_owned()),
        };

        let item = package.into_update_item();

        assert_eq!(item.state, UpdateState::Unverifiable);
        assert!(!item.has_update());
        assert!(!item.can_update());
        assert!(item.action.is_none());
        assert!(item.detail.as_deref().is_some_and(|detail| detail.contains("sécurité")));
    }

    #[test]
    fn install_date_matches_registry_name_and_version() {
        let package = InstalledPackage {
            name: "Nextcloud Desktop".to_owned(),
            id: "Nextcloud.NextcloudDesktop".to_owned(),
            installed_version: "35.0.5".to_owned(),
            available_version: None,
            last_updated: None,
            source: Some("winget".to_owned()),
        };
        let entries = [RegistryInstallEntry {
            display_name: "Nextcloud".to_owned(),
            display_version: Some("35.0.5.20261130".to_owned()),
            install_date: Some(NaiveDate::from_ymd_opt(2026, 11, 30).unwrap()),
            install_location: None,
            uninstall_string: None,
            display_icon: None,
        }];

        assert_eq!(select_install_date(&package, &entries), parse_install_date("20261130"));
    }

    #[test]
    fn malformed_install_date_is_ignored() {
        assert_eq!(parse_install_date("20261340"), None);
    }
}
