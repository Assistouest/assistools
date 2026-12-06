use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

const MAX_FILES_PER_DIRECTORY: usize = 12;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

pub fn drive_space(root: &Path) -> Option<(u64, u64)> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let wide = root.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        let mut available = 0u64;
        let mut total = 0u64;
        let mut free = 0u64;
        let success =
            unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, &mut total, &mut free) };
        (success != 0).then_some((available, total))
    }
    #[cfg(not(windows))]
    {
        let _ = root;
        None
    }
}

pub fn visible_drive_roots() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        visible_windows_drive_roots()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(windows)]
fn visible_windows_drive_roots() -> Vec<PathBuf> {
    use windows_sys::Win32::{
        Storage::FileSystem::{GetDriveTypeW, GetLogicalDriveStringsW},
        System::{
            Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
            WindowsProgramming::{DRIVE_NO_ROOT_DIR, DRIVE_UNKNOWN},
        },
    };

    const EXPLORER_POLICY_KEY: &str =
        "Software\\Microsoft\\Windows\\CurrentVersion\\Policies\\Explorer";

    let mut buffer = [0u16; 512];
    let copied =
        unsafe { GetLogicalDriveStringsW(buffer.len() as u32, buffer.as_mut_ptr()) } as usize;
    if copied == 0 || copied >= buffer.len() {
        return Vec::new();
    }

    let hidden_mask = read_hidden_drive_mask(HKEY_CURRENT_USER, EXPLORER_POLICY_KEY)
        | read_hidden_drive_mask(HKEY_LOCAL_MACHINE, EXPLORER_POLICY_KEY);
    let mut roots = buffer[..copied]
        .split(|unit| *unit == 0)
        .filter(|value| value.len() >= 3 && value[1] == b':' as u16)
        .filter_map(|value| {
            let letter = char::from_u32(value[0] as u32)?.to_ascii_uppercase();
            if !letter.is_ascii_uppercase() {
                return None;
            }
            let letter_bit = 1u32 << (letter as u32 - 'A' as u32);
            if hidden_mask & letter_bit != 0 {
                return None;
            }
            let root = String::from_utf16_lossy(value);
            let drive_type = unsafe { GetDriveTypeW(value.as_ptr()) };
            if drive_type == DRIVE_NO_ROOT_DIR || drive_type == DRIVE_UNKNOWN {
                return None;
            }
            Some(PathBuf::from(root))
        })
        .collect::<Vec<_>>();
    roots.sort_by_key(|root| root.to_string_lossy().to_ascii_uppercase());
    roots.dedup_by(|left, right| {
        left.to_string_lossy().eq_ignore_ascii_case(&right.to_string_lossy())
    });
    roots
}

#[cfg(windows)]
fn read_hidden_drive_mask(root: windows_sys::Win32::System::Registry::HKEY, subkey: &str) -> u32 {
    use std::{ffi::c_void, os::windows::ffi::OsStrExt};

    use windows_sys::Win32::System::Registry::{RRF_RT_REG_DWORD, RegGetValueW};

    let subkey = std::ffi::OsStr::new(subkey).encode_wide().chain([0]).collect::<Vec<_>>();
    let value = std::ffi::OsStr::new("NoDrives").encode_wide().chain([0]).collect::<Vec<_>>();
    let mut mask = 0u32;
    let mut byte_length = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            root,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut mask as *mut u32).cast::<c_void>(),
            &mut byte_length,
        )
    };
    if status == 0 && byte_length == std::mem::size_of::<u32>() as u32 { mask } else { 0 }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(usize)]
pub enum FileKind {
    Documents,
    Images,
    Videos,
    Audio,
    Archives,
    Applications,
    Development,
    Other,
}

impl FileKind {
    pub const COUNT: usize = 8;

    pub const ALL: [Self; Self::COUNT] = [
        Self::Documents,
        Self::Images,
        Self::Videos,
        Self::Audio,
        Self::Archives,
        Self::Applications,
        Self::Development,
        Self::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Documents => "Documents",
            Self::Images => "Images",
            Self::Videos => "Vidéos",
            Self::Audio => "Audio",
            Self::Archives => "Archives",
            Self::Applications => "Applications",
            Self::Development => "Développement",
            Self::Other => "Autres fichiers",
        }
    }

    fn classify(path: &Path) -> Self {
        let extension = path.extension().and_then(|value| value.to_str()).unwrap_or_default();
        match extension.to_ascii_lowercase().as_str() {
            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "rtf" | "odt"
            | "ods" | "odp" | "csv" | "md" => Self::Documents,
            "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "svg" | "heic" | "tif" | "tiff"
            | "raw" => Self::Images,
            "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "mpeg" | "mpg" | "m4v" => Self::Videos,
            "mp3" | "wav" | "flac" | "m4a" | "aac" | "ogg" | "wma" | "opus" => Self::Audio,
            "zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" | "iso" | "cab" | "zst" => {
                Self::Archives
            }
            "exe" | "msi" | "msix" | "dll" | "sys" | "appx" | "appxbundle" => Self::Applications,
            "rs" | "c" | "h" | "cpp" | "hpp" | "py" | "js" | "jsx" | "tsx" | "html" | "css"
            | "json" | "yaml" | "yml" | "toml" | "xml" | "sql" | "ps1" | "sh" | "ts" => {
                Self::Development
            }
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Debug)]
pub struct DiskFile {
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub kind: FileKind,
}

#[derive(Clone, Debug)]
pub struct DiskDirectory {
    pub name: String,
    pub path: PathBuf,
    pub file_id: Option<u64>,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub size_bytes: u64,
    pub kind_bytes: [u64; FileKind::COUNT],
    pub direct_kind_bytes: [u64; FileKind::COUNT],
    pub direct_file_count: u64,
    pub largest_files: Vec<DiskFile>,
}

impl DiskDirectory {
    fn new(path: PathBuf, name: String, file_id: Option<u64>, parent: Option<usize>) -> Self {
        Self {
            name,
            path,
            file_id,
            parent,
            children: Vec::new(),
            size_bytes: 0,
            kind_bytes: [0; FileKind::COUNT],
            direct_kind_bytes: [0; FileKind::COUNT],
            direct_file_count: 0,
            largest_files: Vec::new(),
        }
    }

    pub fn dominant_kind(&self) -> FileKind {
        FileKind::ALL
            .into_iter()
            .max_by_key(|kind| self.kind_bytes[*kind as usize])
            .unwrap_or(FileKind::Other)
    }
}

#[derive(Clone, Debug)]
pub struct DiskUsage {
    pub root_path: PathBuf,
    pub directories: Vec<DiskDirectory>,
    pub scanned_files: u64,
    pub scanned_directories: u64,
    pub skipped_entries: u64,
    pub size_bytes: u64,
}

impl DiskUsage {
    pub fn remove_directories_by_file_id(&mut self, file_ids: &HashSet<u64>) -> bool {
        if file_ids.is_empty() {
            return false;
        }
        let selected = self
            .directories
            .iter()
            .enumerate()
            .filter_map(|(index, directory)| {
                (index != 0 && directory.file_id.is_some_and(|id| file_ids.contains(&id)))
                    .then_some(index)
            })
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return false;
        }
        let mut removed = vec![false; self.directories.len()];
        let mut pending = selected.clone();
        let mut removed_directories = 0u64;
        let mut removed_files = 0u64;
        while let Some(index) = pending.pop() {
            if removed[index] {
                continue;
            }
            removed[index] = true;
            removed_directories = removed_directories.saturating_add(1);
            removed_files = removed_files.saturating_add(self.directories[index].direct_file_count);
            pending.extend(self.directories[index].children.iter().copied());
        }

