//! Small native helpers used by the user-facing context menus.

#[cfg(not(windows))]
use std::path::Path;
#[cfg(windows)]
use std::path::{Path, PathBuf};

#[cfg(windows)]
pub fn open_url(url: &str) -> Result<(), String> {
    use std::ptr::null_mut;

    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

    let operation = to_wide("open");
    let url = to_wide(url);
    // SAFETY: both strings are null-terminated and stay alive for the synchronous call.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            operation.as_ptr(),
            url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (result as usize) <= 32 {
        Err(format!("Windows n'a pas pu ouvrir l'URL (code {}).", result as usize))
    } else {
        Ok(())
    }
}

#[cfg(windows)]
pub fn open_folder(path: &Path) -> Result<(), String> {
    use std::ptr::null_mut;

    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

    if !path.is_dir() {
        return Err(format!("Le dossier n’existe plus : {}", path.display()));
    }
    let operation = to_wide("open");
    let path = to_wide(&path.to_string_lossy());
    // SAFETY: the two null-terminated UTF-16 strings remain alive for the call.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            operation.as_ptr(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (result as usize) <= 32 {
        Err(format!("Windows n’a pas pu ouvrir le dossier (code {}).", result as usize))
    } else {
        Ok(())
    }
}

#[cfg(windows)]
pub fn open_file(path: &Path) -> Result<(), String> {
    use std::ptr::null_mut;

    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

    if !path.is_file() {
        return Err(format!("L’archive n’existe plus : {}", path.display()));
    }
    let operation = to_wide("open");
    let path = to_wide(&path.to_string_lossy());
    // SAFETY: the two null-terminated UTF-16 strings remain alive for the call.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            operation.as_ptr(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (result as usize) <= 32 {
        Err(format!("Windows n’a pas pu ouvrir l’archive (code {}).", result as usize))
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn open_folder(_path: &Path) -> Result<(), String> {
    Err("L’ouverture de l’Explorateur n’est disponible que sous Windows.".to_owned())
}

#[cfg(not(windows))]
pub fn open_file(_path: &Path) -> Result<(), String> {
    Err("L’ouverture de l’archive n’est disponible que sous Windows.".to_owned())
}

#[cfg(not(windows))]
pub fn open_url(_url: &str) -> Result<(), String> {
    Err("L'ouverture du navigateur natif n'est disponible que sous Windows.".to_owned())
}

/// Ouvre une recherche avec le moteur configuré dans le navigateur Chromium
/// par défaut (Edge ou Chrome). Leur URL de recherche est conservée dans le
/// profil utilisateur, avec le marqueur `{searchTerms}`.
#[cfg(windows)]
pub fn search_web(query: &str) -> Result<(), String> {
    let url = default_browser_search_url(query).ok_or_else(|| {
        "Le moteur de recherche du navigateur par défaut n'a pas pu être déterminé.".to_owned()
    })?;
    open_url(&url)
}

#[cfg(not(windows))]
pub fn search_web(_query: &str) -> Result<(), String> {
    Err("La recherche native n'est disponible que sous Windows.".to_owned())
}

#[cfg(windows)]
pub fn copy_text(text: &str) -> Result<(), String> {
    use std::{mem::size_of, ptr::null_mut};

    use windows_sys::Win32::{
        Foundation::GlobalFree,
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
        },
    };

    const CF_UNICODETEXT: u32 = 13;
    let mut utf16 = text.encode_utf16().collect::<Vec<_>>();
    utf16.push(0);
    let bytes = utf16.len() * size_of::<u16>();
    // SAFETY: the movable global allocation is transferred to Windows after SetClipboardData.
    let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) };
    if memory.is_null() {
        return Err("Windows n'a pas pu allouer le texte à copier.".to_owned());
    }

    // SAFETY: the allocation is locked for exactly the size requested above.
    let destination = unsafe { GlobalLock(memory).cast::<u16>() };
    if destination.is_null() {
        unsafe { GlobalFree(memory) };
        return Err("Windows n'a pas pu préparer le texte à copier.".to_owned());
    }
    // SAFETY: source and destination contain `utf16.len()` valid u16 values.
    unsafe {
        std::ptr::copy_nonoverlapping(utf16.as_ptr(), destination, utf16.len());
        GlobalUnlock(memory);
    }

    // SAFETY: Windows owns the clipboard handle for the duration of this block.
    if unsafe { OpenClipboard(null_mut()) } == 0 {
        unsafe { GlobalFree(memory) };
        return Err("Le presse-papiers Windows est indisponible.".to_owned());
    }
    let success = unsafe {
        let emptied = EmptyClipboard() != 0;
        let stored = emptied && !SetClipboardData(CF_UNICODETEXT, memory).is_null();
        CloseClipboard();
        stored
    };
    if success {
        Ok(())
    } else {
        // SetClipboardData did not take ownership of the allocation.
        unsafe { GlobalFree(memory) };
        Err("Windows n'a pas pu écrire dans le presse-papiers.".to_owned())
    }
}

