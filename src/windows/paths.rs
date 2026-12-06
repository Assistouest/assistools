use std::path::PathBuf;

/// Racine dédiée aux journaux et fichiers temporaires propres à Assistools.
///
/// Le nettoyage réel n'utilisera pas ce chemin sans passer par la barrière
/// `maintenance::filesystem::is_safe_cleanup_path`.
pub fn assistools_temp_directory() -> PathBuf {
    std::env::temp_dir().join("Assistools")
}

pub fn profile_directory() -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_Profile)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| "le profil Windows n'est pas disponible".to_owned())
    }
}

pub fn local_app_data_directory() -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_LocalAppData)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| "LocalAppData n'est pas disponible".to_owned())
    }
}

pub fn roaming_app_data_directory() -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_RoamingAppData)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| "AppData itinérant n'est pas disponible".to_owned())
    }
}

#[cfg(windows)]
pub fn known_folder(folder_id: &windows_sys::core::GUID) -> Result<PathBuf, String> {
    known_folder_for_token(folder_id, std::ptr::null_mut())
}

#[cfg(windows)]
pub fn known_folder_for_token(
    folder_id: &windows_sys::core::GUID,
    token: windows_sys::Win32::Foundation::HANDLE,
) -> Result<PathBuf, String> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};

    use windows_sys::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    };

    let mut buffer = std::ptr::null_mut();
    // SAFETY: Windows initialise une chaîne COM si l'appel réussit.
    let result =
        unsafe { SHGetKnownFolderPath(folder_id, KF_FLAG_DEFAULT as u32, token, &mut buffer) };
    if result < 0 || buffer.is_null() {
        return Err(format!("SHGetKnownFolderPath a échoué (HRESULT 0x{:08X})", result as u32));
    }
    let mut length = 0usize;
    // SAFETY: buffer est une chaîne UTF-16 terminée par NUL retournée par Windows.
    while unsafe { *buffer.add(length) } != 0 {
        length += 1;
    }
    // SAFETY: buffer contient `length` unités UTF-16 lisibles.
    let value = unsafe { OsString::from_wide(std::slice::from_raw_parts(buffer, length)) };
    // SAFETY: SHGetKnownFolderPath alloue la chaîne avec l'allocateur COM.
    unsafe { CoTaskMemFree(buffer.cast()) };
    let path = PathBuf::from(value);
    if !path.is_absolute() {
        return Err("le dossier connu retourné par Windows n'est pas absolu".to_owned());
    }
    Ok(path)
}

#[cfg(windows)]
pub fn windows_directory() -> Result<PathBuf, String> {
    use windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW;

    let mut buffer = vec![0u16; 32_768];
    // SAFETY: le buffer est mutable, valide et sa taille est fournie à l'API.
    let length = unsafe { GetWindowsDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
    if length == 0 || length as usize >= buffer.len() {
        return Err("GetWindowsDirectoryW a échoué".to_owned());
    }
    buffer.truncate(length as usize);
    Ok(PathBuf::from(String::from_utf16_lossy(&buffer)))
}

#[cfg(not(windows))]
pub fn windows_directory() -> Result<PathBuf, String> {
    Err("les chemins Windows ne sont disponibles que sur Windows".to_owned())
}

#[cfg(windows)]
pub fn system_directory() -> Result<PathBuf, String> {
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    let mut buffer = vec![0u16; 32_768];
    // SAFETY: le buffer est mutable, valide et sa taille est fournie à l'API.
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
    if length == 0 || length as usize >= buffer.len() {
        return Err("GetSystemDirectoryW a échoué".to_owned());
    }
    buffer.truncate(length as usize);
    Ok(PathBuf::from(String::from_utf16_lossy(&buffer)))
}

#[cfg(not(windows))]
pub fn system_directory() -> Result<PathBuf, String> {
    Err("les chemins Windows ne sont disponibles que sur Windows".to_owned())
}