        for directory_index in selected {
            if self.directories[directory_index].parent.is_some_and(|parent| removed[parent]) {
                continue;
            }
            let removed_size = self.directories[directory_index].size_bytes;
            let removed_kinds = self.directories[directory_index].kind_bytes;
            let mut ancestor = self.directories[directory_index].parent;
            while let Some(index) = ancestor {
                ancestor = self.directories[index].parent;
                let directory = &mut self.directories[index];
                directory.size_bytes = directory.size_bytes.saturating_sub(removed_size);
                for (total, removed) in directory.kind_bytes.iter_mut().zip(removed_kinds) {
                    *total = total.saturating_sub(removed);
                }
            }
        }
        self.scanned_directories = self.scanned_directories.saturating_sub(removed_directories);
        self.scanned_files = self.scanned_files.saturating_sub(removed_files);
        self.size_bytes = self.directories[0].size_bytes;

        let old_directories = std::mem::take(&mut self.directories);
        let mut index_map = vec![None; old_directories.len()];
        let mut retained = Vec::with_capacity(old_directories.len() - removed_directories as usize);
        for (old_index, directory) in old_directories.into_iter().enumerate() {
            if !removed[old_index] {
                index_map[old_index] = Some(retained.len());
                retained.push(directory);
            }
        }
        for directory in &mut retained {
            directory.parent = directory.parent.and_then(|index| index_map[index]);
            directory.children =
                directory.children.iter().filter_map(|index| index_map[*index]).collect();
        }
        self.directories = retained;
        true
    }
}

#[derive(Clone, Debug)]
pub struct TopFolderProgress {
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub kind_bytes: [u64; FileKind::COUNT],
    pub is_root_files: bool,
}

impl TopFolderProgress {
    fn new(name: String, path: PathBuf, is_root_files: bool) -> Self {
        Self { name, path, size_bytes: 0, kind_bytes: [0; FileKind::COUNT], is_root_files }
    }

    pub fn dominant_kind(&self) -> FileKind {
        FileKind::ALL
            .into_iter()
            .max_by_key(|kind| self.kind_bytes[*kind as usize])
            .unwrap_or(FileKind::Other)
    }
}

#[derive(Clone, Debug, Default)]
pub struct ScanProgress {
    pub scanned_files: u64,
    pub scanned_directories: u64,
    pub skipped_entries: u64,
    pub size_bytes: u64,
    pub top_folders: Vec<TopFolderProgress>,
    pub users_folders: Vec<TopFolderProgress>,
}

fn record_users_progress(
    progress: &mut ScanProgress,
    root: &Path,
    directory: &Path,
    kind_bytes: &[u64; FileKind::COUNT],
) {
    let Ok(relative) = directory.strip_prefix(root) else { return };
    let mut parts = relative.components();
    let Some(users) = parts.next() else { return };
    if !users.as_os_str().to_string_lossy().eq_ignore_ascii_case("Users") {
        return;
    }
    let (Some(profile), Some(folder)) = (parts.next(), parts.next()) else { return };
    let path = root.join(users.as_os_str()).join(profile.as_os_str()).join(folder.as_os_str());
    let index =
        progress.users_folders.iter().position(|item| item.path == path).unwrap_or_else(|| {
            progress.users_folders.push(TopFolderProgress::new(
                folder.as_os_str().to_string_lossy().into_owned(),
                path,
                false,
            ));
            progress.users_folders.len() - 1
        });
    let item = &mut progress.users_folders[index];
    for (total, bytes) in item.kind_bytes.iter_mut().zip(kind_bytes) {
        *total = total.saturating_add(*bytes);
    }
    item.size_bytes = item
        .size_bytes
        .saturating_add(kind_bytes.iter().fold(0u64, |sum, value| sum.saturating_add(*value)));
}

#[cfg(all(test, windows))]
mod users_progress_tests {
    use super::*;

