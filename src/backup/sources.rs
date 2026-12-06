use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct BackupSource {
    pub name: String,
    pub path: PathBuf,
    pub selected: bool,
    pub custom: bool,
}

#[derive(Default)]
pub struct Discovery {
    pub sources: Vec<BackupSource>,
    pub warnings: Vec<String>,
}

#[cfg(windows)]
pub fn discover() -> Discovery {
    use windows_sys::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Favorites,
        FOLDERID_Music, FOLDERID_Pictures, FOLDERID_SavedGames, FOLDERID_SkyDrive, FOLDERID_Videos,
    };
    let mut discovery = Discovery::default();
    let shell_token = interactive_shell_token();
    if shell_token.is_err() {
        discovery.warnings.push("Profil de la session interactive indisponible : vérifiez les dossiers proposés avant de continuer.".to_owned());
        if matches!(
            crate::windows::privileges::current_process_matches_interactive_shell(),
            Ok(false)
        ) {
            return discovery;
        }
    }
    let token = shell_token.as_ref().map_or(std::ptr::null_mut(), |token| token.0);
    for (name, id) in [
        ("Bureau", &FOLDERID_Desktop),
        ("Documents", &FOLDERID_Documents),
        ("Téléchargements", &FOLDERID_Downloads),
        ("Images", &FOLDERID_Pictures),
        ("Vidéos", &FOLDERID_Videos),
        ("Musique", &FOLDERID_Music),
        ("Favoris", &FOLDERID_Favorites),
        ("Parties enregistrées", &FOLDERID_SavedGames),
        ("OneDrive", &FOLDERID_SkyDrive),
    ] {
        match crate::windows::paths::known_folder_for_token(id, token) {
            Ok(path) => match std::fs::metadata(&path) {
                Ok(metadata) if metadata.is_dir() => {
                    add_unique(&mut discovery.sources, name.to_owned(), path)
                }
                Ok(_) => discovery
                    .warnings
                    .push(format!("{name} : le chemin indiqué par Windows n’est pas un dossier.")),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    discovery.warnings.push(format!("{name} : dossier inaccessible : {error}"))
                }
            },
            Err(error) if name != "OneDrive" => {
                discovery.warnings.push(format!("{name} : {error}"))
            }
            Err(_) => {}
        }
    }
    let impersonated = !token.is_null()
        && unsafe { windows_sys::Win32::Security::ImpersonateLoggedOnUser(token) } != 0;
    let same_user =
        matches!(crate::windows::privileges::current_process_matches_interactive_shell(), Ok(true));
    let shell_sid = if !same_user && !token.is_null() { token_sid(token).ok() } else { None };
    if (impersonated || same_user) && (same_user || shell_sid.is_some()) {
        if let Err(error) = discover_cloud_roots(&mut discovery.sources, shell_sid.as_deref()) {
            discovery
                .warnings
                .push(format!("Dossiers cloud non détectés automatiquement : {error}"));
        }
    } else {
        discovery.warnings.push("Racines cloud de la session interactive non disponibles ; ajoutez-les manuellement si nécessaire.".to_owned());
    }
    if let Err(error) = discover_nextcloud_config(&mut discovery.sources, token) {
        discovery.warnings.push(format!("Dossiers Nextcloud : {error}"));
    }
    if impersonated {
        unsafe { windows_sys::Win32::Security::RevertToSelf() };
    }
    discovery
}

#[cfg(windows)]
fn token_sid(token: windows_sys::Win32::Foundation::HANDLE) -> Result<String, String> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::ConvertSidToStringSidW, GetTokenInformation, TOKEN_USER, TokenUser,
        },
    };
    let mut length = 0u32;
    unsafe { GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut length) };
    if length == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    // TOKEN_USER contains pointers; allocate with its required alignment.
    let words = (length as usize).div_ceil(std::mem::size_of::<usize>());
    let mut buffer = vec![0usize; words];
    let ok = unsafe {
        GetTokenInformation(token, TokenUser, buffer.as_mut_ptr().cast(), length, &mut length)
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    let mut result = std::ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut result) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let mut len = 0usize;
    while unsafe { *result.add(len) } != 0 {
        len += 1;
    }
    let value = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(result, len) });
    unsafe { LocalFree(result.cast()) };
    Ok(value)
}

