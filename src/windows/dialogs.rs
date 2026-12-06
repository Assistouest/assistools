use std::path::{Path, PathBuf};

#[cfg(windows)]
pub fn save_zip_file(default_directory: &Path, suggested: &str) -> Result<Option<PathBuf>, String> {
    use std::{
        ffi::OsString,
        os::windows::ffi::{OsStrExt, OsStringExt},
    };
    use windows_sys::Win32::UI::Controls::Dialogs::{
        CommDlgExtendedError, GetSaveFileNameW, OFN_EXPLORER, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };
    let mut buffer = vec![0u16; 32_768];
    let initial: Vec<_> = suggested.encode_utf16().collect();
    if initial.len() >= buffer.len() {
        return Err("Nom de fichier trop long".into());
    }
    buffer[..initial.len()].copy_from_slice(&initial);
    let filter: Vec<_> = "Archives ZIP\0*.zip\0Tous les fichiers\0*.*\0\0".encode_utf16().collect();
    let extension: Vec<_> = "zip\0".encode_utf16().collect();
    let initial_directory: Vec<_> =
        default_directory.as_os_str().encode_wide().chain([0]).collect();
    let mut dialog: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    dialog.hwndOwner =
        unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() };
    dialog.lpstrFilter = filter.as_ptr();
    dialog.lpstrFile = buffer.as_mut_ptr();
    dialog.nMaxFile = buffer.len() as u32;
    dialog.lpstrDefExt = extension.as_ptr();
    dialog.lpstrInitialDir = initial_directory.as_ptr();
    dialog.Flags = OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST;
    // The buffers remain valid for the duration of the native modal dialog.
    let ok = unsafe { GetSaveFileNameW(&mut dialog) };
    if ok == 0 {
        let error = unsafe { CommDlgExtendedError() };
        return if error == 0 {
            Ok(None)
        } else {
            Err(format!("Boîte de dialogue Windows : erreur 0x{error:08X}"))
        };
    }
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    Ok(Some(PathBuf::from(OsString::from_wide(&buffer[..end]))))
}

#[cfg(windows)]
pub fn choose_folder(owner: usize) -> Result<Option<PathBuf>, String> {
    choose_folder_sta(owner)
}

#[cfg(windows)]
fn choose_folder_sta(owner: usize) -> Result<Option<PathBuf>, String> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows_sys::Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
        UI::Shell::{
            BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW, GPFIDL_DEFAULT,
            SHBrowseForFolderW, SHGetPathFromIDListEx,
        },
    };
    let initialized = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
    if initialized < 0 {
        return Err(format!(
            "Initialisation de la boîte Windows impossible (0x{:08X}).",
            initialized as u32
        ));
    }
    struct ComGuard;
    impl Drop for ComGuard {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    let _com = ComGuard;
    let title: Vec<_> = "Choisir un dossier à sauvegarder\0".encode_utf16().collect();
    let mut browse: BROWSEINFOW = unsafe { std::mem::zeroed() };
    browse.hwndOwner = owner as _;
    browse.lpszTitle = title.as_ptr();
    browse.ulFlags = BIF_NEWDIALOGSTYLE | BIF_RETURNONLYFSDIRS;
    let pidl = unsafe { SHBrowseForFolderW(&browse) };
    if pidl.is_null() {
        return Ok(None);
    }
    let mut buffer = vec![0u16; 32_768];
    let ok = unsafe {
        SHGetPathFromIDListEx(pidl, buffer.as_mut_ptr(), buffer.len() as u32, GPFIDL_DEFAULT)
    };
    unsafe {
        CoTaskMemFree(pidl.cast());
    }
    if ok == 0 {
        return Err("Impossible de lire le dossier sélectionné.".into());
    }
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    Ok(Some(PathBuf::from(OsString::from_wide(&buffer[..end]))))
}

#[cfg(not(windows))]
pub fn save_zip_file(
    _default_directory: &Path,
    _suggested: &str,
) -> Result<Option<PathBuf>, String> {
    Err("Fonction disponible uniquement sous Windows.".into())
}
#[cfg(not(windows))]
pub fn choose_folder(_owner: usize) -> Result<Option<PathBuf>, String> {
    Err("Fonction disponible uniquement sous Windows.".into())
}
