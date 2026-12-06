use std::{
    collections::HashSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::Duration,
};

use crate::{
    maintenance::{
        update_model::{UpdateAction, UpdateItem, UpdateState},
        winget::{InstalledPackage, WingetEvent, WingetTask},
    },
    models::{LogEntry, LogLevel, LogSource},
};

#[derive(Debug)]
pub enum UpdateEvent {
    Log(LogEntry),
    Items(Vec<UpdateItem>),
    Progress { index: usize, total: usize, percent: Option<f32>, name: String },
    Finished { updated: usize, failed: usize, cancelled: bool, reboot_required: bool },
}

pub struct UpdateTask {
    pub events: Receiver<UpdateEvent>,
    cancel_requested: Arc<AtomicBool>,
}

impl UpdateTask {
    pub fn scan() -> Self {
        Self::spawn(|sender, cancel| {
            let scan = scan_winget(sender, cancel);
            if cancel.load(Ordering::Acquire) {
                let _ = sender.send(UpdateEvent::Finished {
                    updated: 0,
                    failed: 0,
                    cancelled: true,
                    reboot_required: false,
                });
            } else {
                let _ = sender.send(UpdateEvent::Items(scan.items));
                let _ = sender.send(UpdateEvent::Finished {
                    updated: 0,
                    failed: 0,
                    cancelled: false,
                    reboot_required: false,
                });
            }
        })
    }

    pub fn upgrade(items: Vec<UpdateItem>) -> Self {
        Self::spawn(move |sender, cancel| {
            let total = items.len();
            let mut completed = Vec::new();
            let mut failed = 0;
            let mut reboot_required = false;

            for (position, item) in items.iter().enumerate() {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let index = position + 1;
                let _ = sender.send(UpdateEvent::Progress {
                    index,
                    total,
                    percent: None,
                    name: item.name.clone(),
                });
                let version_detail = item
                    .available_version
                    .as_deref()
                    .map(|version| format!("{} → {version}", item.installed_version))
                    .unwrap_or_else(|| "version cible inconnue".to_owned());
                log(
                    sender,
                    LogLevel::Info,
                    format!(
                        "Mise à jour {index}/{total} · WinGet · {} : {version_detail}.",
                        item.name
                    ),
                );

                match apply_item(item, sender, cancel) {
                    Ok((success, reboot)) => {
                        reboot_required |= reboot;
                        if success {
                            completed.push((item.clone(), reboot));
                        } else {
                            failed += 1;
                        }
                    }
                    Err(error) if cancel.load(Ordering::Acquire) => {
                        log(sender, LogLevel::Warning, format!("Opération annulée : {error}"));
                        break;
                    }
                    Err(error) => {
                        failed += 1;
                        log(
                            sender,
                            LogLevel::Error,
                            format!("Échec WinGet pour {} : {error}", item.name),
                        );
                    }
                }
            }

            let cancelled = cancel.load(Ordering::Acquire);
            let mut updated = 0;
            if !cancelled && !completed.is_empty() {
                log(
                    sender,
                    LogLevel::Info,
                    "Vérification des résultats par une nouvelle analyse de la source winget…",
                );
                let latest = scan_winget(sender, cancel);
                let still_pending =
                    latest.items.iter().map(UpdateItem::selection_key).collect::<HashSet<_>>();
                for (item, item_reboot_required) in completed {
                    if !latest.verified {
                        failed += 1;
                        log(
                            sender,
                            LogLevel::Error,
                            format!(
                                "Résultat non confirmé : la source winget n’a pas pu être réinterrogée après l’action pour {}.",
                                item.name
                            ),
                        );
                    } else if still_pending.contains(&item.selection_key()) && item_reboot_required
                    {
                        updated += 1;
                        log(
                            sender,
                            LogLevel::Success,
                            format!(
                                "Installation confirmée : {} reste en attente du redémarrage final.",
                                item.name
                            ),
                        );
                    } else if still_pending.contains(&item.selection_key()) {
                        failed += 1;
                        log(
                            sender,
                            LogLevel::Error,
                            format!(
                                "Résultat non confirmé : {} apparaît encore comme mise à jour disponible après actualisation.",
                                item.name
                            ),
                        );
                    } else {
                        updated += 1;
                        log(
                            sender,
                            LogLevel::Success,
                            format!("Résultat confirmé après actualisation : {}.", item.name),
                        );
                    }
                }
                let _ = sender.send(UpdateEvent::Items(latest.items));
            }

            log(
                sender,
                if failed == 0 { LogLevel::Success } else { LogLevel::Warning },
                format!(
                    "Bilan des mises à jour suivies par WinGet : {updated} confirmée(s), {failed} échec(s){}.",
                    if reboot_required { " · un redémarrage peut être requis" } else { "" }
                ),
            );
            let _ =
                sender.send(UpdateEvent::Finished { updated, failed, cancelled, reboot_required });
        })
    }