    #[test]
    fn counts_nested_profile_folders_incrementally_without_other_roots() {
        let root = Path::new(r"C:\");
        let mut progress = ScanProgress::default();
        let mut sizes = [0; FileKind::COUNT];
        sizes[FileKind::Images as usize] = 100;
        record_users_progress(
            &mut progress,
            root,
            Path::new(r"C:\Users\Adrien\Pictures\Vacances"),
            &sizes,
        );
        record_users_progress(&mut progress, root, Path::new(r"C:\Users\Adrien\Pictures"), &sizes);
        record_users_progress(&mut progress, root, Path::new(r"C:\Windows\System32"), &sizes);
        assert_eq!(progress.users_folders.len(), 1);
        assert_eq!(progress.users_folders[0].name, "Pictures");
        assert_eq!(progress.users_folders[0].size_bytes, 200);
        assert_eq!(progress.users_folders[0].dominant_kind(), FileKind::Images);
    }

    #[test]
    fn batches_overlapping_deleted_directories_without_double_counting() {
        let mut root = DiskDirectory::new(PathBuf::from(r"C:\"), "C:".into(), Some(1), None);
        let mut parent =
            DiskDirectory::new(PathBuf::from(r"C:\parent"), "parent".into(), Some(2), Some(0));
        let mut child =
            DiskDirectory::new(PathBuf::from(r"C:\parent\child"), "child".into(), Some(3), Some(1));
        let mut other =
            DiskDirectory::new(PathBuf::from(r"C:\other"), "other".into(), Some(4), Some(0));
        root.children = vec![1, 3];
        root.size_bytes = 40;
        root.kind_bytes[0] = 40;
        parent.children = vec![2];
        parent.size_bytes = 30;
        parent.kind_bytes[0] = 30;
        child.size_bytes = 20;
        child.kind_bytes[0] = 20;
        child.direct_file_count = 1;
        other.size_bytes = 10;
        other.kind_bytes[0] = 10;
        other.direct_file_count = 1;
        let mut usage = DiskUsage {
            root_path: root.path.clone(),
            directories: vec![root, parent, child, other],
            scanned_files: 2,
            scanned_directories: 4,
            skipped_entries: 0,
            size_bytes: 40,
        };
        assert!(usage.remove_directories_by_file_id(&HashSet::from([2, 3])));
        assert_eq!(usage.size_bytes, 10);
        assert_eq!(usage.scanned_files, 1);
        assert_eq!(usage.scanned_directories, 2);
        assert_eq!(usage.directories[0].children, [1]);
        assert_eq!(usage.directories[1].parent, Some(0));
    }
}

pub enum DiskUsageEvent {
    Progress(ScanProgress),
    Completed(DiskUsage),
    Cancelled,
    Failed(String),
}

pub struct DiskUsageTask {
    pub events: Receiver<DiskUsageEvent>,
    cancelled: Arc<AtomicBool>,
}

impl DiskUsageTask {
    pub fn spawn(root: PathBuf) -> Result<Self, String> {
        let (sender, events) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        thread::Builder::new()
            .name("assistools-disk-usage".to_owned())
            .spawn(move || match scan_disk(root, &worker_cancelled, &sender) {
                Ok(Some(usage)) => {
                    let _ = sender.send(DiskUsageEvent::Completed(usage));
                }
                Ok(None) => {
                    let _ = sender.send(DiskUsageEvent::Cancelled);
                }
                Err(error) => {
                    let _ = sender.send(DiskUsageEvent::Failed(error));
                }
            })
            .map_err(|error| format!("Impossible de démarrer l’analyse du disque : {error}"))?;
        Ok(Self { events, cancelled })
    }

    pub fn request_stop(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Drop for DiskUsageTask {
    fn drop(&mut self) {
        self.request_stop();
    }
}

pub enum DiskUsageWatchEvent {
    DeletedDirectory(u64),
    RescanRequired(String),
    Unavailable(String),
}

pub struct DiskUsageWatchTask {
    pub events: Receiver<DiskUsageWatchEvent>,
    cancelled: Arc<AtomicBool>,
}

impl DiskUsageWatchTask {
    pub fn spawn(root: PathBuf) -> Result<Self, String> {
        let (sender, events) = mpsc::channel();
        let (ready_sender, ready_receiver) = mpsc::channel::<Result<(), String>>();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        thread::Builder::new()
            .name("assistools-usn-watch".to_owned())
            .spawn(move || {
                #[cfg(windows)]
                if let Err(failure) =
                    watch_usn_deletions(&root, &worker_cancelled, &sender, &ready_sender)
                {
                    let message = match &failure {
                        WatchFailure::RescanRequired(message)
                        | WatchFailure::Unavailable(message) => message.clone(),
                    };
                    let _ = ready_sender.send(Err(message));
                    let event = match failure {
                        WatchFailure::RescanRequired(message) => {
                            DiskUsageWatchEvent::RescanRequired(message)
                        }
                        WatchFailure::Unavailable(message) => {
                            DiskUsageWatchEvent::Unavailable(message)
                        }
                    };
                    let _ = sender.send(event);
                }
                #[cfg(not(windows))]
                {
                    let _ = root;
                    let message =
                        "Le suivi rapide nécessite un volume NTFS sous Windows".to_owned();
                    let _ = ready_sender.send(Err(message.clone()));
                    let _ = sender.send(DiskUsageWatchEvent::Unavailable(message));
                }
            })
            .map_err(|error| format!("Impossible de démarrer le suivi du disque : {error}"))?;
        match ready_receiver.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                cancelled.store(true, Ordering::Relaxed);
                return Err(error);
            }
            Err(error) => {
                cancelled.store(true, Ordering::Relaxed);
                return Err(format!("Le suivi du journal NTFS n’a pas démarré : {error}"));
            }
        }
        Ok(Self { events, cancelled })
    }

    pub fn request_stop(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Drop for DiskUsageWatchTask {
    fn drop(&mut self) {
        self.request_stop();
    }
}

#[cfg(windows)]
enum WatchFailure {
    RescanRequired(String),
    Unavailable(String),
}

#[cfg(windows)]
fn watch_usn_deletions(
    root: &Path,
    cancelled: &AtomicBool,
    sender: &Sender<DiskUsageWatchEvent>,
    ready: &Sender<Result<(), String>>,
) -> Result<(), WatchFailure> {
    use std::{ffi::OsStr, os::windows::ffi::OsStrExt, ptr};

    use windows_sys::Win32::{
        Foundation::{GENERIC_READ, GetLastError, HANDLE, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ,
            FILE_SHARE_WRITE, OPEN_EXISTING,
        },
        System::IO::DeviceIoControl,
        System::Ioctl::{
            FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_USN_JOURNAL, READ_USN_JOURNAL_DATA_V0,
            USN_JOURNAL_DATA_V0, USN_REASON_FILE_DELETE,
        },
    };

    if !is_ntfs_volume(root) {
        return Err(WatchFailure::Unavailable(
            "Le suivi rapide des suppressions nécessite un volume NTFS".to_owned(),
        ));
    }
    let root_text = root.to_string_lossy();
    let drive = root_text.chars().take(2).collect::<String>();
    if drive.len() != 2 || !drive.ends_with(':') {
        return Err(WatchFailure::Unavailable(
            "Le suivi rapide est disponible uniquement pour un volume local NTFS".to_owned(),
        ));
    }
    let volume_path = format!("\\\\.\\{drive}");
    let wide_volume = OsStr::new(&volume_path).encode_wide().chain(Some(0)).collect::<Vec<_>>();
    // SAFETY: the UTF-16 volume name is nul-terminated and the handle is closed below.
    let volume: HANDLE = unsafe {
        CreateFileW(
            wide_volume.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            ptr::null_mut(),
        )
    };
    if volume == INVALID_HANDLE_VALUE {
        return Err(WatchFailure::Unavailable(format!(
            "Ouverture du journal NTFS impossible : {}",
            windows_error(unsafe { GetLastError() })
        )));
    }
    let _volume_guard = VolumeHandle(volume);

    let mut journal = USN_JOURNAL_DATA_V0::default();
    let mut returned = 0u32;
    // SAFETY: the volume handle is valid and the output buffer matches the documented structure.
    let queried = unsafe {
        DeviceIoControl(
            volume,
            FSCTL_QUERY_USN_JOURNAL,
            ptr::null(),
            0,
            (&mut journal as *mut USN_JOURNAL_DATA_V0).cast(),
            std::mem::size_of::<USN_JOURNAL_DATA_V0>() as u32,
            &mut returned,
            ptr::null_mut(),
        )
    };
    if queried == 0 {
        return Err(WatchFailure::Unavailable(format!(
            "Lecture du journal USN impossible : {}",
            windows_error(unsafe { GetLastError() })
        )));
    }

    let journal_id = journal.UsnJournalID;
    let mut start_usn = journal.NextUsn;
    let _ = ready.send(Ok(()));
    let mut buffer = vec![0u8; 1024 * 1024];
    while !cancelled.load(Ordering::Relaxed) {
        let mut current_journal = USN_JOURNAL_DATA_V0::default();
        returned = 0;
        // SAFETY: the volume handle is valid and the output buffer matches the documented structure.
        let queried = unsafe {
            DeviceIoControl(
                volume,
                FSCTL_QUERY_USN_JOURNAL,
                ptr::null(),
                0,
                (&mut current_journal as *mut USN_JOURNAL_DATA_V0).cast(),
                std::mem::size_of::<USN_JOURNAL_DATA_V0>() as u32,
                &mut returned,
                ptr::null_mut(),
            )
        };
        if queried == 0 {
            return Err(WatchFailure::RescanRequired(format!(
                "Le journal NTFS n’est plus lisible : {}",
                windows_error(unsafe { GetLastError() })
            )));
        }
        if current_journal.UsnJournalID != journal_id
            || start_usn < current_journal.FirstUsn
            || start_usn < current_journal.LowestValidUsn
        {
            return Err(WatchFailure::RescanRequired(
                "Le journal NTFS a changé ou a supprimé des entrées anciennes".to_owned(),
            ));
        }

        let read_request = READ_USN_JOURNAL_DATA_V0 {
            StartUsn: start_usn,
            ReasonMask: USN_REASON_FILE_DELETE,
            ReturnOnlyOnClose: 0,
            Timeout: 0,
            BytesToWaitFor: 0,
            UsnJournalID: journal_id,
        };
        returned = 0;
        // SAFETY: request and output buffers remain valid for this synchronous call.
        let read_ok = unsafe {
            DeviceIoControl(
                volume,
                FSCTL_READ_USN_JOURNAL,
                (&read_request as *const READ_USN_JOURNAL_DATA_V0).cast(),
                std::mem::size_of::<READ_USN_JOURNAL_DATA_V0>() as u32,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut returned,
                ptr::null_mut(),
            )
        };
        if read_ok == 0 {
            return Err(WatchFailure::RescanRequired(format!(
                "Le journal NTFS a perdu son point de reprise : {}",
                windows_error(unsafe { GetLastError() })
            )));
        }
        if returned < std::mem::size_of::<i64>() as u32 {
            return Err(WatchFailure::RescanRequired(
                "Le journal NTFS a renvoyé un bloc incomplet".to_owned(),
            ));
        }

        let Some(next_usn) = read_i64(&buffer, 0) else {
            return Err(WatchFailure::RescanRequired(
                "Le journal NTFS a renvoyé un bloc invalide".to_owned(),
            ));
        };
        let bytes_returned = returned as usize;
        let mut offset = std::mem::size_of::<i64>();
        while offset < bytes_returned {
            let Some(record_length) = read_u32(&buffer[..bytes_returned], offset) else {
                return Err(WatchFailure::RescanRequired(
                    "Enregistrement USN incomplet".to_owned(),
                ));
            };
            let record_length = record_length as usize;
            if record_length < 60 || offset.saturating_add(record_length) > bytes_returned {
                return Err(WatchFailure::RescanRequired("Enregistrement USN invalide".to_owned()));
            }
            let Some(major_version) = read_u16(&buffer[..bytes_returned], offset + 4) else {
                return Err(WatchFailure::RescanRequired(
                    "Version d’enregistrement USN absente".to_owned(),
                ));
            };
            if major_version != 2 {
                return Err(WatchFailure::RescanRequired(
                    "Le format USN du volume n’est pas pris en charge".to_owned(),
                ));
            }
            let reason = read_u32(&buffer[..bytes_returned], offset + 40).unwrap_or_default();
            let attributes = read_u32(&buffer[..bytes_returned], offset + 52).unwrap_or_default();
            if reason & USN_REASON_FILE_DELETE != 0 && attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
                let Some(file_id) = read_u64(&buffer[..bytes_returned], offset + 8) else {
                    return Err(WatchFailure::RescanRequired(
                        "Identifiant de dossier absent du journal USN".to_owned(),
                    ));
                };
                if sender.send(DiskUsageWatchEvent::DeletedDirectory(file_id)).is_err() {
                    return Ok(());
                }
            }
            offset += record_length;
        }

        if next_usn < start_usn {
            return Err(WatchFailure::RescanRequired(
                "Le point de reprise du journal NTFS a reculé".to_owned(),
            ));
        }
        if next_usn == start_usn {
            thread::sleep(Duration::from_millis(200));
        } else {
            start_usn = next_usn;
        }
    }
    Ok(())
}

#[cfg(windows)]
fn is_ntfs_volume(root: &Path) -> bool {
    use std::{os::windows::ffi::OsStrExt, ptr};

    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW;

    let path = root.as_os_str().encode_wide().chain(Some(0)).collect::<Vec<_>>();
    let mut file_system = [0u16; 32];
    // SAFETY: path and output buffers are valid for the synchronous API call.
    let succeeded = unsafe {
        GetVolumeInformationW(
            path.as_ptr(),
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            file_system.as_mut_ptr(),
            file_system.len() as u32,
        )
    } != 0;
    if !succeeded {
        return false;
    }
    let name_length =
        file_system.iter().position(|character| *character == 0).unwrap_or(file_system.len());
    String::from_utf16_lossy(&file_system[..name_length]).eq_ignore_ascii_case("NTFS")
}

#[cfg(windows)]
struct VolumeHandle(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for VolumeHandle {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        // SAFETY: this wrapper owns the valid handle returned by CreateFileW.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
fn windows_error(code: u32) -> String {
    std::io::Error::from_raw_os_error(code as i32).to_string()
}

#[cfg(windows)]
fn read_u16(buffer: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(buffer.get(offset..offset + 2)?.try_into().ok()?))
}

#[cfg(windows)]
fn read_u32(buffer: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(buffer.get(offset..offset + 4)?.try_into().ok()?))
}

#[cfg(windows)]
fn read_u64(buffer: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_le_bytes(buffer.get(offset..offset + 8)?.try_into().ok()?))
}

#[cfg(windows)]
fn read_i64(buffer: &[u8], offset: usize) -> Option<i64> {
    Some(i64::from_le_bytes(buffer.get(offset..offset + 8)?.try_into().ok()?))
}

#[cfg(windows)]
struct MftDirectoryRecord {
    file_id: u64,
    parent_file_id: u64,
    name: String,
}

#[cfg(windows)]
struct MftFileWork {
    file_id: u64,
    parent_index: usize,
    top_index: Option<usize>,
    name: String,
    kind: FileKind,
}

#[cfg(windows)]
struct MftScanState {
    directories: Vec<DiskDirectory>,
    top_folders: Vec<TopFolderProgress>,
    progress: ScanProgress,
}

#[cfg(windows)]
fn scan_disk_mft(
    root: &Path,
    cancelled: &AtomicBool,
    sender: &Sender<DiskUsageEvent>,
) -> Result<Option<DiskUsage>, String> {
    let root_file_id = metadata_file_id(root)
        .ok_or_else(|| "L’identifiant NTFS du disque système est indisponible".to_owned())?;
    let volume = open_volume_handle(root)?;
    let mut directory_records = Vec::new();
    if !enumerate_mft_records(volume.0, cancelled, |file_id, parent_file_id, attributes, name| {
        if attributes & 0x10 != 0
            && attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
            && file_id != root_file_id
            && !name.is_empty()
            && file_id & 0x0000_FFFF_FFFF_FFFF >= 16
        {
            directory_records.push(MftDirectoryRecord { file_id, parent_file_id, name });
        }
        Ok(())
    })? {
        return Ok(None);
    }
    if cancelled.load(Ordering::Relaxed) {
        return Ok(None);
    }

    let mut children_by_parent = HashMap::<u64, Vec<MftDirectoryRecord>>::new();
    for record in directory_records {
        children_by_parent.entry(record.parent_file_id).or_default().push(record);
    }
    let root_path = root.to_path_buf();
    let mut directories = vec![DiskDirectory::new(
        root_path.clone(),
        root.display().to_string(),
        Some(root_file_id),
        None,
    )];
    let mut top_folders = Vec::new();
    let mut top_index_for_directory = vec![None];
    let mut directory_index_by_id = HashMap::from([(root_file_id, 0usize)]);
    let mut pending = VecDeque::from([(root_file_id, 0usize)]);
    while let Some((parent_file_id, parent_index)) = pending.pop_front() {
        let parent_path = directories[parent_index].path.clone();
        if let Some(children) = children_by_parent.remove(&parent_file_id) {
            for record in children {
                if directory_index_by_id.contains_key(&record.file_id) {
                    return Err("L’énumération MFT contient des identifiants de dossier en double"
                        .to_owned());
                }
                let path = parent_path.join(&record.name);
                let top_index = if parent_index == 0 {
                    let index = top_folders.len();
                    top_folders.push(TopFolderProgress::new(
                        record.name.clone(),
                        path.clone(),
                        false,
                    ));
                    Some(index)
                } else {
                    top_index_for_directory[parent_index]
                };
                let child_index = directories.len();
                directory_index_by_id.insert(record.file_id, child_index);
                directories.push(DiskDirectory::new(
                    path,
                    record.name,
                    Some(record.file_id),
                    Some(parent_index),
                ));
                top_index_for_directory.push(top_index);
                directories[parent_index].children.push(child_index);
                pending.push_back((record.file_id, child_index));
            }
        }
    }
    if directories.len() == 1 {
        return Err("La MFT ne contient aucun dossier accessible sous la racine".to_owned());
    }

    let progress = ScanProgress {
        scanned_directories: directories.len() as u64,
        top_folders: top_folders.clone(),
        ..Default::default()
    };
    let _ = sender.send(DiskUsageEvent::Progress(progress.clone()));

    let mut files = Vec::new();
    let mut seen_file_ids = HashSet::new();
    if !enumerate_mft_records(volume.0, cancelled, |file_id, parent_file_id, attributes, name| {
        if attributes & 0x10 != 0
            || attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || name.is_empty()
            || file_id & 0x0000_FFFF_FFFF_FFFF < 16
        {
            return Ok(());
        }
        let Some(&parent_index) = directory_index_by_id.get(&parent_file_id) else {
            return Ok(());
        };
        if !seen_file_ids.insert(file_id) {
            return Err(
                "L’énumération MFT contient des liens multiples non pris en charge".to_owned()
            );
        }
        let kind = FileKind::classify(Path::new(&name));
        files.push(MftFileWork {
            file_id,
            parent_index,
            top_index: top_index_for_directory[parent_index],
            name,
            kind,
        });
        Ok(())
    })? {
        return Ok(None);
    }
    if cancelled.load(Ordering::Relaxed) {
        return Ok(None);
    }

    let directory_paths =
        Arc::new(directories.iter().map(|directory| directory.path.clone()).collect::<Vec<_>>());
    let shared = Arc::new(Mutex::new(MftScanState { directories, top_folders, progress }));
    if !files.is_empty() {
        let worker_count = thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(4)
            .clamp(2, 8)
            .min(files.len());
        let chunk_size = files.len().div_ceil(worker_count);
        thread::scope(|scope| {
            for chunk in files.chunks(chunk_size) {
                let shared = Arc::clone(&shared);
                let directory_paths = Arc::clone(&directory_paths);
                let sender = sender.clone();
                let root = root.to_path_buf();
                scope.spawn(move || {
                    let volume = open_volume_handle(&root).ok();
                    let mut entries_since_report = 0usize;
                    let mut last_report = Instant::now();
                    for job in chunk {
                        if cancelled.load(Ordering::Relaxed) {
                            return;
                        }
                        let path = directory_paths[job.parent_index].join(&job.name);
                        let size = volume
                            .as_ref()
                            .and_then(|volume| allocation_size_by_id(volume.0, job.file_id))
                            .or_else(|| size_on_disk_if_file(&path));
                        let snapshot = {
                            let mut state =
                                shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                            if let Some(size_bytes) = size {
                                let mut kind_bytes = [0u64; FileKind::COUNT];
                                kind_bytes[job.kind as usize] = size_bytes;
                                record_users_progress(
                                    &mut state.progress,
                                    &root,
                                    &directory_paths[job.parent_index],
                                    &kind_bytes,
                                );
                                let directory = &mut state.directories[job.parent_index];
                                directory.direct_kind_bytes[job.kind as usize] = directory
                                    .direct_kind_bytes[job.kind as usize]
                                    .saturating_add(size_bytes);
                                directory.direct_file_count =
                                    directory.direct_file_count.saturating_add(1);
                                retain_largest_file(
                                    &mut directory.largest_files,
                                    DiskFile {
                                        name: job.name.clone(),
                                        path,
                                        size_bytes,
                                        kind: job.kind,
                                    },
                                );
                                state.progress.scanned_files =
                                    state.progress.scanned_files.saturating_add(1);
                                state.progress.size_bytes =
                                    state.progress.size_bytes.saturating_add(size_bytes);
                                if let Some(index) = job.top_index {
                                    if let Some(folder) = state.top_folders.get_mut(index) {
                                        folder.size_bytes =
                                            folder.size_bytes.saturating_add(size_bytes);
                                        folder.kind_bytes[job.kind as usize] = folder.kind_bytes
                                            [job.kind as usize]
                                            .saturating_add(size_bytes);
                                    }
                                } else if job.parent_index == 0 {
                                    let root_path = state.directories[0].path.clone();
                                    let index = root_files_index(&state.top_folders)
                                        .unwrap_or_else(|| {
                                            state.top_folders.push(TopFolderProgress::new(
                                                "Fichiers à la racine".to_owned(),
                                                root_path,
                                                true,
                                            ));
                                            state.top_folders.len() - 1
                                        });
                                    if let Some(folder) = state.top_folders.get_mut(index) {
                                        folder.size_bytes =
                                            folder.size_bytes.saturating_add(size_bytes);
                                        folder.kind_bytes[job.kind as usize] = folder.kind_bytes
                                            [job.kind as usize]
                                            .saturating_add(size_bytes);
                                    }
                                }
                            } else {
                                state.progress.skipped_entries =
                                    state.progress.skipped_entries.saturating_add(1);
                            }
                            entries_since_report += 1;
                            let report = entries_since_report >= 128
                                || last_report.elapsed() >= Duration::from_millis(300);
                            if report {
                                state.progress.top_folders = state.top_folders.clone();
                                Some(state.progress.clone())
                            } else {
                                None
                            }
                        };
                        if let Some(progress) = snapshot {
                            entries_since_report = 0;
                            last_report = Instant::now();
                            if sender.send(DiskUsageEvent::Progress(progress)).is_err() {
                                cancelled.store(true, Ordering::Relaxed);
                                return;
                            }
                        }
                    }
                    let snapshot = {
                        let mut state =
                            shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        state.progress.top_folders = state.top_folders.clone();
                        state.progress.clone()
                    };
                    let _ = sender.send(DiskUsageEvent::Progress(snapshot));
                });
            }
        });
    }
    if cancelled.load(Ordering::Relaxed) {
        return Ok(None);
    }

    let mut state = Arc::try_unwrap(shared)
        .map_err(|_| "L’analyse MFT n’a pas libéré son inventaire".to_owned())?
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut directories = std::mem::take(&mut state.directories);
    for index in (0..directories.len()).rev() {
        let (parent_index, child_size, child_kinds) = {
            let directory = &mut directories[index];
            directory.size_bytes = directory
                .direct_kind_bytes
                .iter()
                .fold(0u64, |total, bytes| total.saturating_add(*bytes));
            directory.kind_bytes = directory.direct_kind_bytes;
            (directory.parent, directory.size_bytes, directory.kind_bytes)
        };
        if let Some(parent_index) = parent_index {
            let parent = &mut directories[parent_index];
            parent.size_bytes = parent.size_bytes.saturating_add(child_size);
            for (total, child) in parent.kind_bytes.iter_mut().zip(child_kinds) {
                *total = total.saturating_add(child);
            }
        }
    }
    for directory in &mut directories {
        directory.largest_files.sort_by(|left, right| right.size_bytes.cmp(&left.size_bytes));
    }
    state.progress.size_bytes = directories[0].size_bytes;
    state.progress.scanned_directories = directories.len() as u64;

    Ok(Some(DiskUsage {
        root_path: root.to_path_buf(),
        directories,
        scanned_files: state.progress.scanned_files,
        scanned_directories: state.progress.scanned_directories,
        skipped_entries: state.progress.skipped_entries,
        size_bytes: state.progress.size_bytes,
    }))
}

#[cfg(windows)]
fn enumerate_mft_records(
    volume: windows_sys::Win32::Foundation::HANDLE,
    cancelled: &AtomicBool,
    mut callback: impl FnMut(u64, u64, u32, String) -> Result<(), String>,
) -> Result<bool, String> {
    use std::ptr;

    use windows_sys::Win32::{
        System::IO::DeviceIoControl,
        System::Ioctl::{FSCTL_ENUM_USN_DATA, MFT_ENUM_DATA_V0},
    };

    let mut start_file_reference = 0u64;
    let mut output = vec![0u8; 1024 * 1024];
    loop {
        if cancelled.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let request = MFT_ENUM_DATA_V0 {
            StartFileReferenceNumber: start_file_reference,
            LowUsn: 0,
            HighUsn: i64::MAX,
        };
        let mut returned = 0u32;
        // SAFETY: the request and output buffers remain valid for this synchronous IOCTL.
        let succeeded = unsafe {
            DeviceIoControl(
                volume,
                FSCTL_ENUM_USN_DATA,
                (&request as *const MFT_ENUM_DATA_V0).cast(),
                std::mem::size_of::<MFT_ENUM_DATA_V0>() as u32,
                output.as_mut_ptr().cast(),
                output.len() as u32,
                &mut returned,
                ptr::null_mut(),
            )
        };
        if succeeded == 0 {
            return Err(format!(
                "Énumération MFT impossible : {}",
                windows_error(unsafe { windows_sys::Win32::Foundation::GetLastError() })
            ));
        }
        let returned = returned as usize;
        if returned < 8 {
            return Ok(true);
        }
        let next_start = read_u64(&output[..returned], 0)
            .ok_or_else(|| "Position de reprise MFT invalide".to_owned())?;
        let mut offset = 8usize;
        let mut records_read = 0usize;
        while offset < returned {
            let record_length = read_u32(&output[..returned], offset)
                .ok_or_else(|| "Enregistrement MFT incomplet".to_owned())?
                as usize;
            if record_length < 60 || offset.saturating_add(record_length) > returned {
                return Err("Enregistrement MFT invalide".to_owned());
            }
            let major_version = read_u16(&output[..returned], offset + 4)
                .ok_or_else(|| "Version d’enregistrement MFT absente".to_owned())?;
            if major_version != 2 {
                return Err("Le format MFT de ce volume n’est pas pris en charge".to_owned());
            }
            let file_id = read_u64(&output[..returned], offset + 8)
                .ok_or_else(|| "Identifiant de fichier MFT absent".to_owned())?;
            let parent_file_id = read_u64(&output[..returned], offset + 16)
                .ok_or_else(|| "Identifiant parent MFT absent".to_owned())?;
            let attributes = read_u32(&output[..returned], offset + 52)
                .ok_or_else(|| "Attributs MFT absents".to_owned())?;
            let name_length = read_u16(&output[..returned], offset + 56)
                .ok_or_else(|| "Longueur de nom MFT absente".to_owned())?
                as usize;
            let name_offset = read_u16(&output[..returned], offset + 58)
                .ok_or_else(|| "Position de nom MFT absente".to_owned())?
                as usize;
            let name_start = offset.saturating_add(name_offset);
            let name_end = name_start.saturating_add(name_length);
            if name_length % 2 != 0 || name_start < offset + 60 || name_end > offset + record_length
            {
                return Err("Nom d’enregistrement MFT invalide".to_owned());
            }
            let name = output[name_start..name_end]
                .chunks_exact(2)
                .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
                .collect::<Vec<_>>();
            callback(file_id, parent_file_id, attributes, String::from_utf16_lossy(&name))?;
            records_read += 1;
            offset += record_length;
        }
        if records_read == 0 || next_start <= start_file_reference {
            return Ok(true);
        }
        start_file_reference = next_start;
    }
}

#[cfg(windows)]
fn open_volume_handle(root: &Path) -> Result<VolumeHandle, String> {
    use std::{ffi::OsStr, os::windows::ffi::OsStrExt, ptr};

    use windows_sys::Win32::{
        Foundation::{GENERIC_READ, GetLastError, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE, OPEN_EXISTING,
        },
    };

    let root_text = root.to_string_lossy();
    let drive = root_text.chars().take(2).collect::<String>();
    if drive.len() != 2 || !drive.ends_with(':') {
        return Err("L’analyse MFT nécessite une lettre de volume locale".to_owned());
    }
    let volume_path = format!("\\\\.\\{drive}");
    let wide_volume = OsStr::new(&volume_path).encode_wide().chain(Some(0)).collect::<Vec<_>>();
    // SAFETY: the UTF-16 volume name is nul-terminated; the returned handle is owned here.
    let handle = unsafe {
        CreateFileW(
            wide_volume.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(format!(
            "Ouverture du volume pour l’analyse MFT impossible : {}",
            windows_error(unsafe { GetLastError() })
        ));
    }
    Ok(VolumeHandle(handle))
}

#[cfg(windows)]
fn allocation_size_by_id(
    volume: windows_sys::Win32::Foundation::HANDLE,
    file_id: u64,
) -> Option<u64> {
    use std::ptr;

    use windows_sys::Win32::Storage::FileSystem::FileIdType;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_DESCRIPTOR, FILE_READ_ATTRIBUTES,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_STANDARD_INFO,
            FileStandardInfo, GetFileInformationByHandleEx, OpenFileById,
        },
    };
    let mut descriptor = FILE_ID_DESCRIPTOR::default();
    descriptor.dwSize = std::mem::size_of::<FILE_ID_DESCRIPTOR>() as u32;
    descriptor.Type = FileIdType;
    descriptor.Anonymous.FileId = file_id as i64;
    // SAFETY: the descriptor is initialized and the volume handle is valid.
    let file = unsafe {
        OpenFileById(
            volume,
            &descriptor,
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            ptr::null(),
            FILE_FLAG_BACKUP_SEMANTICS,
        )
    };
    if file == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut standard = FILE_STANDARD_INFO::default();
    // SAFETY: the file handle is valid and the output buffer matches FileStandardInfo.
    let succeeded = unsafe {
        GetFileInformationByHandleEx(
            file,
            FileStandardInfo,
            (&mut standard as *mut FILE_STANDARD_INFO).cast(),
            std::mem::size_of::<FILE_STANDARD_INFO>() as u32,
        )
    } != 0;
    // SAFETY: this helper owns the file handle returned by OpenFileById.
    unsafe {
        CloseHandle(file);
    }
    if succeeded && standard.AllocationSize >= 0 {
        Some(standard.AllocationSize as u64)
    } else {
        None
    }
}

#[cfg(windows)]
fn size_on_disk_if_file(path: &Path) -> Option<u64> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if metadata.is_file() && !metadata.file_type().is_symlink() && !is_reparse_point(&metadata) {
        Some(size_on_disk(path, metadata.len()))
    } else {
        None
    }
}

fn scan_disk(
    root: PathBuf,
    cancelled: &AtomicBool,
    sender: &Sender<DiskUsageEvent>,
) -> Result<Option<DiskUsage>, String> {
    #[cfg(windows)]
    match scan_disk_mft(&root, cancelled, sender) {
        Ok(Some(usage)) => return Ok(Some(usage)),
        Ok(None) if cancelled.load(Ordering::Relaxed) => return Ok(None),
        Ok(None) | Err(_) => {
            let _ = sender.send(DiskUsageEvent::Progress(ScanProgress::default()));
        }
    }
    scan_disk_parallel(root, cancelled, sender)
}

fn scan_disk_parallel(
    root: PathBuf,
    cancelled: &AtomicBool,
    sender: &Sender<DiskUsageEvent>,
) -> Result<Option<DiskUsage>, String> {
    let root_name = root.display().to_string();
    let shared = Arc::new((
        Mutex::new(ScanCoordinator {
            directories: vec![DiskDirectory::new(
                root.clone(),
                root_name,
                metadata_file_id(&root),
                None,
            )],
            top_level_for_directory: vec![None],
            top_folders: Vec::new(),
            pending: VecDeque::from([0usize]),
            progress: ScanProgress { scanned_directories: 1, ..Default::default() },
            active_workers: 0,
            finished: false,
            root_error: None,
        }),
        Condvar::new(),
    ));
    let _ = sender.send(DiskUsageEvent::Progress(ScanProgress {
        scanned_directories: 1,
        ..Default::default()
    }));

    let worker_count =
        thread::available_parallelism().map(|count| count.get()).unwrap_or(4).clamp(2, 8);
    thread::scope(|scope| {
        for _ in 0..worker_count {
            let shared = Arc::clone(&shared);
            let sender = sender.clone();
            scope.spawn(move || scan_worker(cancelled, &sender, &shared));
        }
    });

    if cancelled.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let (mut directories, mut progress) = {
        let (lock, _) = &*shared;
        let mut coordinator = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(error) = coordinator.root_error.take() {
            return Err(error);
        }
        (std::mem::take(&mut coordinator.directories), coordinator.progress.clone())
    };

    // Every child is allocated after its parent, so reverse order propagates totals
    // without recursion (and remains safe for deeply nested directory trees).
    for index in (0..directories.len()).rev() {
        let (parent_index, child_size, child_kinds) = {
            let directory = &mut directories[index];
            directory.size_bytes = directory
                .direct_kind_bytes
                .iter()
                .fold(directory.size_bytes, |total, bytes| total.saturating_add(*bytes));
            for (total, direct) in directory.kind_bytes.iter_mut().zip(directory.direct_kind_bytes)
            {
                *total = total.saturating_add(direct);
            }
            (directory.parent, directory.size_bytes, directory.kind_bytes)
        };
        if let Some(parent_index) = parent_index {
            let parent = &mut directories[parent_index];
            parent.size_bytes = parent.size_bytes.saturating_add(child_size);
            for (total, child) in parent.kind_bytes.iter_mut().zip(child_kinds) {
                *total = total.saturating_add(child);
            }
        }
    }
    for directory in &mut directories {
        directory.largest_files.sort_by(|left, right| right.size_bytes.cmp(&left.size_bytes));
    }
    progress.size_bytes = directories[0].size_bytes;
    progress.scanned_directories = directories.len() as u64;

    Ok(Some(DiskUsage {
        root_path: root,
        directories,
        scanned_files: progress.scanned_files,
        scanned_directories: progress.scanned_directories,
        skipped_entries: progress.skipped_entries,
        size_bytes: progress.size_bytes,
    }))
}

struct ScanCoordinator {
    directories: Vec<DiskDirectory>,
    top_level_for_directory: Vec<Option<usize>>,
    top_folders: Vec<TopFolderProgress>,
    pending: VecDeque<usize>,
    progress: ScanProgress,
    active_workers: usize,
    finished: bool,
    root_error: Option<String>,
}

#[derive(Default)]
struct ScanDelta {
    scanned_files: u64,
    skipped_entries: u64,
    size_bytes: u64,
    kind_bytes: [u64; FileKind::COUNT],
    has_root_file: bool,
    entries_since_report: usize,
}

impl ScanDelta {
    fn record_file(&mut self, kind: FileKind, size_bytes: u64, is_root: bool) {
        self.scanned_files = self.scanned_files.saturating_add(1);
        self.size_bytes = self.size_bytes.saturating_add(size_bytes);
        self.kind_bytes[kind as usize] = self.kind_bytes[kind as usize].saturating_add(size_bytes);
        self.has_root_file |= is_root;
        self.entries_since_report += 1;
    }

