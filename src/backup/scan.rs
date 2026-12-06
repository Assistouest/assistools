use super::sources::BackupSource;
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};

#[derive(Clone, Debug)]
pub struct ScannedFile {
    pub path: PathBuf,
    pub archive_path: String,
    pub size: u64,
    pub timestamps: ScannedTimestamps,
    pub hydrate: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ScannedTimestamps {
    pub modified: Option<SystemTime>,
    pub accessed: Option<SystemTime>,
    pub created: Option<SystemTime>,
}

#[derive(Clone, Debug)]
pub struct ScannedDirectory {
    pub archive_path: String,
    pub timestamps: ScannedTimestamps,
}

#[derive(Clone, Debug, Default)]
pub struct ScanResult {
    pub files: Vec<ScannedFile>,
    pub directories: Vec<ScannedDirectory>,
    pub total_bytes: u64,
    pub cloud_bytes: u64,
    pub issues: Vec<String>,
    pub cancelled: bool,
}

#[cfg(test)]
pub fn scan(sources: &[BackupSource], progress: impl FnMut(usize, u64)) -> ScanResult {
    scan_cancellable_excluding(sources, &[], &AtomicBool::new(false), progress)
}

pub fn scan_cancellable_excluding(
    sources: &[BackupSource],
    excluded_roots: &[PathBuf],
    cancelled: &AtomicBool,
    mut progress: impl FnMut(usize, u64),
) -> ScanResult {
    let mut result = ScanResult::default();
    let _identity = match super::sources::InteractiveIdentity::acquire() {
        Ok(identity) => identity,
        Err(error) => {
            result.issues.push(error);
            return result;
        }
    };
    let selected_roots = sources
        .iter()
        .filter(|source| source.selected)
        .filter_map(|source| fs::canonicalize(&source.path).ok())
        .collect::<Vec<_>>();
    let onedrive_roots = sources
        .iter()
        .filter(|source| source.name.eq_ignore_ascii_case("OneDrive"))
        .flat_map(|source| {
            std::iter::once(source.path.clone()).chain(fs::canonicalize(&source.path).ok())
        })
        .collect::<Vec<_>>();
    let excluded_roots = excluded_roots
        .iter()
        .map(|path| fs::canonicalize(path).unwrap_or_else(|_| path.clone()))
        .collect::<Vec<_>>();
    for (index, source) in sources.iter().filter(|s| s.selected).enumerate() {
        let canonical_source =
            fs::canonicalize(&source.path).unwrap_or_else(|_| source.path.clone());
        let source_is_onedrive = source.name.eq_ignore_ascii_case("OneDrive")
            || onedrive_roots.iter().any(|root| path_is_within(&canonical_source, root));
        // A numbered root preserves distinct selected folders even when their names match.
        let label: String = source
            .name
            .chars()
            .map(|c| {
                if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        let prefix = format!("{:02} - {}", index + 1, label);
        let mut stack = vec![(source.path.clone(), prefix)];
        while let Some((path, archive_path)) = stack.pop() {
            if cancelled.load(Ordering::Acquire) {
                result.cancelled = true;
                return result;
            }
            if excluded_roots.iter().any(|root| path_is_within(&path, root))
                || is_assistools_temporary_path(&path)
                || is_assistools_backup_archive(&path)
            {
                continue;
            }
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) => {
                    result.issues.push(format!("{} : {error}", path.display()));
                    continue;
                }
            };
            if is_onedrive_control_file(source_is_onedrive, &path, &archive_path, &metadata) {
                continue;
            }
            let cloud = match cloud_state(&path, &metadata) {
                Ok(state) => state,
                Err(error) => {
                    result.issues.push(format!("{} : {error}", path.display()));
                    continue;
                }
            };
            if metadata.file_type().is_symlink() && !cloud.placeholder {
                let selected_source_root =
                    sources.iter().any(|source| source.selected && source.path == path);
                if selected_source_root {
                    result.issues.push(format!(
                        "{} : la source sélectionnée est elle-même un lien",
                        path.display()
                    ));
                } else {
                    match fs::canonicalize(&path) {
                        Ok(target)
                            if selected_roots.iter().any(|root| target.starts_with(root)) => {}
                        Ok(_) => result.issues.push(format!(
                            "{} : lien ignoré, sa cible n’est pas incluse dans les dossiers sélectionnés",
                            path.display()
                        )),
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                            // Dangling shortcuts often remain in Documents after a known
                            // folder is moved to another drive. They have no readable
                            // contents to include; the moved folder is scanned separately
                            // when selected as its own source.
                        }
                        Err(error) => result
                            .issues
                            .push(format!("{} : cible du lien inaccessible : {error}", path.display())),
                    }
                }
                continue;
            }
            if cloud.unsafe_reparse {
                result
                    .issues
                    .push(format!("{} : point de réanalyse non pris en charge", path.display()));
                continue;
            }
            if metadata.is_dir() {
                result.directories.push(ScannedDirectory {
                    archive_path: format!("{archive_path}/"),
                    timestamps: scanned_timestamps(&metadata, &path, &mut result.issues),
                });
                match fs::read_dir(&path) {
                    Ok(entries) => {
                        for entry in entries {
                            if cancelled.load(Ordering::Acquire) {
                                result.cancelled = true;
                                return result;
                            }
                            match entry {
                                Ok(entry) => match entry.file_name().to_str() {
                                    Some(name) => {
                                        stack.push((entry.path(), format!("{archive_path}/{name}")))
                                    }
                                    None => result.issues.push(format!(
                                        "{} : nom non représentable en UTF-8",
                                        entry.path().display()
                                    )),
                                },
                                Err(error) => {
                                    result.issues.push(format!("{} : {error}", path.display()))
                                }
                            }
                        }
                    }
                    Err(error) => result.issues.push(format!("{} : {error}", path.display())),
                }
            } else if metadata.is_file() {
                // Legacy sync clients may represent an online-only file as an
                // ordinary, empty suffix file instead of a Cloud Files reparse
                // point. Saving that marker as if it were the content would
                // incorrectly report a complete backup.
                if !cloud.placeholder
                    && path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| {
                        ["nextcloud", "owncloud", "ncplaceholder"]
                            .iter()
                            .any(|suffix| ext.eq_ignore_ascii_case(suffix))
                    })
                {
                    result.issues.push(format!("{} : possible fichier virtuel cloud ; rendez son contenu disponible localement avant la sauvegarde", path.display()));
                    continue;
                }
                result.total_bytes = result.total_bytes.saturating_add(metadata.len());
                if cloud.hydrate {
                    result.cloud_bytes = result.cloud_bytes.saturating_add(metadata.len());
                }
                let timestamps = scanned_timestamps(&metadata, &path, &mut result.issues);
                result.files.push(ScannedFile {
                    path,
                    archive_path,
                    size: metadata.len(),
                    timestamps,
                    hydrate: cloud.hydrate,
                });
                progress(result.files.len(), result.total_bytes);
            } else {
                result
                    .issues
                    .push(format!("{} : type de fichier non pris en charge", path.display()));
            }
        }
    }
    result.files.sort_by(|a, b| a.archive_path.cmp(&b.archive_path));
    result.directories.sort_by(|a, b| a.archive_path.cmp(&b.archive_path));
    result
}