    fn spawn<F>(work: F) -> Self
    where
        F: FnOnce(&Sender<UpdateEvent>, &AtomicBool) + Send + 'static,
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

struct ScanResults {
    items: Vec<UpdateItem>,
    verified: bool,
}

fn scan_winget(sender: &Sender<UpdateEvent>, cancel: &AtomicBool) -> ScanResults {
    const SOURCE: &str = "winget";
    log(sender, LogLevel::Info, format!("Analyse de la source {SOURCE}…"));
    let task = WingetTask::scan_winget();
    let mut packages = None;
    let mut error = None;

    loop {
        if cancel.load(Ordering::Acquire) {
            task.request_stop();
            break;
        }
        let event = match task.events.recv_timeout(Duration::from_millis(100)) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        match event {
            WingetEvent::Log(entry) => forward_log(sender, entry),
            WingetEvent::Packages(found) => packages = Some(found),
            WingetEvent::Finished { cancelled, .. } => {
                if cancelled {
                    task.request_stop();
                    break;
                }
                break;
            }
            WingetEvent::Failed(message) => {
                error = Some(message);
                break;
            }
            WingetEvent::Progress { .. } => {}
        }
    }

    if cancel.load(Ordering::Acquire) {
        return ScanResults { items: Vec::new(), verified: false };
    }
    if let Some(error) = error {
        log(sender, LogLevel::Warning, format!("Source {SOURCE} ignorée : {error}"));
        return ScanResults { items: Vec::new(), verified: false };
    }
    let Some(packages) = packages else {
        log(sender, LogLevel::Warning, format!("Source {SOURCE} sans résultat exploitable."));
        return ScanResults { items: Vec::new(), verified: false };
    };

    log(
        sender,
        LogLevel::Success,
        format!("Source {SOURCE} : {} entrée(s) retournée(s).", packages.len()),
    );
    let items = packages
        .into_iter()
        .map(|package| {
            let item = package.into_update_item();
            log_scan_item(sender, &item);
            item
        })
        .collect();
    ScanResults { items, verified: true }
}

fn log_scan_item(sender: &Sender<UpdateEvent>, item: &UpdateItem) {
    let state = match item.state {
        UpdateState::Available if item.can_update() => "mise à jour vérifiable et sélectionnable",
        UpdateState::Available => "mise à jour détectée, action masquée par sécurité",
        UpdateState::Current => "aucune mise à jour détectée",
        UpdateState::Unverifiable => {
            "version installée non vérifiable, mise à jour masquée par sécurité"
        }
    };
    let target_version = item.available_version.as_deref().unwrap_or("non fournie");
    let last_updated = item.last_updated.map_or_else(
        || " · InstallDate du registre : non renseignée, tri secondaire par nom".to_owned(),
        |date| format!(" · InstallDate du registre : {}", date.format("%Y-%m-%d")),
    );
    let detail =
        item.detail.as_deref().map(|detail| format!(" · Détail : {detail}")).unwrap_or_default();
    log(
        sender,
        LogLevel::Info,
        format!(
            "Résultat WinGet : {} · ID {} · version {} → {} · {}{}{}.",
            item.name, item.id, item.installed_version, target_version, state, last_updated, detail
        ),
    );
}

fn apply_item(
    item: &UpdateItem,
    sender: &Sender<UpdateEvent>,
    cancel: &AtomicBool,
) -> Result<(bool, bool), String> {
    let UpdateAction::WingetUpgrade { package_id, version } = item
        .action
        .as_ref()
        .ok_or_else(|| "aucune action vérifiable n’est associée à cette entrée".to_owned())?;

    let package = InstalledPackage {
        name: item.name.clone(),
        id: package_id.clone(),
        installed_version: item.installed_version.clone(),
        available_version: Some(version.clone()),
        last_updated: item.last_updated,
        source: Some("winget".to_owned()),
    };
    let task = WingetTask::upgrade(vec![package]);
    loop {
        if cancel.load(Ordering::Acquire) {
            task.request_stop();
        }
        let event = match task.events.recv_timeout(Duration::from_millis(100)) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Ok((false, false)),
        };
        match event {
            WingetEvent::Log(entry) => forward_log(sender, entry),
            WingetEvent::Progress { index, total, name } => {
                let _ = sender.send(UpdateEvent::Progress { index, total, percent: None, name });
            }
            WingetEvent::Finished { updated, failed, cancelled, reboot_required } => {
                return Ok((updated == 1 && failed == 0 && !cancelled, reboot_required));
            }
            WingetEvent::Failed(error) => return Err(error),
            WingetEvent::Packages(_) => {}
        }
    }
}

fn forward_log(sender: &Sender<UpdateEvent>, entry: LogEntry) {
    let _ = sender.send(UpdateEvent::Log(entry));
}

fn log(sender: &Sender<UpdateEvent>, level: LogLevel, message: impl Into<String>) {
    let _ = sender.send(UpdateEvent::Log(LogEntry::new(level, LogSource::Updates, message)));
}