#[cfg(windows)]
struct ShellToken(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl Drop for ShellToken {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

/// Keeps file access in the interactive user's security context when UAC was
/// satisfied using credentials belonging to a different administrator.
#[cfg(windows)]
pub struct InteractiveIdentity {
    token: Option<ShellToken>,
}

#[cfg(windows)]
impl InteractiveIdentity {
    pub fn acquire() -> Result<Self, String> {
        static SAME_USER: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        if SAME_USER.get().is_some() {
            return Ok(Self { token: None });
        }
        match crate::windows::privileges::current_process_matches_interactive_shell() {
            Ok(true) => {
                let _ = SAME_USER.set(());
                return Ok(Self { token: None });
            }
            // The discovery page explicitly warns when the interactive Shell
            // cannot be queried; manually selected paths remain usable.
            Err(_) => return Ok(Self { token: None }),
            Ok(false) => {}
        }
        let token = interactive_shell_token()
            .map_err(|e| format!("Profil Windows interactif inaccessible : {e}"))?;
        if unsafe { windows_sys::Win32::Security::ImpersonateLoggedOnUser(token.0) } == 0 {
            return Err(format!(
                "Impossible d’accéder aux fichiers du profil connecté : {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(Self { token: Some(token) })
    }
}

#[cfg(windows)]
impl Drop for InteractiveIdentity {
    fn drop(&mut self) {
        if self.token.is_some() {
            unsafe { windows_sys::Win32::Security::RevertToSelf() };
        }
    }
}

#[cfg(not(windows))]
pub struct InteractiveIdentity;
#[cfg(not(windows))]
impl InteractiveIdentity {
    pub fn acquire() -> Result<Self, String> {
        Ok(Self)
    }
}

#[cfg(windows)]
fn interactive_shell_token() -> Result<ShellToken, String> {
    use windows_sys::Win32::{
        Security::{TOKEN_DUPLICATE, TOKEN_IMPERSONATE, TOKEN_QUERY},
        System::Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION},
        UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId},
    };
    let window = unsafe { GetShellWindow() };
    if window.is_null() {
        return Err("Shell introuvable".into());
    }
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    if pid == 0 {
        return Err("Processus Shell introuvable".into());
    }
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let mut token = std::ptr::null_mut();
    let ok = unsafe {
        OpenProcessToken(process, TOKEN_QUERY | TOKEN_IMPERSONATE | TOKEN_DUPLICATE, &mut token)
    };
    unsafe { windows_sys::Win32::Foundation::CloseHandle(process) };
    if ok == 0 { Err(std::io::Error::last_os_error().to_string()) } else { Ok(ShellToken(token)) }
}

/// Nextcloud can synchronize ordinary directories without registering a Cloud
/// Files sync root. Its documented per-user settings file supplies those roots;
/// only the localPath keys are inspected and the settings are never changed.
#[cfg(windows)]
fn discover_nextcloud_config(
    sources: &mut Vec<BackupSource>,
    token: windows_sys::Win32::Foundation::HANDLE,
) -> Result<(), String> {
    let path = crate::windows::paths::known_folder_for_token(
        &windows_sys::Win32::UI::Shell::FOLDERID_RoamingAppData,
        token,
    )?
    .join("Nextcloud")
    .join("nextcloud.cfg");
    if !path.is_file() {
        return Ok(());
    }
    if std::fs::metadata(&path).map_err(|e| e.to_string())?.len() > 4 * 1024 * 1024 {
        return Err("configuration trop volumineuse pour être lue intégralement".into());
    }
    // QSettings INI values are UTF-8, whereas the Win32 profile APIs decode
    // UTF-8 files without a UTF-16 BOM using the legacy Windows code page.
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|e| format!("lecture de la configuration impossible : {e}"))?
        .take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err("configuration trop volumineuse pour être lue intégralement".into());
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| "configuration Nextcloud non UTF-8")?;
    for folder in nextcloud_paths(text)? {
        if folder.is_absolute() && folder.is_dir() {
            add_unique(sources, "Nextcloud".to_owned(), folder);
        } else {
            return Err("un dossier configuré est inaccessible ; ajoutez-le manuellement".into());
        }
    }
    Ok(())
}

#[cfg(any(test, windows))]
fn nextcloud_paths(text: &str) -> Result<Vec<PathBuf>, String> {
    let mut paths = Vec::new();
    let mut accounts = false;
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.starts_with('[') && line.ends_with(']') {
            accounts = line[1..line.len() - 1].eq_ignore_ascii_case("Accounts");
            continue;
        }
        if !accounts {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let key = key.to_ascii_lowercase();
        if !(key.contains("\\folders\\")
            || key.contains("\\folderswithplaceholders\\")
            || key.contains("\\multifolders\\"))
            || !key.ends_with("\\localpath")
        {
            continue;
        }
        let value = value.trim();
        let quoted = value.starts_with('"') && value.ends_with('"') && value.len() >= 2;
        let value = if quoted { &value[1..value.len() - 1] } else { value };
        if !quoted && value.contains(',') {
            return Err("chemin Nextcloud ambigu dans la configuration".into());
        }
        let mut output = Vec::<u16>::new();
        let mut chars = value.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch != '\\' {
                let mut buf = [0u16; 2];
                output.extend_from_slice(ch.encode_utf16(&mut buf));
                continue;
            }
            match chars.next() {
                Some('\\') => output.push('\\' as u16),
                Some('"') => output.push('"' as u16),
                Some('x') => {
                    let mut code = 0u16;
                    let mut digits = 0;
                    while let Some(digit) = chars.peek().and_then(|c| c.to_digit(16)) {
                        code = code
                            .checked_mul(16)
                            .and_then(|v| v.checked_add(digit as u16))
                            .ok_or("échappement Nextcloud invalide")?;
                        chars.next();
                        digits += 1;
                    }
                    if digits == 0 {
                        return Err("échappement Nextcloud invalide".into());
                    }
                    output.push(code);
                }
                _ => return Err("échappement Nextcloud non reconnu".into()),
            }
        }
        let value = String::from_utf16(&output).map_err(|_| "chemin Nextcloud Unicode invalide")?;
        paths.push(PathBuf::from(value));
    }
    Ok(paths)
}

