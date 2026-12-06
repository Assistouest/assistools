use super::{create::CompressionMode, scan::ScanResult};
use std::{
    collections::BTreeMap,
    fs::File,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

/// Reserves space for the selected output mode and online-only source files.
pub fn preflight(
    scan: &ScanResult,
    destination: &Path,
    compression: CompressionMode,
) -> Result<(), String> {
    preflight_with_mode(scan, destination, compression, volume, free_space, network_available)
}

#[cfg(test)]
fn preflight_with(
    scan: &ScanResult,
    destination: &Path,
    volume: impl Fn(&Path) -> Result<PathBuf, String>,
    free_space: impl Fn(&Path) -> Result<u64, String>,
    network_available: impl Fn() -> bool,
) -> Result<(), String> {
    preflight_with_mode(
        scan,
        destination,
        CompressionMode::Deflate,
        volume,
        free_space,
        network_available,
    )
}

fn preflight_with_mode(
    scan: &ScanResult,
    destination: &Path,
    compression: CompressionMode,
    volume: impl Fn(&Path) -> Result<PathBuf, String>,
    free_space: impl Fn(&Path) -> Result<u64, String>,
    network_available: impl Fn() -> bool,
) -> Result<(), String> {
    let parent = destination.parent().ok_or("Destination invalide")?;
    let mut volumes: BTreeMap<PathBuf, u64> = BTreeMap::new();
    let root = volume(parent)?;
    let overhead = (scan.files.len() as u64).saturating_mul(4096).saturating_add(16 * 1024 * 1024);
    let output_multiplier = if compression == CompressionMode::Stored { 1 } else { 2 };
    let compression_margin =
        if compression == CompressionMode::Stored { 0 } else { scan.total_bytes / 50 };
    volumes.insert(
        root,
        scan.total_bytes
            .saturating_mul(output_multiplier)
            .saturating_add(compression_margin)
            .saturating_add(overhead),
    );
    for file in scan.files.iter().filter(|file| file.hydrate) {
        let root = volume(&file.path)?;
        let needed = volumes.entry(root).or_default();
        *needed = needed.saturating_add(file.size);
    }
    for (root, needed) in volumes {
        let free = free_space(&root)?;
        if free < needed {
            return Err(format!(
                "Espace insuffisant sur {} : {} octets nécessaires, {} disponibles.",
                root.display(),
                needed,
                free
            ));
        }
    }
    if scan.files.iter().any(|file| file.hydrate) && !network_available() {
        return Err(
            "Windows ne détecte pas de connexion réseau pour télécharger les fichiers en ligne."
                .to_owned(),
        );
    }
    Ok(())
}

#[cfg(windows)]
fn volume(path: &Path) -> Result<PathBuf, String> {
    use std::{
        ffi::OsString,
        os::windows::ffi::{OsStrExt, OsStringExt},
    };
    use windows_sys::Win32::Storage::FileSystem::GetVolumePathNameW;
    let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut result = vec![0u16; 32_768];
    let ok = unsafe { GetVolumePathNameW(wide.as_ptr(), result.as_mut_ptr(), result.len() as u32) };
    if ok == 0 {
        return Err(format!(
            "Volume de {} inaccessible : {}",
            path.display(),
            std::io::Error::last_os_error()
        ));
    }
    let end = result.iter().position(|v| *v == 0).unwrap_or(result.len());
    Ok(PathBuf::from(OsString::from_wide(&result[..end])))
}

#[cfg(windows)]
fn free_space(path: &Path) -> Result<u64, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut available = 0u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(format!(
            "Espace libre de {} indisponible : {}",
            path.display(),
            std::io::Error::last_os_error()
        ));
    }
    Ok(available)
}

#[cfg(windows)]
fn network_available() -> bool {
    unsafe {
        windows_sys::Win32::Networking::WinInet::InternetGetConnectedState(std::ptr::null_mut(), 0)
            != 0
    }
}

