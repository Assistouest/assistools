use std::path::Path;

/// Vérifie qu'une cible est un chemin absolu, explicitement autorisé, et
/// qu'elle ne correspond pas à une racine dangereuse.
///
/// Cette fonction valide l'appartenance au périmètre. Les nettoyeurs devront
/// supprimer les enfants de la racine autorisée, jamais la racine elle-même.
pub fn is_safe_cleanup_path(path: &Path, authorized_roots: &[&Path]) -> bool {
    let candidate = normalize(path);
    if candidate.is_empty()
        || candidate == "/"
        || is_volume_root(&candidate)
        || !is_absolute_like(&candidate)
        || candidate.split('/').any(|segment| segment == "..")
    {
        return false;
    }
    if is_dangerous_system_path(&candidate) {
        return false;
    }

    authorized_roots.iter().any(|root| {
        let root = normalize(root);
        !root.is_empty() && (candidate == root || is_child_of(&candidate, &root))
    })
}

fn normalize(path: &Path) -> String {
    let mut value = path.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    while value.ends_with('/') && value.len() > 1 {
        value.pop();
    }
    if let Some(stripped) = value.strip_prefix("//?/") {
        value = stripped.to_owned();
    }
    value
}

fn is_child_of(candidate: &str, root: &str) -> bool {
    candidate.strip_prefix(root).is_some_and(|suffix| suffix.starts_with('/'))
}

fn is_volume_root(path: &str) -> bool {
    path.len() == 3 && path.as_bytes()[1] == b':' && path.ends_with('/')
}

fn is_absolute_like(path: &str) -> bool {
    path.starts_with('/')
        || (path.len() >= 3 && path.as_bytes()[1] == b':' && path.as_bytes()[2] == b'/')
}

fn is_dangerous_system_path(path: &str) -> bool {
    // Windows\Temp is an explicitly authorized cleanup root. Keep the
    // critical operating-system trees blocked even if a caller accidentally
    // includes one of them in its allow-list.
    const BLOCKED_SUBTREES: [&str; 4] =
        ["c:/windows/system32", "c:/windows/syswow64", "c:/windows/winsxs", "c:/windows/servicing"];
    const BLOCKED_EXACT: [&str; 3] = ["/", "c:/windows", "c:/users"];

    BLOCKED_SUBTREES.iter().any(|blocked| {
        path == *blocked || path.strip_prefix(blocked).is_some_and(|suffix| suffix.starts_with('/'))
    }) || BLOCKED_EXACT.contains(&path)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::is_safe_cleanup_path;

    #[test]
    fn accepts_only_explicit_cleanup_roots_and_children() {
        let user_temp = Path::new(r"C:\Users\Adrien\AppData\Local\Temp");
        let windows_temp = Path::new(r"C:\Windows\Temp");
        let roots = [user_temp, windows_temp];

        assert!(is_safe_cleanup_path(user_temp, &roots));
        assert!(is_safe_cleanup_path(
            Path::new(r"C:\Users\Adrien\AppData\Local\Temp\file.tmp"),
            &roots
        ));
        assert!(is_safe_cleanup_path(Path::new(r"C:\Windows\Temp\file.tmp"), &roots));
        assert!(!is_safe_cleanup_path(Path::new(r"C:\Windows\Temp\..\System32"), &roots));
        assert!(!is_safe_cleanup_path(Path::new(r"C:\Users\Adrien"), &roots));
        assert!(!is_safe_cleanup_path(Path::new(r"C:\Windows"), &roots));
        assert!(!is_safe_cleanup_path(Path::new(r"C:\"), &roots));
        assert!(!is_safe_cleanup_path(Path::new(r"relative\file.tmp"), &roots));
    }

    #[test]
    fn refuses_prefix_tricks() {
        let root = Path::new(r"C:\Windows\Temp");
        assert!(!is_safe_cleanup_path(Path::new(r"C:\Windows\TempBackup"), &[root]));
        assert!(!is_safe_cleanup_path(Path::new(r"C:\Windows\System32"), &[root]));
    }

    #[test]
    fn accepts_long_path_prefix_only_inside_authorized_root() {
        let root = Path::new(r"C:\Windows\Temp");
        assert!(is_safe_cleanup_path(Path::new(r"\\?\C:\Windows\Temp\a.tmp"), &[root]));
        assert!(!is_safe_cleanup_path(Path::new(r"\\?\C:\Windows\System32"), &[root]));
    }
}