#[cfg(windows)]
fn discover_cloud_roots(
    sources: &mut Vec<BackupSource>,
    required_sid: Option<&str>,
) -> Result<(), String> {
    use windows::Storage::Provider::StorageProviderSyncRootManager;
    let roots = StorageProviderSyncRootManager::GetCurrentSyncRoots().map_err(|e| e.to_string())?;
    let mut inaccessible = 0usize;
    for root in roots {
        let id = root.Id().map(|s| s.to_string()).unwrap_or_default();
        let display = root.DisplayNameResource().map(|s| s.to_string()).unwrap_or_default();
        let identity = format!("{id} {display}").to_lowercase();
        let name = if identity.contains("nextcloud") {
            "Nextcloud"
        } else if identity.contains("onedrive") {
            "OneDrive"
        } else {
            continue;
        };
        if let Some(sid) = required_sid {
            if !id.split('!').any(|part| part.eq_ignore_ascii_case(sid)) {
                inaccessible += 1;
                continue;
            }
        }
        let path = root
            .Path()
            .and_then(|folder| folder.Path())
            .ok()
            .map(|value| PathBuf::from(value.to_string()));
        match path {
            Some(path) if path.is_absolute() && path.is_dir() => {
                add_unique(sources, name.to_owned(), path)
            }
            _ => inaccessible += 1,
        }
    }
    if inaccessible > 0 {
        Err(format!(
            "{inaccessible} dossier(s) de synchronisation sont inaccessibles ; ajoutez-les manuellement si nécessaire"
        ))
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn discover() -> Discovery {
    Discovery {
        sources: Vec::new(),
        warnings: vec!["Détection disponible uniquement sous Windows.".to_owned()],
    }
}

pub fn add_unique(sources: &mut Vec<BackupSource>, name: String, path: PathBuf) {
    if !path.is_absolute() || sources.iter().any(|source| source.path == path) {
        return;
    }
    sources.push(BackupSource { name, path, selected: true, custom: false });
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn nextcloud_config_reads_utf8_quoted_and_escaped_paths() {
        let config = "[Accounts]\n0\\Folders\\1\\localPath=\"C:/Utilisateurs/Été, tests/\"\n0\\FoldersWithPlaceholders\\2\\localPath=D:\\\\Cloud\\\\Data\n0\\Multifolders\\3\\localPath=E:/éléments/\n[General]\n0\\Folders\\4\\localPath=C:/ignored\n";
        let paths = nextcloud_paths(config).unwrap();
        assert_eq!(
            paths,
            [
                PathBuf::from("C:/Utilisateurs/Été, tests/"),
                PathBuf::from(r"D:\Cloud\Data"),
                PathBuf::from("E:/éléments/")
            ]
        );
    }

    #[test]
    fn discovery_returns_absolute_nonduplicate_paths_and_finds_current_desktop() {
        let discovery = discover();
        if let Ok(token) = interactive_shell_token() {
            assert!(token_sid(token.0).unwrap().starts_with("S-1-"));
        }
        let mut paths = std::collections::HashSet::new();
        for source in &discovery.sources {
            assert!(source.path.is_absolute());
            assert!(paths.insert(source.path.clone()));
        }
        if matches!(
            crate::windows::privileges::current_process_matches_interactive_shell(),
            Ok(true)
        ) {
            let desktop = crate::windows::paths::known_folder(
                &windows_sys::Win32::UI::Shell::FOLDERID_Desktop,
            )
            .unwrap();
            if desktop.is_dir() {
                assert!(
                    discovery.sources.iter().any(|source| source.path == desktop),
                    "{:?}",
                    discovery.warnings
                );
            }
        }
    }
}