#[cfg(not(windows))]
pub fn copy_text(_text: &str) -> Result<(), String> {
    Err("Le presse-papiers natif n'est disponible que sous Windows.".to_owned())
}

#[cfg(windows)]
fn to_wide(value: &str) -> Vec<u16> {
    let mut value = value.encode_utf16().collect::<Vec<_>>();
    value.push(0);
    value
}

#[cfg(windows)]
fn default_browser_search_url(query: &str) -> Option<String> {
    let browser_order = default_browser_order();
    for browser in browser_order.iter().copied() {
        if let Some(template) = browser_search_template(browser) {
            if let Some(url) = expand_search_template(&template, query) {
                return Some(url);
            }
        }
    }
    // A running browser can temporarily lock its Preferences file. Keep the
    // action usable with the browser's standard provider while preserving the
    // selected default browser (Edge/Bing or Chrome/Google).
    browser_order
        .first()
        .and_then(|browser| expand_search_template(browser_fallback_template(*browser), query))
}

#[cfg(windows)]
#[derive(Clone, Copy)]
enum ChromiumBrowser {
    Edge,
    Chrome,
}

#[cfg(windows)]
fn default_browser_order() -> Vec<ChromiumBrowser> {
    let prog_id = user_choice_prog_id("https").unwrap_or_default().to_ascii_lowercase();
    let mut order = Vec::with_capacity(2);
    if prog_id.contains("msedge") {
        order.push(ChromiumBrowser::Edge);
        order.push(ChromiumBrowser::Chrome);
    } else if prog_id.contains("chrome") {
        order.push(ChromiumBrowser::Chrome);
        order.push(ChromiumBrowser::Edge);
    } else {
        // If Windows uses another browser, still allow a configured Edge or
        // Chrome profile to be used when one is available.
        order.push(ChromiumBrowser::Edge);
        order.push(ChromiumBrowser::Chrome);
    }
    order
}

#[cfg(windows)]
fn browser_search_template(browser: ChromiumBrowser) -> Option<String> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")?;
    let product_dir = match browser {
        ChromiumBrowser::Edge => PathBuf::from(local_app_data).join("Microsoft\\Edge\\User Data"),
        ChromiumBrowser::Chrome => PathBuf::from(local_app_data).join("Google\\Chrome\\User Data"),
    };

    let mut profiles = Vec::new();
    if let Some(last_used) =
        read_json_string(&product_dir.join("Local State"), &["profile", "last_used"])
    {
        profiles.push(last_used);
    }
    profiles.push("Default".to_owned());
    if let Ok(entries) = std::fs::read_dir(&product_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("Profile ") {
                profiles.push(name);
            }
        }
    }

    profiles.dedup();
    profiles.into_iter().find_map(|profile| {
        let preferences = product_dir.join(profile).join("Preferences");
        read_json_string(&preferences, &["default_search_provider", "search_url"])
    })
}