fn scanned_timestamps(
    metadata: &fs::Metadata,
    path: &Path,
    issues: &mut Vec<String>,
) -> ScannedTimestamps {
    let modified = match metadata.modified() {
        Ok(value) => Some(value),
        Err(error) => {
            issues
                .push(format!("{} : date de modification indisponible : {error}", path.display()));
            None
        }
    };
    ScannedTimestamps {
        modified,
        accessed: metadata.accessed().ok(),
        created: metadata.created().ok(),
    }
}

fn is_onedrive_control_file(
    source_is_onedrive: bool,
    path: &Path,
    archive_path: &str,
    metadata: &fs::Metadata,
) -> bool {
    if !source_is_onedrive || !metadata.is_file() || archive_path.matches('/').count() != 1 {
        return false;
    }
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else { return false };
    let Some(identifier) = name.strip_prefix('.') else { return false };
    let bytes = identifier.as_bytes();
    bytes.len() == 36
        && [8, 13, 18, 23].iter().all(|index| bytes[*index] == b'-')
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| [8, 13, 18, 23].contains(&index) || byte.is_ascii_hexdigit())
}

fn is_assistools_temporary_path(path: &Path) -> bool {
    path.components().any(|component| {
        component.as_os_str().to_string_lossy().to_lowercase().starts_with(".assistools-backup-")
    })
}

