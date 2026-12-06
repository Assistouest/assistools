use super::{
    platform,
    scan::{ScanResult, ScannedFile, ScannedTimestamps},
    sources::BackupSource,
    verify,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{Cursor, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug)]
pub struct CreateProgress {
    pub phase: &'static str,
    pub done: u64,
    pub total: u64,
    pub bytes_per_second: f64,
    pub remaining: Option<Duration>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CompressionMode {
    #[default]
    Deflate,
    Stored,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CompressionSpeed {
    #[default]
    Fast,
    Balanced,
    Maximum,
}

impl CompressionSpeed {
    fn deflate_level(self) -> i64 {
        match self {
            Self::Fast => 1,
            Self::Balanced => 6,
            Self::Maximum => 9,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompressionSettings {
    pub mode: CompressionMode,
    pub speed: CompressionSpeed,
}

pub struct CreateReport {
    pub path: PathBuf,
    pub files: usize,
    pub total_bytes: u64,
    pub verified: bool,
}

/// Writes only a new destination; a partial archive is never reported as complete.
#[cfg(test)]
pub fn create_archive(
    destination: &Path,
    sources: &[BackupSource],
    scan: ScanResult,
    progress: impl FnMut(CreateProgress),
) -> Result<CreateReport, String> {
    create_archive_cancellable(
        destination,
        sources,
        scan,
        &[],
        &AtomicBool::new(false),
        CompressionSettings::default(),
        true,
        progress,
    )
}

pub fn create_archive_cancellable(
    destination: &Path,
    sources: &[BackupSource],
    scan: ScanResult,
    excluded_roots: &[PathBuf],
    cancelled: &AtomicBool,
    compression: CompressionSettings,
    verify_after_creation: bool,
    mut progress: impl FnMut(CreateProgress),
) -> Result<CreateReport, String> {
    if cancelled.load(Ordering::Acquire) || scan.cancelled {
        return Err("Sauvegarde annulée".to_owned());
    }
    let parent = destination.parent().ok_or("Destination invalide")?;
    let canonical_parent = fs::canonicalize(parent)
        .map_err(|e| format!("Dossier de destination inaccessible : {e}"))?;
    let destination_is_excluded = excluded_roots.iter().any(|path| {
        fs::canonicalize(path).ok().is_some_and(|root| path_is_within(&canonical_parent, &root))
    });
    for source in sources.iter().filter(|s| s.selected) {
        let root = fs::canonicalize(&source.path)
            .map_err(|e| format!("Dossier source inaccessible {} : {e}", source.path.display()))?;
        if !destination_is_excluded && path_is_within(&canonical_parent, &root) {
            return Err(format!(
                "La destination doit être située hors des dossiers sauvegardés : {}",
                source.path.display()
            ));
        }
    }
    platform::preflight(&scan, destination, compression.mode)?;
    // create_new is the authority for collision handling, including races after the dialog.
    let output = OpenOptions::new()
        .write(true)
        .read(true)
        .create_new(true)
        .open(destination)
        .map_err(|e| {
            format!("Impossible de créer une nouvelle archive à {} : {e}", destination.display())
        })?;
    let mut cleanup = DestinationCleanup { path: destination.to_owned(), remove: true };
    let archive_finalized = AtomicBool::new(false);
    let result = write_archive(
        destination,
        &canonical_parent,
        output,
        scan,
        cancelled,
        compression,
        verify_after_creation,
        &archive_finalized,
        &mut progress,
    );
    if cancelled.load(Ordering::Acquire) && !archive_finalized.load(Ordering::Acquire) {
        return Err("Sauvegarde annulée : l’archive incomplète a été supprimée.".to_owned());
    }
    if cancelled.load(Ordering::Acquire) && verify_after_creation {
        cleanup.remove = false;
        return Err(
            "Vérification annulée : archive complète conservée mais non vérifiée.".to_owned()
        );
    }
    if result.is_ok() {
        cleanup.remove = false;
    }
    result.map_err(|error| {
        format!("{error}\nL’archive {} est incomplète et ne doit pas être considérée comme une sauvegarde réussie.", destination.display())
    })
}

fn write_archive(
    destination: &Path,
    canonical_parent: &Path,
    output: File,
    scan: ScanResult,
    cancelled: &AtomicBool,
    compression: CompressionSettings,
    verify_after_creation: bool,
    archive_finalized: &AtomicBool,
    progress: &mut impl FnMut(CreateProgress),
) -> Result<CreateReport, String> {
    if scan.files.is_empty() && scan.directories.is_empty() {
        return Err(
            "Aucun fichier ni dossier à sauvegarder après exclusion des archives Assistools."
                .into(),
        );
    }
    let mut omissions = scan.issues.clone();
    if !omissions.is_empty() {
        return Err(format_incomplete_backup(&omissions));
    }
    let mut files = Vec::new();
    let cloud_total = scan.cloud_bytes;
    let cloud_started = Instant::now();
    let mut cloud_done = 0u64;
    let mut downloaded_before = 0u64;
    for item in scan.files {
        if cancelled.load(Ordering::Acquire) {
            return Err("Sauvegarde annulée".to_owned());
        }
        if item.hydrate {
            progress(CreateProgress {
                phase: "Téléchargement des fichiers cloud",
                done: cloud_done,
                total: cloud_total,
                bytes_per_second: 0.0,
                remaining: None,
            });
            let mut initial = None;
            let mut current = 0u64;
            let hydrated = (|| {
                platform::hydrate(&item.path, cancelled, |on_disk| {
                    if let Some(on_disk) = on_disk {
                        current = current.max(on_disk.min(item.size));
                        let initial_bytes = *initial.get_or_insert(current);
                        let downloaded =
                            downloaded_before.saturating_add(current.saturating_sub(initial_bytes));
                        let done = cloud_done.saturating_add(current).min(cloud_total);
                        let rate =
                            downloaded as f64 / cloud_started.elapsed().as_secs_f64().max(0.001);
                        progress(CreateProgress {
                            phase: "Téléchargement des fichiers cloud",
                            done,
                            total: cloud_total,
                            bytes_per_second: rate,
                            remaining: (rate > 0.0)
                                .then(|| {
                                    Duration::try_from_secs_f64(
                                        cloud_total.saturating_sub(done) as f64 / rate,
                                    )
                                    .ok()
                                })
                                .flatten(),
                        });
                    }
                })
            })();
            downloaded_before = downloaded_before
                .saturating_add(current.saturating_sub(initial.unwrap_or(current)));
            if let Err(error) = hydrated {
                if cancelled.load(Ordering::Acquire) {
                    return Err("Sauvegarde annulée".to_owned());
                }
                omissions.push(format!("{} : {error}", item.path.display()));
                continue;
            }
            cloud_done = cloud_done.saturating_add(item.size);
            let rate = downloaded_before as f64 / cloud_started.elapsed().as_secs_f64().max(0.001);
            progress(CreateProgress {
                phase: "Téléchargement des fichiers cloud",
                done: cloud_done,
                total: cloud_total,
                bytes_per_second: rate,
                remaining: (rate > 0.0)
                    .then(|| {
                        Duration::try_from_secs_f64(
                            cloud_total.saturating_sub(cloud_done) as f64 / rate,
                        )
                        .ok()
                    })
                    .flatten(),
            });
        }
        files.push(item);
    }
    let mut writer = zip::ZipWriter::new(output);
    writer
        .set_comment(super::ARCHIVE_COMMENT)
        .map_err(|error| format!("Marquage ZIP de la sauvegarde impossible : {error}"))?;
    for directory in &scan.directories {
        if cancelled.load(Ordering::Acquire) {
            return Err("Sauvegarde annulée".to_owned());
        }
        let options = entry_options(&directory.timestamps, zip::CompressionMethod::Stored, None)
            .map_err(|error| {
                format!("Écriture du dossier {} impossible : {error}", directory.archive_path)
            })?;
        writer.add_directory(&directory.archive_path, options).map_err(|e| {
            format!("Écriture du dossier {} impossible : {e}", directory.archive_path)
        })?;
    }
    let total = files.iter().fold(0u64, |sum, file| sum.saturating_add(file.size));
    let total_bytes = total;
    let archived_files = match compression.mode {
        CompressionMode::Stored => {
            append_stored_files(&mut writer, &files, total, cancelled, &mut omissions, progress)?
        }
        CompressionMode::Deflate => append_deflated_files(
            &mut writer,
            files,
            total,
            canonical_parent,
            cancelled,
            compression,
            &mut omissions,
            progress,
        )?,
    };
    progress(CreateProgress {
        phase: "Contrôle des sources",
        done: 0,
        total: 0,
        bytes_per_second: 0.0,
        remaining: None,
    });
    if !omissions.is_empty() {
        return Err(format_incomplete_backup(&omissions));
    }
    if cancelled.load(Ordering::Acquire) {
        return Err("Sauvegarde annulée".to_owned());
    }
    writer
        .finish()
        .and_then(|file| file.sync_all().map_err(Into::into))
        .map_err(|e| format!("Finalisation de l’archive impossible : {e}"))?;
    archive_finalized.store(true, Ordering::Release);
    if verify_after_creation {
        let verify_start = Instant::now();
        let mut last_verify_update = None;
        verify::verify_archive_cancellable(destination, cancelled, |done, total| {
            if !last_verify_update
                .is_some_and(|last: Instant| last.elapsed() < Duration::from_millis(150))
                || done >= total
            {
                last_verify_update = Some(Instant::now());
            } else {
                return;
            }
            let rate = done as f64 / verify_start.elapsed().as_secs_f64().max(0.001);
            progress(CreateProgress {
                phase: "Contrôle CRC ZIP de l’archive",
                done,
                total,
                bytes_per_second: rate,
                remaining: (rate > 0.0)
                    .then(|| {
                        Duration::try_from_secs_f64(total.saturating_sub(done) as f64 / rate).ok()
                    })
                    .flatten(),
            });
        })?;
    }
    Ok(CreateReport {
        path: destination.to_owned(),
        files: archived_files,
        total_bytes,
        verified: verify_after_creation,
    })
}

fn path_is_within(path: &Path, root: &Path) -> bool {
    #[cfg(windows)]
    {
        let path = path.to_string_lossy();
        let root = root.to_string_lossy();
        let root = root.trim_end_matches(['\\', '/']);
        path.get(..root.len()).is_some_and(|prefix| {
            prefix.eq_ignore_ascii_case(root)
                && (path.len() == root.len() || path[root.len()..].starts_with(['\\', '/']))
        })
    }
    #[cfg(not(windows))]
    {
        path == root || path.starts_with(root)
    }
}

fn format_incomplete_backup(issues: &[String]) -> String {
    let details = issues.iter().take(5).cloned().collect::<Vec<_>>().join("\n");
    let remaining = issues.len().saturating_sub(5);
    if remaining > 0 {
        format!(
            "Sauvegarde incomplète : {} élément(s) n’ont pas pu être inclus ou ont changé.\n{}\n… et {remaining} autre(s).",
            issues.len(),
            details
        )
    } else {
        format!(
            "Sauvegarde incomplète : {} élément(s) n’ont pas pu être inclus ou ont changé.\n{}",
            issues.len(),
            details
        )
    }
}

fn append_stored_files(
    writer: &mut zip::ZipWriter<File>,
    files: &[ScannedFile],
    total: u64,
    cancelled: &AtomicBool,
    omissions: &mut Vec<String>,
    progress: &mut impl FnMut(CreateProgress),
) -> Result<usize, String> {
    let started = Instant::now();
    let mut last_update =
        Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now);
    let mut done = 0u64;
    let mut archived_files = 0usize;
    emit_archive_progress(
        "Écriture sans compression (Stored)",
        done,
        total,
        started,
        &mut last_update,
        progress,
    );
    let mut buffer = vec![0u8; 1024 * 1024];

    for item in files {
        if cancelled.load(Ordering::Acquire) {
            return Err("Sauvegarde annulée".to_owned());
        }
        let _identity = match super::sources::InteractiveIdentity::acquire() {
            Ok(identity) => identity,
            Err(error) => {
                omissions.push(format!("{} : {error}", item.path.display()));
                done = done.saturating_add(item.size).min(total);
                emit_archive_progress(
                    "Écriture sans compression (Stored)",
                    done,
                    total,
                    started,
                    &mut last_update,
                    progress,
                );
                continue;
            }
        };
        let mut source = match File::open(&item.path) {
            Ok(file) => file,
            Err(error) => {
                omissions.push(format!("{} : {error}", item.path.display()));
                done = done.saturating_add(item.size).min(total);
                emit_archive_progress(
                    "Écriture sans compression (Stored)",
                    done,
                    total,
                    started,
                    &mut last_update,
                    progress,
                );
                continue;
            }
        };
        let before = match source.metadata() {
            Ok(metadata) => metadata,
            Err(error) => {
                omissions.push(format!("{} : {error}", item.path.display()));
                done = done.saturating_add(item.size).min(total);
                emit_archive_progress(
                    "Écriture sans compression (Stored)",
                    done,
                    total,
                    started,
                    &mut last_update,
                    progress,
                );
                continue;
            }
        };
        if before.len() != item.size || before.modified().ok() != item.timestamps.modified {
            omissions.push(format!("{} : fichier modifié depuis l’analyse", item.path.display()));
            done = done.saturating_add(item.size).min(total);
            emit_archive_progress(
                "Écriture sans compression (Stored)",
                done,
                total,
                started,
                &mut last_update,
                progress,
            );
            continue;
        }
        let options = entry_options(&item.timestamps, zip::CompressionMethod::Stored, None)
            .map_err(|error| format!("Entrée ZIP {} impossible : {error}", item.archive_path))?;
        writer
            .start_file(&item.archive_path, options)
            .map_err(|e| format!("Entrée ZIP {} impossible : {e}", item.archive_path))?;
        let mut length = 0u64;
        let mut read_error = None;
        loop {
            if cancelled.load(Ordering::Acquire) {
                let _ = writer.abort_file();
                return Err("Sauvegarde annulée".to_owned());
            }
            let count = match source.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) => {
                    read_error = Some(error.to_string());
                    break;
                }
            };
            if let Err(error) = writer.write_all(&buffer[..count]) {
                let _ = writer.abort_file();
                return Err(format!(
                    "Écriture ZIP de {} impossible : {error}",
                    item.path.display()
                ));
            }
            length = length.saturating_add(count as u64);
            done = done.saturating_add(count as u64).min(total);
            emit_archive_progress(
                "Écriture sans compression (Stored)",
                done,
                total,
                started,
                &mut last_update,
                progress,
            );
        }
        let after = source.metadata();
        let changed = after.as_ref().map_or(true, |metadata| {
            length != item.size
                || metadata.len() != before.len()
                || metadata.modified().ok() != before.modified().ok()
        });
        if read_error.is_some() || changed {
            writer.abort_file().map_err(|e| {
                format!("Entrée ZIP {} impossible à retirer : {e}", item.archive_path)
            })?;
            let reason =
                read_error.unwrap_or_else(|| "fichier modifié pendant la sauvegarde".to_owned());
            omissions.push(format!("{} : {reason}", item.path.display()));
            done = done.saturating_add(item.size.saturating_sub(length)).min(total);
            emit_archive_progress(
                "Écriture sans compression (Stored)",
                done,
                total,
                started,
                &mut last_update,
                progress,
            );
            continue;
        }
        archived_files += 1;
    }
    emit_archive_progress(
        "Écriture sans compression (Stored)",
        total,
        total,
        started,
        &mut last_update,
        progress,
    );
    Ok(archived_files)
}

fn emit_archive_progress(
    phase: &'static str,
    done: u64,
    total: u64,
    started: Instant,
    last_update: &mut Instant,
    progress: &mut impl FnMut(CreateProgress),
) {
    if last_update.elapsed() < Duration::from_millis(150) && done < total {
        return;
    }
    *last_update = Instant::now();
    let rate = done as f64 / started.elapsed().as_secs_f64().max(0.001);
    progress(CreateProgress {
        phase,
        done,
        total,
        bytes_per_second: rate,
        remaining: (rate > 0.0)
            .then(|| Duration::try_from_secs_f64(total.saturating_sub(done) as f64 / rate).ok())
            .flatten(),
    });
}

fn append_deflated_files(
    writer: &mut zip::ZipWriter<File>,
    files: Vec<ScannedFile>,
    total: u64,
    destination_parent: &Path,
    cancelled: &AtomicBool,
    compression: CompressionSettings,
    omissions: &mut Vec<String>,
    progress: &mut impl FnMut(CreateProgress),
) -> Result<usize, String> {
    let temp = TempDir::create(destination_parent)?;
    let files = Arc::new(files);
    let next = Arc::new(AtomicUsize::new(0));
    let compressed_bytes = Arc::new(AtomicU64::new(0));
    let stop_workers = Arc::new(AtomicBool::new(false));
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .clamp(1, 4)
        .min(files.len().max(1));
    let (sender, receiver) = mpsc::sync_channel(workers.saturating_mul(2).max(1));
    let start = Instant::now();
    let mut archive_started = None;
    let mut archived_bytes = 0u64;
    let mut archived_files = 0usize;
    let mut fatal = None;

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let files = Arc::clone(&files);
            let next = Arc::clone(&next);
            let compressed_bytes = Arc::clone(&compressed_bytes);
            let stop_workers = Arc::clone(&stop_workers);
            let sender = sender.clone();
            let temp_path = temp.path.clone();
            scope.spawn(move || {
                loop {
                    if cancelled.load(Ordering::Acquire) || stop_workers.load(Ordering::Acquire) {
                        break;
                    }
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = files.get(index) else {
                        break;
                    };
                    let result = compress_one(
                        item,
                        &temp_path,
                        index,
                        &compressed_bytes,
                        cancelled,
                        &stop_workers,
                        compression,
                    );
                    if sender.send((index, result)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(sender);
        loop {
            match receiver.recv_timeout(Duration::from_millis(150)) {
                Ok((index, Ok(compressed))) => {
                    if !cancelled.load(Ordering::Acquire) && fatal.is_none() {
                        archive_started.get_or_insert_with(Instant::now);
                        match raw_copy_part(writer, compressed.part) {
                            Ok(()) => archived_files += 1,
                            Err(error) => {
                                fatal = Some(format!("Écriture ZIP impossible : {error}"));
                                stop_workers.store(true, Ordering::Release);
                            }
                        }
                    }
                    if !cancelled.load(Ordering::Acquire) {
                        archived_bytes = archived_bytes.saturating_add(files[index].size);
                    }
                }
                Ok((index, Err(error))) => {
                    if !cancelled.load(Ordering::Acquire) && fatal.is_none() {
                        omissions.push(error);
                        archived_bytes = archived_bytes.saturating_add(files[index].size);
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if cancelled.load(Ordering::Acquire) {
                stop_workers.store(true, Ordering::Release);
                continue;
            }
            let compressed = compressed_bytes.load(Ordering::Relaxed).min(total);
            let done = compressed.saturating_add(archived_bytes).min(total.saturating_mul(2));
            let elapsed = start.elapsed().as_secs_f64().max(0.001);
            let compression_rate = compressed as f64 / elapsed;
            let archive_rate = archive_started
                .map(|instant: Instant| {
                    archived_bytes as f64 / instant.elapsed().as_secs_f64().max(0.001)
                })
                .unwrap_or(0.0);
            let compression_remaining = if compression_rate > 0.0 {
                total.saturating_sub(compressed) as f64 / compression_rate
            } else {
                0.0
            };
            let archive_remaining = if archive_rate > 0.0 {
                total.saturating_sub(archived_bytes) as f64 / archive_rate
            } else if archived_bytes < total {
                compression_remaining
            } else {
                0.0
            };
            let rate = if archive_rate > 0.0 {
                compression_rate.min(archive_rate)
            } else {
                compression_rate
            };
            progress(CreateProgress {
                phase: "Compression et écriture de l’archive",
                done,
                total: total.saturating_mul(2),
                bytes_per_second: rate,
                remaining: (rate > 0.0)
                    .then(|| {
                        Duration::try_from_secs_f64(compression_remaining.max(archive_remaining))
                            .ok()
                    })
                    .flatten(),
            });
        }
    });
    if cancelled.load(Ordering::Acquire) {
        return Err("Sauvegarde annulée".to_owned());
    }
    if let Some(error) = fatal {
        return Err(format!("{error} L’archive créée est incomplète."));
    }
    Ok(archived_files)
}

const IN_MEMORY_PART_LIMIT: u64 = 4 * 1024 * 1024;

struct CompressedEntry {
    part: CompressedPart,
}

enum CompressedPart {
    Memory(Vec<u8>),
    File(TemporaryFile),
}

fn compress_one(
    item: &ScannedFile,
    temp_dir: &Path,
    index: usize,
    progress: &AtomicU64,
    cancelled: &AtomicBool,
    stop: &AtomicBool,
    compression: CompressionSettings,
) -> Result<CompressedEntry, String> {
    let fail = |error: String| format!("{} : {error}", item.path.display());
    if cancelled.load(Ordering::Acquire) || stop.load(Ordering::Acquire) {
        return Err("Sauvegarde annulée".to_owned());
    }
    let _identity = super::sources::InteractiveIdentity::acquire().map_err(|e| fail(e))?;
    if item.size <= IN_MEMORY_PART_LIMIT {
        let cursor = compress_into(
            item,
            zip::ZipWriter::new(Cursor::new(Vec::new())),
            progress,
            cancelled,
            stop,
            compression,
        )?;
        return Ok(CompressedEntry { part: CompressedPart::Memory(cursor.into_inner()) });
    }

    let path = temp_dir.join(format!("{index}.zip"));
    let output = OpenOptions::new()
        .write(true)
        .read(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| fail(e.to_string()))?;
    let temporary = TemporaryFile { path };
    let output =
        compress_into(item, zip::ZipWriter::new(output), progress, cancelled, stop, compression)?;
    drop(output);
    Ok(CompressedEntry { part: CompressedPart::File(temporary) })
}

fn compress_into<W: Write + Seek>(
    item: &ScannedFile,
    mut writer: zip::ZipWriter<W>,
    progress: &AtomicU64,
    cancelled: &AtomicBool,
    stop: &AtomicBool,
    compression: CompressionSettings,
) -> Result<W, String> {
    let fail = |error: String| format!("{} : {error}", item.path.display());
    let should_stop = || cancelled.load(Ordering::Acquire) || stop.load(Ordering::Acquire);
    if should_stop() {
        return Err("Sauvegarde annulée".to_owned());
    }
    let mut source = File::open(&item.path).map_err(|e| fail(e.to_string()))?;
    let before = source.metadata().map_err(|e| fail(e.to_string()))?;
    if before.len() != item.size || before.modified().ok() != item.timestamps.modified {
        return Err(fail("fichier modifié depuis l’analyse".into()));
    }
    let extension =
        item.path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let already_compressed = [
        "zip", "7z", "rar", "gz", "xz", "zst", "jpg", "jpeg", "png", "webp", "mp4", "mkv", "mov",
        "mp3", "aac", "ogg", "pdf", "docx", "xlsx", "pptx", "odt", "ods", "odp", "epub", "jar",
        "apk", "heic", "avif", "flac",
    ]
    .contains(&extension.as_str());
    let method = match compression.mode {
        CompressionMode::Stored => zip::CompressionMethod::Stored,
        CompressionMode::Deflate if already_compressed => zip::CompressionMethod::Stored,
        CompressionMode::Deflate => zip::CompressionMethod::Deflated,
    };
    let level =
        (method == zip::CompressionMethod::Deflated).then_some(compression.speed.deflate_level());
    let options = entry_options(&item.timestamps, method, level).map_err(|error| fail(error))?;
    writer.start_file(&item.archive_path, options).map_err(|e| fail(e.to_string()))?;
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut length = 0u64;
    loop {
        if should_stop() {
            return Err("Sauvegarde annulée".to_owned());
        }
        let n = source.read(&mut buffer).map_err(|e| fail(e.to_string()))?;
        if n == 0 {
            break;
        }
        writer.write_all(&buffer[..n]).map_err(|e| fail(e.to_string()))?;
        length = length.saturating_add(n as u64);
        progress.fetch_add(n as u64, Ordering::Relaxed);
    }
    let after = source.metadata().map_err(|e| fail(e.to_string()))?;
    if length != item.size
        || after.len() != before.len()
        || after.modified().ok() != before.modified().ok()
    {
        return Err(fail("fichier modifié pendant la sauvegarde".into()));
    }
    if should_stop() {
        return Err("Sauvegarde annulée".to_owned());
    }
    let output = writer.finish().map_err(|e| fail(e.to_string()))?;
    Ok(output)
}

fn entry_options(
    timestamps: &ScannedTimestamps,
    method: zip::CompressionMethod,
    level: Option<i64>,
) -> Result<zip::write::FullFileOptions<'static, 'static>, String> {
    let modified =
        timestamps.modified.ok_or_else(|| "date de modification indisponible".to_owned())?;
    let mut options = zip::write::FullFileOptions::default()
        .large_file(true)
        .compression_method(method)
        .last_modified_time(dos_timestamp(modified)?);
    if let Some(level) = level {
        options = options.compression_level(Some(level));
    }

    let modified_unix = unix_timestamp(modified);
    let accessed_unix = timestamps.accessed.and_then(unix_timestamp);
    let created_unix = timestamps.created.and_then(unix_timestamp);
    // The standard UT field carries UTC seconds; the NTFS field below keeps
    // 100-nanosecond precision and Windows creation time when all are known.
    if modified_unix.is_some() || accessed_unix.is_some() || created_unix.is_some() {
        options = options
            .with_extended_timestamp(modified_unix, accessed_unix, created_unix)
            .map_err(|error| format!("champ ZIP Extended Timestamp impossible : {error}"))?;
    }

    if let (Some(modified), Some(accessed), Some(created)) = (
        filetime_timestamp(modified),
        timestamps.accessed.and_then(filetime_timestamp),
        timestamps.created.and_then(filetime_timestamp),
    ) {
        options = options
            .with_ntfs_times(modified, accessed, created)
            .map_err(|error| format!("champ ZIP NTFS impossible : {error}"))?;
    }
    Ok(options)
}

fn dos_timestamp(timestamp: SystemTime) -> Result<zip::DateTime, String> {
    use chrono::{Datelike, Timelike};

    let local = chrono::DateTime::<chrono::Local>::from(timestamp);
    let year = local.year();
    let dos_time = if year < 1980 {
        // The DOS timestamp required by ZIP cannot represent dates before 1980.
        // UT/NTFS fields above retain the source timestamp where representable.
        zip::DateTime::from_date_and_time(1980, 1, 1, 0, 0, 0)
    } else if year > 2107 {
        zip::DateTime::from_date_and_time(2107, 12, 31, 23, 59, 58)
    } else {
        zip::DateTime::from_date_and_time(
            year as u16,
            local.month() as u8,
            local.day() as u8,
            local.hour() as u8,
            local.minute() as u8,
            local.second() as u8,
        )
    };
    dos_time.map_err(|_| "date de modification incompatible avec le format ZIP DOS".to_owned())
}

fn unix_timestamp(timestamp: SystemTime) -> Option<u32> {
    timestamp.duration_since(UNIX_EPOCH).ok()?.as_secs().try_into().ok()
}

fn filetime_timestamp(timestamp: SystemTime) -> Option<u64> {
    const WINDOWS_EPOCH_OFFSET_SECONDS: u64 = 11_644_473_600;
    const TICKS_PER_SECOND: u64 = 10_000_000;
    let windows_epoch =
        UNIX_EPOCH.checked_sub(Duration::from_secs(WINDOWS_EPOCH_OFFSET_SECONDS))?;
    let elapsed = timestamp.duration_since(windows_epoch).ok()?;
    elapsed
        .as_secs()
        .checked_mul(TICKS_PER_SECOND)?
        .checked_add(u64::from(elapsed.subsec_nanos() / 100))
}

fn raw_copy_part(writer: &mut zip::ZipWriter<File>, part: CompressedPart) -> Result<(), String> {
    match part {
        CompressedPart::Memory(bytes) => {
            let mut archive =
                zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
            let entry = archive.by_index(0).map_err(|e| e.to_string())?;
            writer.raw_copy_file(entry).map_err(|e| e.to_string())
        }
        CompressedPart::File(temporary) => {
            let file = File::open(&temporary.path).map_err(|e| e.to_string())?;
            let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
            let entry = archive.by_index(0).map_err(|e| e.to_string())?;
            writer.raw_copy_file(entry).map_err(|e| e.to_string())
        }
    }
}

struct TemporaryFile {
    path: PathBuf,
}
impl Drop for TemporaryFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

struct DestinationCleanup {
    path: PathBuf,
    remove: bool,
}
impl Drop for DestinationCleanup {
    fn drop(&mut self) {
        if self.remove {
            let _ = fs::remove_file(&self.path);
        }
    }
}

struct TempDir {
    path: PathBuf,
}
impl TempDir {
    fn create(parent: &Path) -> Result<Self, String> {
        let id = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let path = parent.join(format!(".assistools-backup-{}-{id}", std::process::id()));
        fs::create_dir(&path)
            .map_err(|e| format!("Dossier temporaire impossible à créer : {e}"))?;
        Ok(Self { path })
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        // Never recursively remove a directory that another process may have changed.
        let _ = fs::remove_dir(&self.path);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn archive_is_verified_and_existing_destination_is_never_replaced() {
        let id = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir()
            .join(format!("assistools-backup-test-{}-{id}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let data = root.join("source");
        fs::create_dir(&data).unwrap();
        fs::write(data.join("exemple.txt"), b"donnees originales").unwrap();
        fs::write(data.join("café.txt"), b"accent").unwrap();
        fs::create_dir(data.join("dossier vide")).unwrap();
        let sources = vec![BackupSource {
            name: "Documents".into(),
            path: data.clone(),
            selected: true,
            custom: false,
        }];
        let scan = super::super::scan::scan(&sources, |_, _| {});
        assert_eq!(scan.files.len(), 2, "{:?}", scan.issues);
        let dest = root.join("sauvegarde.zip");
        let report = create_archive(&dest, &sources, scan.clone(), |_| {}).unwrap();
        assert!(report.verified);
        assert_eq!(report.files, 2);
        // Use the Windows/.NET ZIP reader as an independent interoperability check.
        let reader = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                r#"
                Add-Type -AssemblyName System.IO.Compression.FileSystem
                $zip = [IO.Compression.ZipFile]::OpenRead($env:ASSISTOOLS_TEST_ARCHIVE)
                try {
                    $entry = $zip.GetEntry('01 - Documents/exemple.txt')
                    if ($null -eq $entry) { exit 2 }
                    $reader = [IO.StreamReader]::new($entry.Open())
                    try { if ($reader.ReadToEnd() -ne 'donnees originales') { exit 3 } }
                    finally { $reader.Dispose() }
                    if ($null -eq $zip.GetEntry('01 - Documents/café.txt')) { exit 5 }
                    if ($null -eq $zip.GetEntry('01 - Documents/dossier vide/')) { exit 6 }
                } finally { $zip.Dispose() }
            "#,
            ])
            .env("ASSISTOOLS_TEST_ARCHIVE", &dest)
            .status()
            .unwrap();
        assert!(reader.success());
        let bytes = fs::read(&dest).unwrap();
        assert!(create_archive(&dest, &sources, scan, |_| {}).is_err());
        assert_eq!(fs::read(&dest).unwrap(), bytes);
        assert_eq!(fs::read(data.join("exemple.txt")).unwrap(), b"donnees originales");
        let changed_scan = super::super::scan::scan(&sources, |_, _| {});
        fs::write(data.join("exemple.txt"), b"modifie apres analyse").unwrap();
        let incomplete_path = root.join("incomplete.zip");
        let incomplete = create_archive(&incomplete_path, &sources, changed_scan, |_| {})
            .err()
            .expect("a changed source must not produce a partial backup");
        assert!(incomplete.contains("Sauvegarde incomplète"));
        assert!(!incomplete_path.exists());
        assert_eq!(fs::read(data.join("exemple.txt")).unwrap(), b"modifie apres analyse");
        fs::write(data.join("en-ligne.pdf.nextcloud"), b"").unwrap();
        let scan = super::super::scan::scan(&sources, |_, _| {});
        assert!(scan.issues.iter().any(|issue| issue.contains("possible fichier virtuel cloud")));
        let cloud_path = root.join("cloud-incomplet.zip");
        assert!(create_archive(&cloud_path, &sources, scan, |_| {}).is_err());
        assert!(!cloud_path.exists());
        fs::remove_file(data.join("exemple.txt")).unwrap();
        fs::remove_file(data.join("café.txt")).unwrap();
        fs::remove_file(data.join("en-ligne.pdf.nextcloud")).unwrap();
        fs::remove_dir(data.join("dossier vide")).unwrap();
        fs::remove_dir(&data).unwrap();
        fs::remove_file(root.join("sauvegarde.zip")).unwrap();
        fs::remove_dir(&root).unwrap();
    }
}