#[cfg(windows)]
fn browser_fallback_template(browser: ChromiumBrowser) -> &'static str {
    match browser {
        ChromiumBrowser::Edge => "https://www.bing.com/search?q={searchTerms}",
        ChromiumBrowser::Chrome => "https://www.google.com/search?q={searchTerms}",
    }
}

#[cfg(windows)]
pub(crate) fn read_json_string(path: &Path, key_path: &[&str]) -> Option<String> {
    let contents = std::fs::read_to_string(path).ok()?;
    json_string_at_path(&contents, key_path)
}

#[cfg(windows)]
fn json_string_at_path(source: &str, key_path: &[&str]) -> Option<String> {
    let mut parser = JsonParser { bytes: source.as_bytes(), position: 0 };
    parser.find_string_path(key_path)
}

#[cfg(windows)]
struct JsonParser<'a> {
    bytes: &'a [u8],
    position: usize,
}

#[cfg(windows)]
impl<'a> JsonParser<'a> {
    fn find_string_path(&mut self, key_path: &[&str]) -> Option<String> {
        if key_path.is_empty() {
            return None;
        }
        self.skip_whitespace();
        self.find_in_object(key_path)
    }

    fn find_in_object(&mut self, key_path: &[&str]) -> Option<String> {
        if self.take() != Some(b'{') {
            return None;
        }
        self.skip_whitespace();
        if self.peek() == Some(b'}') {
            self.position += 1;
            return None;
        }
        loop {
            self.skip_whitespace();
            let key = self.parse_string()?;
            self.skip_whitespace();
            if self.take() != Some(b':') {
                return None;
            }
            self.skip_whitespace();
            if key == key_path[0] {
                if key_path.len() == 1 {
                    return self.parse_string();
                }
                return self.find_in_object(&key_path[1..]);
            }
            self.skip_value()?;
            self.skip_whitespace();
            match self.take()? {
                b',' => {}
                b'}' => return None,
                _ => return None,
            }
        }
    }

    fn skip_value(&mut self) -> Option<()> {
        self.skip_whitespace();
        match self.peek()? {
            b'"' => {
                self.parse_string()?;
            }
            b'{' => {
                self.position += 1;
                self.skip_whitespace();
                if self.peek() == Some(b'}') {
                    self.position += 1;
                    return Some(());
                }
                loop {
                    self.parse_string()?;
                    self.skip_whitespace();
                    if self.take()? != b':' {
                        return None;
                    }
                    self.skip_value()?;
                    self.skip_whitespace();
                    match self.take()? {
                        b',' => {}
                        b'}' => break,
                        _ => return None,
                    }
                }
            }
            b'[' => {
                self.position += 1;
                self.skip_whitespace();
                if self.peek() == Some(b']') {
                    self.position += 1;
                    return Some(());
                }
                loop {
                    self.skip_value()?;
                    self.skip_whitespace();
                    match self.take()? {
                        b',' => {}
                        b']' => break,
                        _ => return None,
                    }
                }
            }
            _ => {
                while let Some(byte) = self.peek() {
                    if matches!(byte, b',' | b'}' | b']' | b' ' | b'\n' | b'\r' | b'\t') {
                        break;
                    }
                    self.position += 1;
                }
            }
        }
        Some(())
    }

    fn parse_string(&mut self) -> Option<String> {
        if self.take()? != b'"' {
            return None;
        }
        let mut result = String::new();
        while let Some(byte) = self.take() {
            match byte {
                b'"' => return Some(result),
                b'\\' => {
                    let escaped = self.take()?;
                    match escaped {
                        b'"' => result.push('"'),
                        b'\\' => result.push('\\'),
                        b'/' => result.push('/'),
                        b'b' => result.push('\u{0008}'),
                        b'f' => result.push('\u{000C}'),
                        b'n' => result.push('\n'),
                        b'r' => result.push('\r'),
                        b't' => result.push('\t'),
                        b'u' => result.push(char::from_u32(self.parse_hex_u16()? as u32)?),
                        _ => return None,
                    }
                }
                byte if byte.is_ascii() => result.push(byte as char),
                _ => return None,
            }
        }
        None
    }

