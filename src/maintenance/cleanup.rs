use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, SystemTime},
};

use crate::{maintenance::filesystem::is_safe_cleanup_path, models::CleanupStats};

const MAX_CAPTURED_CANDIDATES: usize = 20_000;

#[derive(Clone, Debug)]
pub struct CleanupTarget {
    pub label: &'static str,
    pub root: PathBuf,
}

#[derive(Clone, Debug, Default)]
pub struct CleanupResult {
    pub stats: CleanupStats,
    pub candidates: Vec<FileCandidate>,
    pub candidates_truncated: bool,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct FileCandidate {
    pub path: PathBuf,
    pub size: u64,
    pub volume_serial: u32,
    pub file_index: u64,
    pub last_write_time: u64,
}

impl CleanupResult {
    #[cfg(test)]
    pub fn merge(&mut self, other: Self) {
        self.stats.files_found += other.stats.files_found;
        self.stats.bytes_found += other.stats.bytes_found;
        if self.candidates.len().saturating_add(other.candidates.len()) > MAX_CAPTURED_CANDIDATES {
            self.candidates_truncated = true;
        }
        for candidate in other
            .candidates
            .into_iter()
            .take(MAX_CAPTURED_CANDIDATES.saturating_sub(self.candidates.len()))
        {
            self.candidates.push(candidate);
        }
        self.candidates_truncated |= other.candidates_truncated;
        self.stats.files_deleted += other.stats.files_deleted;
        self.stats.bytes_freed += other.stats.bytes_freed;
        self.stats.files_skipped += other.stats.files_skipped;
        self.stats.errors += other.stats.errors;
        for warning in other.warnings {
            record_warning(self, warning);
        }
    }
}

/// Analyse uniquement les caches navigateur choisis, avec un âge défini par règle.
pub fn analyze_targets_detailed_with_age(
    targets: &[CleanupTarget],
    authorized_roots: &[PathBuf],
    cancel_requested: &AtomicBool,
    minimum_age: Duration,
) -> Vec<CleanupResult> {
    analyze_targets_excluding(
        targets,
        authorized_roots,
        cancel_requested,
        minimum_age,
        &HashSet::new(),
    )
}

pub fn analyze_targets_excluding(
    targets: &[CleanupTarget],
    authorized_roots: &[PathBuf],
    cancel_requested: &AtomicBool,
    minimum_age: Duration,
    excluded_paths: &HashSet<PathBuf>,
) -> Vec<CleanupResult> {
    if targets.is_empty() {
        return Vec::new();
    }
    let workers = available_workers().min(targets.len());
    if workers < 2 {
        return targets
            .iter()
            .map(|target| {
                scan_target(target, authorized_roots, cancel_requested, minimum_age, excluded_paths)
            })
            .collect();
    }

    let (sender, receiver) = mpsc::channel();
    thread::scope(|scope| {
        for worker in 0..workers {
            let sender = sender.clone();
            scope.spawn(move || {
                for index in (worker..targets.len()).step_by(workers) {
                    let result = scan_target(
                        &targets[index],
                        authorized_roots,
                        cancel_requested,
                        minimum_age,
                        excluded_paths,
                    );
                    if sender.send((index, result)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(sender);
        let mut results = vec![CleanupResult::default(); targets.len()];
        for (index, result) in receiver {
            results[index] = result;
        }
        results
    })
}

/// Deletes only the file identities captured by a prior analysis. Every path,
/// timestamp, size, hard-link count and final handle path is checked again.
#[cfg(test)]
pub fn clean_candidates<F>(
    candidates: &[FileCandidate],
    authorized_roots: &[PathBuf],
    cancel_requested: &AtomicBool,
    minimum_age: Duration,
    on_update: F,
) -> CleanupResult
where
    F: FnMut(&CleanupStats),
{
    clean_candidates_guarded(
        candidates,
        authorized_roots,
        cancel_requested,
        minimum_age,
        |_| Ok(()),
        on_update,
    )
}

/// Candidate cleaner with a per-file guard, used to recheck external process
/// state throughout a browser cache cleanup.
pub fn clean_candidates_guarded<G, F>(
    candidates: &[FileCandidate],
    authorized_roots: &[PathBuf],
    cancel_requested: &AtomicBool,
    minimum_age: Duration,
    mut before_delete: G,
    mut on_update: F,
) -> CleanupResult
where
    G: FnMut(&Path) -> Result<(), String>,
    F: FnMut(&CleanupStats),
{
    let mut result = CleanupResult::default();
    let root_refs = authorized_roots.iter().map(PathBuf::as_path).collect::<Vec<_>>();
    for (index, candidate) in candidates.iter().enumerate() {
        if cancel_requested.load(Ordering::Acquire) {
            record_warning(&mut result, "Nettoyage annulé par l'utilisateur".to_owned());
            break;
        }
        if let Err(reason) = before_delete(&candidate.path) {
            result.stats.files_skipped =
                result.stats.files_skipped.saturating_add((candidates.len() - index) as u64);
            record_warning(&mut result, reason);
            break;
        }
        result.stats.files_found = result.stats.files_found.saturating_add(1);
        if !is_safe_cleanup_path(&candidate.path, &root_refs) || is_reparse_point(&candidate.path) {
            result.stats.files_skipped = result.stats.files_skipped.saturating_add(1);
            continue;
        }
        let metadata = match fs::symlink_metadata(&candidate.path) {
            Ok(metadata) if metadata.is_file() => metadata,
            Ok(_) => {
                result.stats.files_skipped = result.stats.files_skipped.saturating_add(1);
                continue;
            }
            Err(error) => {
                result.stats.files_skipped = result.stats.files_skipped.saturating_add(1);
                result.stats.errors = result.stats.errors.saturating_add(1);
                record_warning(&mut result, format!("fichier ignoré : {error}"));
                continue;
            }
        };
        if has_multiple_hard_links(&candidate.path) {
            result.stats.files_skipped = result.stats.files_skipped.saturating_add(1);
            continue;
        }
        if !old_enough(&metadata, minimum_age)
            || !metadata_matches_candidate(&candidate.path, candidate)
        {
            result.stats.files_skipped = result.stats.files_skipped.saturating_add(1);
            continue;
        }
        result.stats.bytes_found = result.stats.bytes_found.saturating_add(candidate.size);
        match remove_file_by_handle(&candidate.path, &root_refs, candidate) {
            Ok(()) => {
                result.stats.files_deleted = result.stats.files_deleted.saturating_add(1);
                result.stats.bytes_freed = result.stats.bytes_freed.saturating_add(candidate.size);
                on_update(&result.stats);
            }
            Err(error) => {
                result.stats.files_skipped = result.stats.files_skipped.saturating_add(1);
                result.stats.errors = result.stats.errors.saturating_add(1);
                record_warning(&mut result, format!("fichier conservé : {error}"));
            }
        }
    }
    result
}

fn available_workers() -> usize {
    std::thread::available_parallelism().map(|count| count.get().min(2)).unwrap_or(1)
}

fn scan_target(
    target: &CleanupTarget,
    authorized_roots: &[PathBuf],
    cancel_requested: &AtomicBool,
    minimum_age: Duration,
    excluded_paths: &HashSet<PathBuf>,
) -> CleanupResult {
    let mut result = CleanupResult::default();
    let root_refs = authorized_roots.iter().map(PathBuf::as_path).collect::<Vec<_>>();
    if !is_safe_cleanup_path(&target.root, &root_refs) {
        result.stats.errors += 1;
        record_warning(&mut result, format!("{} : racine refusée", target.label));
        return result;
    }
    if is_reparse_point(&target.root) {
        result.stats.files_skipped += 1;
        record_warning(&mut result, format!("{} : cible de type reparse ignorée", target.label));
        return result;
    }
    if !resolves_inside_authorized_roots(&target.root, &root_refs) {
        result.stats.errors = 1;
        record_warning(&mut result, format!("{} : racine résolue refusée", target.label));
        return result;
    }
    if target.root.is_file() {
        if excluded_paths.contains(&target.root) {
            return result;
        }
        match fs::symlink_metadata(&target.root) {
            Ok(metadata) => {
                result.stats.files_found = 1;
                if old_enough(&metadata, minimum_age) {
                    if has_multiple_hard_links(&target.root) {
                        result.stats.files_skipped += 1;
                    } else {
                        result.stats.bytes_found = metadata.len();
                        record_candidate(&mut result, &target.root);
                    }
                } else {
                    result.stats.files_skipped += 1;
                }
            }
            Err(error) => {
                result.stats.errors += 1;
                record_warning(
                    &mut result,
                    format!(
                        "{} : métadonnées indisponibles ({}): {}",
                        target.label,
                        target.root.display(),
                        error
                    ),
                );
            }
        }
        return result;
    }
    if !target.root.is_dir() {
        record_warning(&mut result, format!("{} : dossier absent ou inaccessible", target.label));
        return result;
    }

    let mut stack = vec![target.root.clone()];
    while let Some(directory) = stack.pop() {
        if cancel_requested.load(Ordering::Acquire) {
            break;
        }
        let enumeration = enumerate_directory(&directory, |entry| {
            if cancel_requested.load(Ordering::Acquire) {
                return false;
            }
            let path = entry.path;
            if excluded_paths.contains(&path) {
                return true;
            }
            if !is_safe_cleanup_path(&path, &root_refs) || entry.is_reparse_point {
                result.stats.files_skipped += 1;
                return true;
            }
            if entry.is_directory {
                // Canonicalize directories before traversing them. Regular
                // files are guarded again against links and path changes just
                // before deletion, avoiding a metadata query per file here.
                if resolves_inside_authorized_roots(&path, &root_refs) {
                    stack.push(path);
                } else {
                    result.stats.files_skipped += 1;
                }
                return true;
            }

            result.stats.files_found += 1;
            if !old_enough_at(entry.last_write_time, minimum_age) {
                result.stats.files_skipped += 1;
                return true;
            }
            if has_multiple_hard_links(&path) {
                result.stats.files_skipped += 1;
                return true;
            }

            result.stats.bytes_found = result.stats.bytes_found.saturating_add(entry.size);
            record_candidate(&mut result, &path);
            true
        });
        if let Err(error) = enumeration {
            result.stats.errors += 1;
            record_warning(
                &mut result,
                format!(
                    "{} : lecture impossible ({}): {}",
                    target.label,
                    directory.display(),
                    error
                ),
            );
        }
    }
    result
}

fn old_enough(metadata: &fs::Metadata, minimum_age: Duration) -> bool {
    metadata
        .modified()
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age >= minimum_age)
}

fn old_enough_at(modified: SystemTime, minimum_age: Duration) -> bool {
    SystemTime::now().duration_since(modified).is_ok_and(|age| age >= minimum_age)
}

#[derive(Clone, Debug)]
struct ScannedEntry {
    path: PathBuf,
    is_directory: bool,
    is_reparse_point: bool,
    size: u64,
    last_write_time: SystemTime,
}

/// Enumerates one directory. On Windows, size, attributes and timestamps come
/// from the enumeration result rather than a separate metadata query per item.
fn enumerate_directory<F>(directory: &Path, visit: F) -> std::io::Result<()>
where
    F: FnMut(ScannedEntry) -> bool,
{
    #[cfg(windows)]
    {
        enumerate_directory_windows(directory, visit)
    }
    #[cfg(not(windows))]
    {
        let mut visit = visit;
        for item in fs::read_dir(directory)? {
            let item = item?;
            let path = item.path();
            let metadata = fs::symlink_metadata(&path)?;
            let entry = ScannedEntry {
                path,
                is_directory: metadata.is_dir(),
                is_reparse_point: metadata.file_type().is_symlink(),
                size: metadata.len(),
                last_write_time: metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            };
            if !visit(entry) {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
fn enumerate_directory_windows<F>(directory: &Path, mut visit: F) -> std::io::Result<()>
where
    F: FnMut(ScannedEntry) -> bool,
{
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    use windows_sys::Win32::{
        Foundation::{
            ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES,
            ERROR_NOT_SUPPORTED, GetLastError, INVALID_HANDLE_VALUE,
        },
        Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FIND_FIRST_EX_LARGE_FETCH,
            FindClose, FindExInfoStandard, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
            WIN32_FIND_DATAW,
        },
    };

    struct FindHandle(windows_sys::Win32::Foundation::HANDLE);
    impl Drop for FindHandle {
        fn drop(&mut self) {
            unsafe { FindClose(self.0) };
        }
    }

    let pattern = directory.join("*");
    let pattern_wide = pattern.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let mut data = WIN32_FIND_DATAW::default();
    let mut handle = unsafe {
        FindFirstFileExW(
            pattern_wide.as_ptr(),
            FindExInfoStandard,
            (&mut data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            std::ptr::null(),
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        let error = unsafe { GetLastError() };
        if error == ERROR_INVALID_PARAMETER || error == ERROR_NOT_SUPPORTED {
            handle = unsafe {
                FindFirstFileExW(
                    pattern_wide.as_ptr(),
                    FindExInfoStandard,
                    (&mut data as *mut WIN32_FIND_DATAW).cast(),
                    FindExSearchNameMatch,
                    std::ptr::null(),
                    0,
                )
            };
        } else if error == ERROR_FILE_NOT_FOUND {
            return Ok(());
        } else {
            return Err(std::io::Error::from_raw_os_error(error as i32));
        }
    }
    if handle == INVALID_HANDLE_VALUE {
        let error = unsafe { GetLastError() };
        if error == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        return Err(std::io::Error::from_raw_os_error(error as i32));
    }

    let _handle = FindHandle(handle);
    loop {
        let length =
            data.cFileName.iter().position(|unit| *unit == 0).unwrap_or(data.cFileName.len());
        let name = std::ffi::OsString::from_wide(&data.cFileName[..length]);
        if name != "." && name != ".." {
            let attributes = data.dwFileAttributes;
            let file_time = (u64::from(data.ftLastWriteTime.dwHighDateTime) << 32)
                | u64::from(data.ftLastWriteTime.dwLowDateTime);
            let entry = ScannedEntry {
                path: directory.join(name),
                is_directory: attributes & FILE_ATTRIBUTE_DIRECTORY != 0,
                is_reparse_point: attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0,
                size: (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow),
                last_write_time: filetime_to_system_time(file_time),
            };
            if !visit(entry) {
                return Ok(());
            }
        }
        if unsafe { FindNextFileW(handle, &mut data) } == 0 {
            let error = unsafe { GetLastError() };
            return if error == ERROR_NO_MORE_FILES {
                Ok(())
            } else {
                Err(std::io::Error::from_raw_os_error(error as i32))
            };
        }
    }
}

#[cfg(windows)]
fn filetime_to_system_time(ticks: u64) -> SystemTime {
    const FILETIME_UNIX_EPOCH: u64 = 116_444_736_000_000_000;
    if ticks >= FILETIME_UNIX_EPOCH {
        SystemTime::UNIX_EPOCH
            + Duration::from_nanos((ticks - FILETIME_UNIX_EPOCH).saturating_mul(100))
    } else {
        SystemTime::UNIX_EPOCH
            - Duration::from_nanos((FILETIME_UNIX_EPOCH - ticks).saturating_mul(100))
    }
}

fn record_candidate(result: &mut CleanupResult, path: &Path) {
    if result.candidates.len() >= MAX_CAPTURED_CANDIDATES {
        result.candidates_truncated = true;
        return;
    }
    #[cfg(windows)]
    {
        let Ok(information) = file_information_by_path(path) else {
            result.candidates_truncated = true;
            return;
        };
        let file_index =
            (u64::from(information.nFileIndexHigh) << 32) | u64::from(information.nFileIndexLow);
        let last_write_time = (u64::from(information.ftLastWriteTime.dwHighDateTime) << 32)
            | u64::from(information.ftLastWriteTime.dwLowDateTime);
        result.candidates.push(FileCandidate {
            path: path.to_path_buf(),
            size: (u64::from(information.nFileSizeHigh) << 32)
                | u64::from(information.nFileSizeLow),
            volume_serial: information.dwVolumeSerialNumber,
            file_index,
            last_write_time,
        });
    }
    #[cfg(not(windows))]
    {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(_) => {
                result.candidates_truncated = true;
                return;
            }
        };
        let last_write_time = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|time| time.as_nanos().min(u64::MAX as u128) as u64)
            .unwrap_or_default();
        result.candidates.push(FileCandidate {
            path: path.to_path_buf(),
            size: metadata.len(),
            volume_serial: 0,
            file_index: 0,
            last_write_time,
        });
    }
}

fn has_multiple_hard_links(path: &Path) -> bool {
    #[cfg(windows)]
    {
        file_information_by_path(path)
            .map(|information| {
                information.dwFileAttributes
                    & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                    != 0
                    || information.nNumberOfLinks > 1
            })
            .unwrap_or(true)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

fn metadata_matches_candidate(path: &Path, candidate: &FileCandidate) -> bool {
    #[cfg(windows)]
    {
        file_information_by_path(path).is_ok_and(|information| {
            let file_index = (u64::from(information.nFileIndexHigh) << 32)
                | u64::from(information.nFileIndexLow);
            let file_size =
                (u64::from(information.nFileSizeHigh) << 32) | u64::from(information.nFileSizeLow);
            let last_write_time = (u64::from(information.ftLastWriteTime.dwHighDateTime) << 32)
                | u64::from(information.ftLastWriteTime.dwLowDateTime);
            information.dwVolumeSerialNumber == candidate.volume_serial
                && file_index == candidate.file_index
                && file_size == candidate.size
                && last_write_time == candidate.last_write_time
        })
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        let _ = candidate;
        true
    }
}

#[cfg(windows)]
fn file_information_by_path(
    path: &Path,
) -> std::io::Result<windows_sys::Win32::Storage::FileSystem::BY_HANDLE_FILE_INFORMATION> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
            FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle, OPEN_EXISTING,
        },
    };

    let wide = path.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    // SAFETY: chemin UTF-16 terminÃ© par NUL et accÃ¨s limitÃ© aux attributs du fichier.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error());
    }
    let mut information =
        windows_sys::Win32::Storage::FileSystem::BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: information est un buffer mutable de la taille documentÃ©e.
    let success = unsafe { GetFileInformationByHandle(handle, &mut information) };
    // SAFETY: le handle CreateFileW est fermÃ© exactement une fois.
    unsafe { CloseHandle(handle) };
    if success == 0 { Err(std::io::Error::last_os_error()) } else { Ok(information) }
}

#[cfg(windows)]
fn remove_file_by_handle(
    path: &Path,
    authorized_roots: &[&Path],
    candidate: &FileCandidate,
) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, CreateFileW, DELETE, FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileDispositionInfo,
            GetFileInformationByHandle, GetFinalPathNameByHandleW, OPEN_EXISTING,
            SetFileInformationByHandle, VOLUME_NAME_DOS,
        },
    };

    let wide = path.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    // SAFETY: chemin UTF-16 terminé par NUL et paramètres d'ouverture explicites.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            DELETE | FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error());
    }
    let outcome = (|| {
        let mut information = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: information est un buffer mutable de la taille requise.
        if unsafe { GetFileInformationByHandle(handle, &mut information) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        if information.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || information.nNumberOfLinks > 1
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "fichier lié ou point de réanalyse",
            ));
        }
        let current_size =
            (u64::from(information.nFileSizeHigh) << 32) | u64::from(information.nFileSizeLow);
        let current_index =
            (u64::from(information.nFileIndexHigh) << 32) | u64::from(information.nFileIndexLow);
        let current_write = (u64::from(information.ftLastWriteTime.dwHighDateTime) << 32)
            | u64::from(information.ftLastWriteTime.dwLowDateTime);
        if information.dwVolumeSerialNumber != candidate.volume_serial
            || current_index != candidate.file_index
            || current_size != candidate.size
            || current_write != candidate.last_write_time
        {
            return Err(std::io::Error::other("le fichier a changé depuis l'analyse"));
        }
        let mut final_buffer = vec![0u16; 32_768];
        // SAFETY: le handle reste ouvert et le buffer peut recevoir 32 768 caractères UTF-16.
        let length = unsafe {
            GetFinalPathNameByHandleW(
                handle,
                final_buffer.as_mut_ptr(),
                final_buffer.len() as u32,
                VOLUME_NAME_DOS,
            )
        };
        if length == 0 || length as usize >= final_buffer.len() {
            return Err(std::io::Error::last_os_error());
        }
        final_buffer.truncate(length as usize);
        let final_path = PathBuf::from(String::from_utf16_lossy(&final_buffer));
        if !is_safe_cleanup_path(&final_path, authorized_roots) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "la cible résolue sort des racines autorisées",
            ));
        }
        let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
        // SAFETY: la structure correspond à FileDispositionInfo et le handle identifie le fichier validé.
        let deleted = unsafe {
            SetFileInformationByHandle(
                handle,
                FileDispositionInfo,
                (&disposition as *const FILE_DISPOSITION_INFO).cast(),
                std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        };
        if deleted == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
    })();
    // SAFETY: le handle CreateFileW est fermé exactement une fois après la validation.
    unsafe { CloseHandle(handle) };
    outcome
}