    fn has_progress(&self) -> bool {
        self.scanned_files > 0 || self.skipped_entries > 0
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

fn scan_worker(
    cancelled: &AtomicBool,
    sender: &Sender<DiskUsageEvent>,
    shared: &Arc<(Mutex<ScanCoordinator>, Condvar)>,
) {
    loop {
        let work = {
            let (lock, wake) = &**shared;
            let mut coordinator = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            loop {
                if cancelled.load(Ordering::Relaxed) || coordinator.finished {
                    return;
                }
                if let Some(index) = coordinator.pending.pop_front() {
                    coordinator.active_workers += 1;
                    let path = coordinator.directories[index].path.clone();
                    let top_index = coordinator.top_level_for_directory[index];
                    break Some((index, path, top_index));
                }
                if coordinator.active_workers == 0 {
                    coordinator.finished = true;
                    wake.notify_all();
                    return;
                }
                let result = wake.wait_timeout(coordinator, Duration::from_millis(100));
                coordinator = result.unwrap_or_else(|poisoned| poisoned.into_inner()).0;
            }
        };
        let Some((directory_index, directory_path, top_index)) = work else {
            continue;
        };

        let entries = match fs::read_dir(&directory_path) {
            Ok(entries) => entries,
            Err(error) if directory_index == 0 => {
                let (lock, wake) = &**shared;
                let mut coordinator = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                coordinator.root_error =
                    Some(format!("Impossible de lire {} : {error}", directory_path.display()));
                coordinator.active_workers = coordinator.active_workers.saturating_sub(1);
                coordinator.finished = true;
                wake.notify_all();
                return;
            }
            Err(_) => {
                let mut delta = ScanDelta::default();
                delta.skipped_entries = 1;
                let _ = publish_scan_delta(shared, sender, top_index, directory_index, &mut delta);
                finish_scan_directory(
                    shared,
                    sender,
                    directory_index,
                    &[],
                    [0; FileKind::COUNT],
                    0,
                    Vec::new(),
                );
                continue;
            }
        };

        let mut discovered_directories = Vec::new();
        let mut direct_kind_bytes = [0u64; FileKind::COUNT];
        let mut direct_file_count = 0u64;
        let mut largest_files = Vec::new();
        let mut delta = ScanDelta::default();
        let mut last_report = Instant::now();
        for entry in entries {
            if cancelled.load(Ordering::Relaxed) {
                let (lock, wake) = &**shared;
                let mut coordinator = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                coordinator.finished = true;
                wake.notify_all();
                return;
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => {
                    delta.skipped_entries = delta.skipped_entries.saturating_add(1);
                    delta.entries_since_report += 1;
                    continue;
                }
            };
            let path = entry.path();
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(_) => {
                    delta.skipped_entries = delta.skipped_entries.saturating_add(1);
                    delta.entries_since_report += 1;
                    continue;
                }
            };
            if metadata.file_type().is_symlink() || is_reparse_point(&metadata) {
                delta.skipped_entries = delta.skipped_entries.saturating_add(1);
                delta.entries_since_report += 1;
            } else if metadata.is_dir() {
                let file_id = metadata_file_id(&path);
                discovered_directories.push((
                    path,
                    entry.file_name().to_string_lossy().into_owned(),
                    file_id,
                ));
                delta.entries_since_report += 1;
            } else if metadata.is_file() {
                let size_bytes = size_on_disk(&path, metadata.len());
                let kind = FileKind::classify(&path);
                direct_kind_bytes[kind as usize] =
                    direct_kind_bytes[kind as usize].saturating_add(size_bytes);
                direct_file_count = direct_file_count.saturating_add(1);
                retain_largest_file(
                    &mut largest_files,
                    DiskFile {
                        name: entry.file_name().to_string_lossy().into_owned(),
                        path,
                        size_bytes,
                        kind,
                    },
                );
                delta.record_file(kind, size_bytes, directory_index == 0);
            } else {
                delta.skipped_entries = delta.skipped_entries.saturating_add(1);
                delta.entries_since_report += 1;
            }

            if delta.entries_since_report >= 128
                || last_report.elapsed() >= Duration::from_millis(300)
            {
                if !publish_scan_delta(shared, sender, top_index, directory_index, &mut delta) {
                    cancelled.store(true, Ordering::Relaxed);
                    let (lock, wake) = &**shared;
                    lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).finished = true;
                    wake.notify_all();
                    return;
                }
                last_report = Instant::now();
            }
        }
        let _ = publish_scan_delta(shared, sender, top_index, directory_index, &mut delta);
        finish_scan_directory(
            shared,
            sender,
            directory_index,
            &discovered_directories,
            direct_kind_bytes,
            direct_file_count,
            largest_files,
        );
    }
}

fn publish_scan_delta(
    shared: &Arc<(Mutex<ScanCoordinator>, Condvar)>,
    sender: &Sender<DiskUsageEvent>,
    top_index: Option<usize>,
    directory_index: usize,
    delta: &mut ScanDelta,
) -> bool {
    if !delta.has_progress() {
        delta.entries_since_report = 0;
        return true;
    }
    let snapshot = {
        let (lock, _) = &**shared;
        let mut coordinator = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        coordinator.progress.scanned_files =
            coordinator.progress.scanned_files.saturating_add(delta.scanned_files);
        coordinator.progress.skipped_entries =
            coordinator.progress.skipped_entries.saturating_add(delta.skipped_entries);
        coordinator.progress.size_bytes =
            coordinator.progress.size_bytes.saturating_add(delta.size_bytes);
        let root_path = coordinator.directories[0].path.clone();
        let directory_path = coordinator.directories[directory_index].path.clone();
        record_users_progress(
            &mut coordinator.progress,
            &root_path,
            &directory_path,
            &delta.kind_bytes,
        );
        if let Some(index) = top_index {
            if let Some(folder) = coordinator.top_folders.get_mut(index) {
                folder.size_bytes = folder.size_bytes.saturating_add(delta.size_bytes);
                for (total, bytes) in folder.kind_bytes.iter_mut().zip(delta.kind_bytes) {
                    *total = total.saturating_add(bytes);
                }
            }
        } else if directory_index == 0 && delta.has_root_file {
            let index = root_files_index(&coordinator.top_folders).unwrap_or_else(|| {
                let root_path = coordinator.directories[0].path.clone();
                coordinator.top_folders.push(TopFolderProgress::new(
                    "Fichiers à la racine".to_owned(),
                    root_path,
                    true,
                ));
                coordinator.top_folders.len() - 1
            });
            if let Some(folder) = coordinator.top_folders.get_mut(index) {
                folder.size_bytes = folder.size_bytes.saturating_add(delta.size_bytes);
                for (total, bytes) in folder.kind_bytes.iter_mut().zip(delta.kind_bytes) {
                    *total = total.saturating_add(bytes);
                }
            }
        }
        coordinator.progress.top_folders = coordinator.top_folders.clone();
        coordinator.progress.clone()
    };
    delta.reset();
    sender.send(DiskUsageEvent::Progress(snapshot)).is_ok()
}

fn finish_scan_directory(
    shared: &Arc<(Mutex<ScanCoordinator>, Condvar)>,
    sender: &Sender<DiskUsageEvent>,
    directory_index: usize,
    child_directories: &[(PathBuf, String, Option<u64>)],
    direct_kind_bytes: [u64; FileKind::COUNT],
    direct_file_count: u64,
    largest_files: Vec<DiskFile>,
) {
    let (lock, wake) = &**shared;
    let snapshot = {
        let mut coordinator = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(directory) = coordinator.directories.get_mut(directory_index) {
            directory.direct_kind_bytes = direct_kind_bytes;
            directory.direct_file_count = direct_file_count;
            directory.largest_files = largest_files;
        }
        for (path, name, file_id) in child_directories {
            let child_index = coordinator.directories.len();
            let top_index = if directory_index == 0 {
                let index = coordinator.top_folders.len();
                coordinator.top_folders.push(TopFolderProgress::new(
                    name.clone(),
                    path.clone(),
                    false,
                ));
                Some(index)
            } else {
                coordinator.top_level_for_directory[directory_index]
            };
            coordinator.directories.push(DiskDirectory::new(
                path.clone(),
                name.clone(),
                *file_id,
                Some(directory_index),
            ));
            coordinator.top_level_for_directory.push(top_index);
            coordinator.directories[directory_index].children.push(child_index);
            coordinator.pending.push_back(child_index);
        }
        coordinator.progress.scanned_directories =
            coordinator.progress.scanned_directories.saturating_add(child_directories.len() as u64);
        coordinator.progress.top_folders = coordinator.top_folders.clone();
        coordinator.active_workers = coordinator.active_workers.saturating_sub(1);
        coordinator.progress.clone()
    };
    wake.notify_all();
    let _ = sender.send(DiskUsageEvent::Progress(snapshot));
}

#[cfg(windows)]
fn size_on_disk(path: &Path, fallback: u64) -> u64 {
    use std::{ffi::OsStr, os::windows::ffi::OsStrExt};

    use windows_sys::Win32::{
        Foundation::{GetLastError, SetLastError},
        Storage::FileSystem::GetCompressedFileSizeW,
    };

    let path_text = path.to_string_lossy();
    let extended_path = if path_text.starts_with("\\\\?\\") {
        path_text.into_owned()
    } else if path_text.starts_with("\\\\") {
        format!("\\\\?\\UNC\\{}", &path_text[2..])
    } else {
        format!("\\\\?\\{path_text}")
    };
    let wide_path =
        OsStr::new(&extended_path).encode_wide().chain(std::iter::once(0)).collect::<Vec<_>>();
    let mut high = 0u32;
    // SAFETY: the UTF-16 path is null-terminated and remains alive for the call.
    let (low, error) = unsafe {
        SetLastError(0);
        let low = GetCompressedFileSizeW(wide_path.as_ptr(), &mut high);
        (low, GetLastError())
    };
    if low == u32::MAX && error != 0 { fallback } else { ((high as u64) << 32) | low as u64 }
}

#[cfg(not(windows))]
fn size_on_disk(_path: &Path, fallback: u64) -> u64 {
    fallback
}

#[cfg(windows)]
fn metadata_file_id(path: &Path) -> Option<u64> {
    use std::{ffi::OsStr, os::windows::ffi::OsStrExt, ptr};

    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_ATTRIBUTE_NORMAL,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE, GetFileInformationByHandle, OPEN_EXISTING,
        },
    };

    let path_text = path.to_string_lossy();
    let extended_path = if path_text.starts_with("\\\\?\\") {
        path_text.into_owned()
    } else if path_text.starts_with("\\\\") {
        format!("\\\\?\\UNC\\{}", &path_text[2..])
    } else {
        format!("\\\\?\\{path_text}")
    };
    let wide_path =
        OsStr::new(&extended_path).encode_wide().chain(std::iter::once(0)).collect::<Vec<_>>();
    // SAFETY: the UTF-16 path is nul-terminated; directory handles use backup semantics.
    let handle = unsafe {
        CreateFileW(
            wide_path.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_ATTRIBUTE_NORMAL,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is valid and the output buffer matches the documented structure.
    let succeeded = unsafe { GetFileInformationByHandle(handle, &mut information) } != 0;
    // SAFETY: this function owns the handle returned by CreateFileW.
    unsafe {
        CloseHandle(handle);
    }
    succeeded
        .then_some(((information.nFileIndexHigh as u64) << 32) | information.nFileIndexLow as u64)
}

#[cfg(not(windows))]
fn metadata_file_id(_path: &Path) -> Option<u64> {
    None
}

fn retain_largest_file(files: &mut Vec<DiskFile>, candidate: DiskFile) {
    if files.len() < MAX_FILES_PER_DIRECTORY {
        files.push(candidate);
        return;
    }
    if let Some((smallest_index, smallest)) =
        files.iter().enumerate().min_by_key(|(_, file)| file.size_bytes)
        && candidate.size_bytes > smallest.size_bytes
    {
        files[smallest_index] = candidate;
    }
}

fn root_files_index(top_folders: &[TopFolderProgress]) -> Option<usize> {
    top_folders.iter().position(|folder| folder.is_root_files)
}

#[cfg(windows)]
fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_metadata: &fs::Metadata) -> bool {
    false
}
