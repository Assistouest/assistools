use std::{
    fs::File,
    io::Read,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

/// Reads ZIP entries to EOF so `zip` checks each entry's native CRC32 value.
/// No file is extracted to disk.
pub fn verify_archive_cancellable(
    path: &Path,
    cancelled: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
) -> Result<(), String> {
    let file =
        File::open(path).map_err(|error| format!("Ouverture de l’archive impossible : {error}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|error| format!("Archive ZIP invalide : {error}"))?;
    archive
        .validate_header_consistency()
        .map_err(|error| format!("Structure ZIP incohérente : {error}"))?;
    if archive.has_duplicate_names() {
        return Err("Archive ZIP invalide : plusieurs entrées portent le même nom.".to_owned());
    }

    let mut total_bytes = 0u64;
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|error| format!("Lecture de l’archive impossible : {error}"))?;
        if !entry.is_dir() {
            total_bytes = total_bytes.saturating_add(entry.size());
        }
    }

    let mut verified_bytes = 0u64;
    let mut buffer = vec![0u8; 256 * 1024];
    progress(0, total_bytes);
    for index in 0..archive.len() {
        if cancelled.load(Ordering::Acquire) {
            return Err("Contrôle CRC ZIP annulé".to_owned());
        }
        let mut entry = archive
            .by_index(index)
            .map_err(|error| format!("Lecture de l’entrée ZIP impossible : {error}"))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .map(|name| name.into_owned())
            .unwrap_or_else(|_| "entrée inconnue".to_owned());
        loop {
            if cancelled.load(Ordering::Acquire) {
                return Err("Contrôle CRC ZIP annulé".to_owned());
            }
            match entry.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    verified_bytes = verified_bytes.saturating_add(count as u64);
                    progress(verified_bytes, total_bytes);
                }
                Err(error) => {
                    return Err(format!("Contrôle CRC ZIP impossible pour {name} : {error}"));
                }
            }
        }
    }
    Ok(())
}