#[cfg(not(windows))]
fn remove_file_by_handle(
    path: &Path,
    authorized_roots: &[&Path],
    _candidate: &FileCandidate,
) -> std::io::Result<()> {
    if !is_safe_cleanup_path(path, authorized_roots) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "racine non autorisée",
        ));
    }
    fs::remove_file(path)
}

fn record_warning(result: &mut CleanupResult, warning: String) {
    const MAX_WARNINGS: usize = 32;
    if result.warnings.len() < MAX_WARNINGS {
        result.warnings.push(warning);
    }
}

fn resolves_inside_authorized_roots(path: &Path, authorized_roots: &[&Path]) -> bool {
    path.canonicalize().is_ok_and(|resolved| is_safe_cleanup_path(&resolved, authorized_roots))
}

#[cfg(windows)]
pub(crate) fn is_reparse_point(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
    };

    let mut wide = path.as_os_str().encode_wide().collect::<Vec<_>>();
    wide.push(0);
    // SAFETY: la chaîne est terminée par NUL et le buffer reste vivant pendant l'appel.
    let attributes = unsafe { GetFileAttributesW(wide.as_ptr()) };
    attributes != INVALID_FILE_ATTRIBUTES && attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
pub(crate) fn is_reparse_point(path: &Path) -> bool {
    path.is_symlink()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            static NEXT_FIXTURE: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(0);
            let unique = format!(
                "AssistoolsCleanupTest-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos(),
                NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            );
            let path = std::env::temp_dir().join(unique);
            fs::create_dir(&path).expect("create isolated cleanup fixture");
            Self(path)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            if let (Ok(base), Ok(target)) =
                (fs::canonicalize(std::env::temp_dir()), fs::canonicalize(&self.0))
                && target.parent() == Some(base.as_path())
                && target.file_name().is_some_and(|name| {
                    name.to_string_lossy().starts_with("AssistoolsCleanupTest-")
                })
            {
                let _ = fs::remove_dir_all(target);
            }
        }
    }

    #[test]
    fn only_the_file_identity_captured_by_analysis_is_removed() {
        let fixture = Fixture::new();
        let file = fixture.0.join("candidate.tmp");
        fs::write(&file, b"fixture data").expect("write fixture file");
        let target = CleanupTarget { label: "test fixture", root: fixture.0.clone() };
        let cancelled = AtomicBool::new(false);
        let analysis = analyze_targets_detailed_with_age(
            &[target],
            std::slice::from_ref(&fixture.0),
            &cancelled,
            Duration::ZERO,
        );
        let candidates = analysis.into_iter().next().expect("one target result").candidates;
        assert_eq!(candidates.len(), 1);

        let cleaned = clean_candidates(
            &candidates,
            std::slice::from_ref(&fixture.0),
            &cancelled,
            Duration::ZERO,
            |_| {},
        );
        assert_eq!(cleaned.stats.files_deleted, 1);
        assert!(!file.exists());
    }

    #[test]
    fn changed_file_after_analysis_is_kept() {
        let fixture = Fixture::new();
        let file = fixture.0.join("candidate.tmp");
        fs::write(&file, b"before").expect("write fixture file");
        let target = CleanupTarget { label: "test fixture", root: fixture.0.clone() };
        let cancelled = AtomicBool::new(false);
        let analysis = analyze_targets_detailed_with_age(
            &[target],
            std::slice::from_ref(&fixture.0),
            &cancelled,
            Duration::ZERO,
        );
        let candidates = analysis.into_iter().next().expect("one target result").candidates;
        fs::write(&file, b"changed to a different size").expect("change fixture file");

        let cleaned = clean_candidates(
            &candidates,
            std::slice::from_ref(&fixture.0),
            &cancelled,
            Duration::ZERO,
            |_| {},
        );
        assert_eq!(cleaned.stats.files_deleted, 0);
        assert_eq!(cleaned.stats.files_skipped, 1);
        assert!(file.exists());
    }

    #[test]
    fn hard_linked_files_are_excluded_from_analysis() {
        let fixture = Fixture::new();
        let original = fixture.0.join("original.tmp");
        let alias = fixture.0.join("alias.tmp");
        fs::write(&original, b"shared fixture data").expect("write fixture file");
        if fs::hard_link(&original, &alias).is_err() {
            return;
        }
        let target = CleanupTarget { label: "test fixture", root: fixture.0.clone() };
        let result = analyze_targets_detailed_with_age(
            &[target],
            std::slice::from_ref(&fixture.0),
            &AtomicBool::new(false),
            Duration::ZERO,
        )
        .pop()
        .expect("one target result");
        assert_eq!(result.candidates.len(), 0);
        assert_eq!(result.stats.files_skipped, 2);
        assert!(original.exists() && alias.exists());
    }

    #[test]
    fn merging_over_the_candidate_cap_marks_the_result_incomplete() {
        let candidate = |index| FileCandidate {
            path: PathBuf::from(format!(r"C:\fixture\{index}.tmp")),
            size: 1,
            volume_serial: 1,
            file_index: index,
            last_write_time: 1,
        };
        let mut result = CleanupResult::default();
        result.candidates = (0..MAX_CAPTURED_CANDIDATES as u64).map(candidate).collect();
        result.merge(CleanupResult {
            candidates: vec![candidate(MAX_CAPTURED_CANDIDATES as u64)],
            ..CleanupResult::default()
        });
        assert_eq!(result.candidates.len(), MAX_CAPTURED_CANDIDATES);
        assert!(result.candidates_truncated);
    }

    #[cfg(windows)]
    #[test]
    fn file_open_without_delete_sharing_is_kept() {
        use std::{os::windows::ffi::OsStrExt, ptr};

        use windows_sys::Win32::{
            Foundation::{CloseHandle, GENERIC_READ, INVALID_HANDLE_VALUE},
            Storage::FileSystem::{
                CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE,
                OPEN_EXISTING,
            },
        };

        let fixture = Fixture::new();
        let file = fixture.0.join("locked.tmp");
        fs::write(&file, b"locked fixture data").expect("write fixture file");
        let target = CleanupTarget { label: "test fixture", root: fixture.0.clone() };
        let cancelled = AtomicBool::new(false);
        let analysis = analyze_targets_detailed_with_age(
            &[target],
            std::slice::from_ref(&fixture.0),
            &cancelled,
            Duration::ZERO,
        );
        let candidates = analysis.into_iter().next().expect("one target result").candidates;
        let wide = file.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                ptr::null_mut(),
            )
        };
        assert_ne!(handle, INVALID_HANDLE_VALUE);
        let cleaned = clean_candidates(
            &candidates,
            std::slice::from_ref(&fixture.0),
            &cancelled,
            Duration::ZERO,
            |_| {},
        );
        unsafe { CloseHandle(handle) };
        assert_eq!(cleaned.stats.files_deleted, 0);
        assert!(file.exists());
    }
}