#[cfg(windows)]
pub fn hydrate(
    path: &Path,
    cancelled: &AtomicBool,
    mut progress: impl FnMut(Option<u64>),
) -> Result<(), String> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::{
        Foundation::{ERROR_IO_INCOMPLETE, ERROR_OPERATION_ABORTED, GetLastError},
        Storage::{
            CloudFilters::{CF_HYDRATE_FLAG_NONE, CfHydratePlaceholder},
            FileSystem::FILE_FLAG_OVERLAPPED,
        },
        System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
    };

    let _identity = super::sources::InteractiveIdentity::acquire()?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OVERLAPPED)
        .open(path)
        .map_err(|e| format!("Ouverture du fichier cloud impossible : {e}"))?;
    let handle = file.as_raw_handle() as _;
    let mut overlapped = OVERLAPPED::default();
    progress(placeholder_bytes_on_disk(&file));
    let result =
        unsafe { CfHydratePlaceholder(handle, 0, -1, CF_HYDRATE_FLAG_NONE, &mut overlapped) };
    // HRESULT_FROM_WIN32(ERROR_IO_PENDING), returned when hydration continues
    // asynchronously on an overlapped file handle.
    const HRESULT_IO_PENDING: i32 = 0x8007_03E5u32 as i32;
    if result == HRESULT_IO_PENDING {
        loop {
            if cancelled.load(Ordering::Acquire) {
                unsafe { CancelIoEx(handle, &overlapped) };
                let mut transferred = 0;
                unsafe { GetOverlappedResult(handle, &overlapped, &mut transferred, 1) };
                return Err("Téléchargement cloud annulé".to_owned());
            }
            let mut transferred = 0;
            if unsafe { GetOverlappedResult(handle, &overlapped, &mut transferred, 0) } != 0 {
                break;
            }
            let error = unsafe { GetLastError() };
            if error != ERROR_IO_INCOMPLETE {
                if cancelled.load(Ordering::Acquire) && error == ERROR_OPERATION_ABORTED {
                    return Err("Téléchargement cloud annulé".to_owned());
                }
                return Err(format!("Téléchargement cloud impossible (erreur {error})"));
            }
            progress(placeholder_bytes_on_disk(&file));
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    } else if result < 0 {
        return Err(format!("Téléchargement cloud impossible (0x{:08X})", result as u32));
    }
    progress(placeholder_bytes_on_disk(&file));
    Ok(())
}

#[cfg(windows)]
fn placeholder_bytes_on_disk(file: &File) -> Option<u64> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::CloudFilters::{
        CF_PLACEHOLDER_INFO_STANDARD, CF_PLACEHOLDER_MAX_FILE_IDENTITY_LENGTH,
        CF_PLACEHOLDER_STANDARD_INFO, CfGetPlaceholderInfo,
    };
    // The structure has a variable-length file identity after its fixed header.
    let capacity = std::mem::size_of::<CF_PLACEHOLDER_STANDARD_INFO>()
        + CF_PLACEHOLDER_MAX_FILE_IDENTITY_LENGTH as usize;
    let mut buffer = vec![0u64; capacity.div_ceil(std::mem::size_of::<u64>())];
    let mut returned = 0;
    let result = unsafe {
        CfGetPlaceholderInfo(
            file.as_raw_handle() as _,
            CF_PLACEHOLDER_INFO_STANDARD,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * std::mem::size_of::<u64>()) as u32,
            &mut returned,
        )
    };
    let minimum = std::mem::offset_of!(CF_PLACEHOLDER_STANDARD_INFO, OnDiskDataSize)
        + std::mem::size_of::<i64>();
    if result < 0 || (returned as usize) < minimum {
        return None;
    }
    let info = unsafe { &*buffer.as_ptr().cast::<CF_PLACEHOLDER_STANDARD_INFO>() };
    u64::try_from(info.OnDiskDataSize).ok()
}

#[cfg(not(windows))]
fn volume(path: &Path) -> Result<PathBuf, String> {
    Ok(path.to_path_buf())
}
#[cfg(not(windows))]
fn free_space(_path: &Path) -> Result<u64, String> {
    Err("Vérification d’espace indisponible".into())
}
#[cfg(not(windows))]
fn network_available() -> bool {
    false
}
#[cfg(not(windows))]
pub fn hydrate(
    _path: &Path,
    _cancelled: &AtomicBool,
    _progress: impl FnMut(Option<u64>),
) -> Result<(), String> {
    Err("Téléchargement cloud indisponible".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::scan::{ScannedFile, ScannedTimestamps};

    #[test]
    fn preflight_counts_destination_and_cloud_space_on_the_same_volume() {
        let scan = ScanResult {
            total_bytes: 100,
            cloud_bytes: 100,
            files: vec![ScannedFile {
                path: PathBuf::from("source/cloud"),
                archive_path: "cloud".into(),
                size: 100,
                timestamps: ScannedTimestamps::default(),
                hydrate: true,
            }],
            ..ScanResult::default()
        };
        let volume = |_: &Path| Ok(PathBuf::from("same-volume"));
        let base = 16 * 1024 * 1024 + 4096 + 202;
        let insufficient = preflight_with(
            &scan,
            Path::new("target/archive.zip"),
            volume,
            |_| Ok(base + 99),
            || true,
        );
        assert!(insufficient.unwrap_err().contains("Espace insuffisant"));
        let offline = preflight_with(
            &scan,
            Path::new("target/archive.zip"),
            volume,
            |_| Ok(base + 100),
            || false,
        );
        assert!(offline.unwrap_err().contains("connexion réseau"));
        assert!(
            preflight_with(
                &scan,
                Path::new("target/archive.zip"),
                volume,
                |_| Ok(base + 100),
                || true
            )
            .is_ok()
        );
    }
}