fn is_assistools_backup_archive(path: &Path) -> bool {
    let is_zip = path
        .extension()
        .is_some_and(|extension| extension.to_string_lossy().eq_ignore_ascii_case("zip"));
    if !is_zip {
        return false;
    }
    if path
        .file_name()
        .is_some_and(|name| name.to_string_lossy().to_lowercase().starts_with("assistools-backup-"))
    {
        return true;
    }
    File::open(path).ok().and_then(|file| zip::ZipArchive::new(file).ok()).is_some_and(
        |mut archive| {
            archive.comment() == super::ARCHIVE_COMMENT.as_bytes()
                || archive.by_name("manifest.json").is_ok()
        },
    )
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

#[derive(Default)]
struct CloudState {
    placeholder: bool,
    hydrate: bool,
    unsafe_reparse: bool,
}

#[cfg(windows)]
fn cloud_state(path: &Path, metadata: &fs::Metadata) -> Result<CloudState, String> {
    use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        Storage::{
            CloudFilters::CfGetPlaceholderStateFromAttributeTag,
            FileSystem::{
                FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
                FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FindClose,
                FindFirstFileW, WIN32_FIND_DATAW,
            },
        },
    };
    let attrs = metadata.file_attributes();
    if attrs & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
        return Ok(CloudState {
            hydrate: attrs
                & (FILE_ATTRIBUTE_OFFLINE
                    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
                    | FILE_ATTRIBUTE_RECALL_ON_OPEN)
                != 0,
            ..Default::default()
        });
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut data = WIN32_FIND_DATAW::default();
    let handle = unsafe { FindFirstFileW(wide.as_ptr(), &mut data) };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    unsafe { FindClose(handle) };
    let state = unsafe { CfGetPlaceholderStateFromAttributeTag(attrs, data.dwReserved0) };
    classify_cloud_reparse(attrs, state)
}

#[cfg(windows)]
fn classify_cloud_reparse(attrs: u32, state: u32) -> Result<CloudState, String> {
    use windows_sys::Win32::Storage::{
        CloudFilters::{
            CF_PLACEHOLDER_STATE_INVALID, CF_PLACEHOLDER_STATE_PARTIAL,
            CF_PLACEHOLDER_STATE_PARTIALLY_ON_DISK, CF_PLACEHOLDER_STATE_PLACEHOLDER,
        },
        FileSystem::{
            FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            FILE_ATTRIBUTE_RECALL_ON_OPEN,
        },
    };
    if state == CF_PLACEHOLDER_STATE_INVALID {
        return Err("état cloud non identifiable".into());
    }
    let placeholder = state & CF_PLACEHOLDER_STATE_PLACEHOLDER != 0;
    Ok(CloudState {
        placeholder,
        hydrate: placeholder
            && (state & (CF_PLACEHOLDER_STATE_PARTIAL | CF_PLACEHOLDER_STATE_PARTIALLY_ON_DISK)
                != 0
                || attrs
                    & (FILE_ATTRIBUTE_OFFLINE
                        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
                        | FILE_ATTRIBUTE_RECALL_ON_OPEN)
                    != 0),
        unsafe_reparse: !placeholder,
    })
}

#[cfg(not(windows))]
fn cloud_state(_path: &Path, metadata: &fs::Metadata) -> Result<CloudState, String> {
    Ok(CloudState { unsafe_reparse: metadata.file_type().is_symlink(), ..Default::default() })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows_sys::Win32::Storage::CloudFilters::{
        CF_PLACEHOLDER_STATE_INVALID, CF_PLACEHOLDER_STATE_PARTIAL,
        CF_PLACEHOLDER_STATE_PLACEHOLDER,
    };

    #[test]
    fn cloud_placeholders_are_classified_without_following_unknown_reparse_points() {
        let online = classify_cloud_reparse(
            0,
            CF_PLACEHOLDER_STATE_PLACEHOLDER | CF_PLACEHOLDER_STATE_PARTIAL,
        )
        .unwrap();
        assert!(online.placeholder && online.hydrate && !online.unsafe_reparse);
        let local = classify_cloud_reparse(0, CF_PLACEHOLDER_STATE_PLACEHOLDER).unwrap();
        assert!(local.placeholder && !local.hydrate);
        let unknown = classify_cloud_reparse(0, 0).unwrap();
        assert!(unknown.unsafe_reparse);
        assert!(classify_cloud_reparse(0, CF_PLACEHOLDER_STATE_INVALID).is_err());
    }
}
