//! Décodage des sorties console historiques de Windows.
//!
//! L'ordre est volontairement conservateur : BOM explicite, UTF-8 valide,
//! UTF-16 LE plausible, puis code page OEM et ANSI via MultiByteToWideChar.

#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("la sortie ne peut pas être décodée en Unicode")]
    InvalidOutput,
}

pub fn decode_windows_output(bytes: &[u8]) -> Result<String, DecodeError> {
    if bytes.is_empty() {
        return Ok(String::new());
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8(bytes[3..].to_vec()).map_err(|_| DecodeError::InvalidOutput);
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return decode_utf16_le(&bytes[2..]);
    }
    // UTF-16LE without a BOM is common in legacy Windows command output. It
    // must be checked before UTF-8 because ASCII UTF-16 bytes are also valid
    // UTF-8, just with embedded NUL characters.
    if looks_like_utf16_le(bytes)
        && let Ok(text) = decode_utf16_le(bytes)
    {
        return Ok(text);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok(text.to_owned());
    }

    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::{GetACP, GetOEMCP};
        decode_code_page(bytes, unsafe { GetOEMCP() })
            .or_else(|| decode_code_page(bytes, unsafe { GetACP() }))
            .ok_or(DecodeError::InvalidOutput)
    }

    #[cfg(not(windows))]
    {
        // Les tests de décodage OEM/ANSI sont exécutés sur Windows. Ce repli
        // rend toutefois les tests et l'interface utilisables sur un hôte Unix.
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }
}

fn decode_utf16_le(bytes: &[u8]) -> Result<String, DecodeError> {
    if !bytes.len().is_multiple_of(2) {
        return Err(DecodeError::InvalidOutput);
    }
    let (chunks, _) = bytes.as_chunks::<2>();
    let units = chunks.iter().map(|chunk| u16::from_le_bytes(*chunk)).collect::<Vec<_>>();
    String::from_utf16(&units).map_err(|_| DecodeError::InvalidOutput)
}

fn looks_like_utf16_le(bytes: &[u8]) -> bool {
    if bytes.len() < 4 || !bytes.len().is_multiple_of(2) {
        return false;
    }
    let odd_zeroes = bytes[1..].iter().step_by(2).filter(|byte| **byte == 0).count();
    odd_zeroes * 2 >= bytes.len() / 2
}

#[cfg(windows)]
fn decode_code_page(bytes: &[u8], code_page: u32) -> Option<String> {
    use std::ptr::null_mut;

    use windows_sys::Win32::Globalization::{MB_ERR_INVALID_CHARS, MultiByteToWideChar};

    let length = i32::try_from(bytes.len()).ok()?;
    // SAFETY: l'appel de mesure ne fournit pas de buffer de sortie et ne lit
    // que la tranche d'octets explicitement bornée par length.
    let required = unsafe {
        MultiByteToWideChar(code_page, MB_ERR_INVALID_CHARS, bytes.as_ptr(), length, null_mut(), 0)
    };
    if required <= 0 {
        return None;
    }
    let mut wide = vec![0u16; required as usize];
    // SAFETY: wide possède exactement la taille annoncée par l'appel de mesure.
    let written = unsafe {
        MultiByteToWideChar(
            code_page,
            MB_ERR_INVALID_CHARS,
            bytes.as_ptr(),
            length,
            wide.as_mut_ptr(),
            required,
        )
    };
    if written <= 0 {
        return None;
    }
    String::from_utf16(&wide[..written as usize]).ok()
}

#[cfg(test)]
mod tests {
    use super::decode_windows_output;

    #[test]
    fn decodes_utf8_with_accents() {
        assert_eq!(
            decode_windows_output("Réparation réussie".as_bytes()).unwrap(),
            "Réparation réussie"
        );
    }

    #[test]
    fn decodes_utf8_bom() {
        assert_eq!(decode_windows_output(&[0xEF, 0xBB, 0xBF, b'O', b'K']).unwrap(), "OK");
    }

    #[test]
    fn decodes_utf16_le_with_bom() {
        assert_eq!(decode_windows_output(&[0xFF, 0xFE, b'R', 0, 0xE9, 0]).unwrap(), "Ré");
    }

    #[test]
    fn decodes_plausible_utf16_le_without_bom() {
        assert_eq!(decode_windows_output(&[b'S', 0, b'F', 0, b'C', 0]).unwrap(), "SFC");
    }

    #[cfg(windows)]
    #[test]
    fn decodes_explicit_oem_850() {
        assert_eq!(super::decode_code_page(&[0x82], 850).unwrap(), "é");
    }

    #[cfg(windows)]
    #[test]
    fn decodes_explicit_windows_1252() {
        assert_eq!(super::decode_code_page(&[0xE9], 1252).unwrap(), "é");
    }
}