    fn parse_hex_u16(&mut self) -> Option<u16> {
        let mut value = 0u16;
        for _ in 0..4 {
            let digit = self.take()?;
            value = value.checked_mul(16)?.checked_add(match digit {
                b'0'..=b'9' => (digit - b'0') as u16,
                b'a'..=b'f' => (digit - b'a' + 10) as u16,
                b'A'..=b'F' => (digit - b'A' + 10) as u16,
                _ => return None,
            })?;
        }
        Some(value)
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.position += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.position).copied()
    }

    fn take(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.position += 1;
        Some(byte)
    }
}

#[cfg(windows)]
fn expand_search_template(template: &str, query: &str) -> Option<String> {
    let encoded_query = percent_encode(query);
    let mut expanded = String::with_capacity(template.len() + encoded_query.len());
    let mut remainder = template;
    while let Some(start) = remainder.find('{') {
        expanded.push_str(&remainder[..start]);
        let after_start = &remainder[start + 1..];
        let end = after_start.find('}')?;
        let token = &after_start[..end];
        if token == "searchTerms" {
            expanded.push_str(&encoded_query);
        } else if token == "inputEncoding" {
            expanded.push_str("UTF-8");
        } else if let Some(provider) = token.strip_suffix(":baseURL") {
            expanded.push_str(base_url_for_provider(provider)?);
        }
        remainder = &after_start[end + 1..];
    }
    expanded.push_str(remainder);

    if expanded.starts_with("https://") || expanded.starts_with("http://") {
        Some(expanded)
    } else {
        None
    }
}

#[cfg(windows)]
fn base_url_for_provider(provider: &str) -> Option<&'static str> {
    match provider.to_ascii_lowercase().as_str() {
        "google" => Some("https://www.google.com/"),
        "bing" => Some("https://www.bing.com/"),
        "yahoo" => Some("https://search.yahoo.com/"),
        "duckduckgo" => Some("https://duckduckgo.com/"),
        "brave" => Some("https://search.brave.com/"),
        "ecosia" => Some("https://www.ecosia.org/"),
        "qwant" => Some("https://www.qwant.com/"),
        "startpage" => Some("https://www.startpage.com/"),
        "yandex" => Some("https://yandex.com/"),
        _ => None,
    }
}

#[cfg(windows)]
fn percent_encode(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push('%');
            encoded.push(HEX[(byte >> 4) as usize] as char);
            encoded.push(HEX[(byte & 0x0F) as usize] as char);
        }
    }
    encoded
}

#[cfg(windows)]
fn user_choice_prog_id(protocol: &str) -> Option<String> {
    use std::ptr::null_mut;

    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, REG_SZ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
    };

    let key_path = format!(
        "Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\{}\\UserChoice",
        protocol
    );
    let key_path = to_wide(&key_path);
    let value_name = to_wide("ProgId");
    let mut key: HKEY = null_mut();
    let open_result =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, key_path.as_ptr(), 0, KEY_READ, &mut key) };
    if open_result != 0 {
        return None;
    }

    let mut value_type = 0;
    let mut byte_count = 0;
    let query_result = unsafe {
        RegQueryValueExW(
            key,
            value_name.as_ptr(),
            null_mut(),
            &mut value_type,
            std::ptr::null_mut(),
            &mut byte_count,
        )
    };
    if query_result != 0 || value_type != REG_SZ || byte_count < 2 {
        unsafe { RegCloseKey(key) };
        return None;
    }

    let mut buffer = vec![0u16; (byte_count as usize).div_ceil(2)];
    let query_result = unsafe {
        RegQueryValueExW(
            key,
            value_name.as_ptr(),
            null_mut(),
            &mut value_type,
            buffer.as_mut_ptr().cast::<u8>(),
            &mut byte_count,
        )
    };
    unsafe { RegCloseKey(key) };
    if query_result != 0 {
        return None;
    }
    let end = buffer.iter().position(|character| *character == 0).unwrap_or(buffer.len());
    String::from_utf16(&buffer[..end]).ok()
}
