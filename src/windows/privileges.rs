#[cfg(windows)]
pub fn elevation_status() -> Result<bool, String> {
    use std::mem::size_of;

    use windows_sys::Win32::{
        Foundation::{GetLastError, HANDLE},
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };

    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: le pseudo-handle du processus courant est valide et token pointe
    // vers une variable initialisée que Windows remplira.
    let opened = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
    if opened == 0 {
        return Err(format!("OpenProcessToken a échoué (code {})", unsafe { GetLastError() }));
    }

    let token = OwnedHandle(token);
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut returned_length = 0u32;
    // SAFETY: elevation est un TOKEN_ELEVATION valide et la taille correspond
    // exactement à la structure passée à GetTokenInformation.
    let queried = unsafe {
        GetTokenInformation(
            token.0,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned_length,
        )
    };
    let last_error = unsafe { GetLastError() };

    if queried == 0 {
        return Err(format!("GetTokenInformation a échoué (code {last_error})"));
    }
    Ok(elevation.TokenIsElevated != 0)
}

#[cfg(windows)]
pub fn current_process_matches_interactive_shell() -> Result<bool, String> {
    use std::slice;

    use windows_sys::Win32::{
        Foundation::{GetLastError, HANDLE},
        Security::TOKEN_QUERY,
        System::Threading::{
            GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
        },
        UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId},
    };

    fn token_sid(token: HANDLE) -> Result<Vec<u8>, String> {
        use windows_sys::Win32::{
            Foundation::GetLastError,
            Security::{GetLengthSid, GetTokenInformation, TOKEN_USER, TokenUser},
        };

        let mut length = 0u32;
        // SAFETY: the null buffer asks Windows for the required size only.
        unsafe {
            GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut length);
        }
        let query_error = unsafe { GetLastError() };
        if length == 0 {
            return Err(format!("GetTokenInformation(TokenUser) a échoué (code {query_error})"));
        }
        let mut buffer = vec![0u8; length as usize];
        // SAFETY: buffer is writable and has exactly the size reported above.
        let queried = unsafe {
            GetTokenInformation(token, TokenUser, buffer.as_mut_ptr().cast(), length, &mut length)
        };
        if queried == 0 {
            return Err(format!("GetTokenInformation(TokenUser) a échoué (code {})", unsafe {
                GetLastError()
            }));
        }
        // SAFETY: the API filled buffer with a TOKEN_USER structure; Sid points
        // into this still-live buffer and GetLengthSid returns its byte length.
        let sid = unsafe { (*(buffer.as_ptr().cast::<TOKEN_USER>())).User.Sid };
        let sid_length = unsafe { GetLengthSid(sid) } as usize;
        if sid.is_null() || sid_length == 0 {
            return Err("le SID du jeton Windows est invalide".to_owned());
        }
        // SAFETY: Sid references sid_length readable bytes within buffer.
        Ok(unsafe { slice::from_raw_parts(sid.cast::<u8>(), sid_length) }.to_vec())
    }

    let shell = unsafe { GetShellWindow() };
    if shell.is_null() {
        return Err("la fenêtre Shell interactive est introuvable".to_owned());
    }
    let mut process_id = 0u32;
    if unsafe { GetWindowThreadProcessId(shell, &mut process_id) } == 0 || process_id == 0 {
        return Err("le processus Shell interactif est introuvable".to_owned());
    }
    let shell_process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id) };
    if shell_process.is_null() {
        return Err(format!("OpenProcess du Shell interactif a échoué (code {})", unsafe {
            GetLastError()
        }));
    }
    let shell_process = OwnedHandle(shell_process);

    let mut current_token: HANDLE = std::ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut current_token) } == 0 {
        return Err(format!("OpenProcessToken du processus courant a échoué (code {})", unsafe {
            GetLastError()
        }));
    }
    let current_token = OwnedHandle(current_token);
    let mut shell_token: HANDLE = std::ptr::null_mut();
    if unsafe { OpenProcessToken(shell_process.0, TOKEN_QUERY, &mut shell_token) } == 0 {
        return Err(format!("OpenProcessToken du Shell a échoué (code {})", unsafe {
            GetLastError()
        }));
    }
    let shell_token = OwnedHandle(shell_token);
    let current_sid = token_sid(current_token.0)?;
    let shell_sid = token_sid(shell_token.0)?;
    Ok(current_sid == shell_sid)
}

#[cfg(windows)]
struct OwnedHandle(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: le handle a été créé par OpenProcessToken et est détenu par
        // cette valeur RAII jusqu'à sa destruction unique.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

#[cfg(not(windows))]
pub fn elevation_status() -> Result<bool, String> {
    // Permet de développer l'interface sur une machine non-Windows; le binaire
    // Windows utilise le manifeste et la vérification Win32 ci-dessus.
    Ok(true)
}

#[cfg(not(windows))]
pub fn current_process_matches_interactive_shell() -> Result<bool, String> {
    Err("la session Shell interactive est disponible uniquement sous Windows".to_owned())
}
