//! Accès aux gestionnaires natifs de Nettoyage de disque Windows.
//!
//! Seuls les identifiants explicitement autorisés par `cleanup_page` sont
//! transmis à ce module. L'estimation utilise `IEmptyVolumeCache::GetSpaceUsed`
//! et l'action confirmée utilise `Purge` sur le même gestionnaire.

use std::{
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
};

const VOLUME_CACHES_KEY: &str =
    "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VolumeCaches";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HandlerRisk {
    Routine,
    Optional,
    Sensitive,
}

#[derive(Clone, Copy, Debug)]
pub struct HandlerSpec {
    pub key_name: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub consequence: &'static str,
    pub risk: HandlerRisk,
    pub selected_by_default: bool,
    pub automatic: bool,
    pub confirmation: Option<&'static str>,
}

/// Gestionnaires Cleanmgr connus de Windows. Les catégories sensibles restent
/// disponibles dans la page Nettoyage, mais ne sont jamais lancées en mode auto.
pub const HANDLERS: &[HandlerSpec] = &[
    HandlerSpec {
        key_name: "Active Setup Temp Folders",
        name: "Fichiers temporaires de configuration",
        description: "Fichiers temporaires que Windows associe à des installations d’applications.",
        consequence: "Windows ou l’application concernée peut les recréer.",
        risk: HandlerRisk::Routine,
        selected_by_default: true,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "Content Indexer Cleaner",
        name: "Anciens catalogues de recherche",
        description: "Catalogues laissés par une ancienne indexation du contenu des lecteurs.",
        consequence: "Windows reconstruit les catalogues utiles; les recherches peuvent être plus lentes pendant ce temps.",
        risk: HandlerRisk::Optional,
        selected_by_default: false,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "D3D Shader Cache",
        name: "Cache de shaders DirectX",
        description: "Shaders compilés que les applications graphiques peuvent régénérer.",
        consequence: "Certains jeux peuvent recompiler leurs shaders au prochain lancement.",
        risk: HandlerRisk::Optional,
        selected_by_default: true,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "Delivery Optimization Files",
        name: "Cache d’Optimisation de la distribution",
        description: "Fichiers de mise à jour conservés pour accélérer les téléchargements Windows.",
        consequence: "Windows téléchargera de nouveau les contenus nécessaires.",
        risk: HandlerRisk::Routine,
        selected_by_default: true,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "Device Driver Packages",
        name: "Anciens packages de pilotes",
        description: "Packages de pilotes que Windows estime remplaçables.",
        consequence: "Le retour à certains anciens pilotes peut ne plus être possible.",
        risk: HandlerRisk::Sensitive,
        selected_by_default: false,
        automatic: false,
        confirmation: Some(
            "Confirmer la suppression des packages de pilotes conservés par Windows.",
        ),
    },
    HandlerSpec {
        key_name: "Diagnostic Data Viewer database files",
        name: "Base de données du Diagnostic Data Viewer",
        description: "Données locales de diagnostic conservées par Windows.",
        consequence: "L’historique local du visualiseur de diagnostic sera supprimé.",
        risk: HandlerRisk::Optional,
        selected_by_default: false,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "Downloaded Program Files",
        name: "Fichiers de programmes téléchargés",
        description: "Composants téléchargés temporairement par des pages et applications anciennes.",
        consequence: "Un composant concerné pourra être téléchargé de nouveau.",
        risk: HandlerRisk::Routine,
        selected_by_default: true,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "DownloadsFolder",
        name: "Dossier Téléchargements",
        description: "Fichiers présents dans le dossier Téléchargements.",
        consequence: "Les fichiers personnels sélectionnés seront supprimés définitivement.",
        risk: HandlerRisk::Sensitive,
        selected_by_default: false,
        automatic: false,
        confirmation: Some("Confirmer la suppression des fichiers de Téléchargements."),
    },
    HandlerSpec {
        key_name: "Feedback Hub Archive log files",
        name: "Archives du Hub de commentaires",
        description: "Journaux archivés du Hub de commentaires Windows.",
        consequence: "Ces journaux ne seront plus disponibles pour un diagnostic.",
        risk: HandlerRisk::Optional,
        selected_by_default: false,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "Internet Cache Files",
        name: "Cache Internet Windows",
        description: "Cache Internet géré par le composant Windows historique.",
        consequence: "Les pages concernées seront téléchargées de nouveau.",
        risk: HandlerRisk::Optional,
        selected_by_default: false,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "Language Pack",
        name: "Fichiers de langues inutilisés",
        description: "Fichiers de langues que Windows considère inutilisés.",
        consequence: "Des ressources de langue peuvent devoir être téléchargées ou réinstallées.",
        risk: HandlerRisk::Sensitive,
        selected_by_default: false,
        automatic: false,
        confirmation: Some("Confirmer la suppression des fichiers de langues inutilisés."),
    },
    HandlerSpec {
        key_name: "Old ChkDsk Files",
        name: "Fragments récupérés par CHKDSK",
        description: "Fichiers fragmentés créés lors d’une vérification du disque.",
        consequence: "Des fragments pouvant contenir des données récupérables seront supprimés.",
        risk: HandlerRisk::Sensitive,
        selected_by_default: false,
        automatic: false,
        confirmation: Some("Confirmer la suppression des fragments récupérés par CHKDSK."),
    },
    HandlerSpec {
        key_name: "Previous Installations",
        name: "Ancienne installation Windows (Windows.old)",
        description: "Fichiers de l’installation Windows précédente.",
        consequence: "Le retour à l’installation précédente ne sera plus possible.",
        risk: HandlerRisk::Sensitive,
        selected_by_default: false,
        automatic: false,
        confirmation: Some(
            "Confirmer la suppression de Windows.old; le retour à l’installation précédente ne sera plus possible.",
        ),
    },
    HandlerSpec {
        key_name: "Recycle Bin",
        name: "Corbeille",
        description: "Éléments supprimés et encore conservés dans la Corbeille.",
        consequence: "Les fichiers seront supprimés définitivement.",
        risk: HandlerRisk::Sensitive,
        selected_by_default: false,
        automatic: false,
        confirmation: Some("Confirmer le vidage définitif de la Corbeille."),
    },
    HandlerSpec {
        key_name: "RetailDemo Offline Content",
        name: "Contenu hors connexion du mode Démo",
        description: "Contenu réservé au mode démonstration Windows.",
        consequence: "Windows peut le télécharger de nouveau si le mode Démo est utilisé.",
        risk: HandlerRisk::Optional,
        selected_by_default: false,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "Setup Log Files",
        name: "Journaux d’installation",
        description: "Journaux laissés par l’installation ou la configuration de Windows.",
        consequence: "Les journaux supprimés ne seront plus disponibles pour un diagnostic.",
        risk: HandlerRisk::Optional,
        selected_by_default: false,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "System error memory dump files",
        name: "Vidages mémoire système",
        description: "Vidages mémoire créés après une erreur système.",
        consequence: "Ces fichiers de diagnostic ne seront plus disponibles.",
        risk: HandlerRisk::Optional,
        selected_by_default: false,
        automatic: false,
        confirmation: Some(
            "Confirmer la suppression des vidages mémoire utilisés pour diagnostiquer les erreurs système.",
        ),
    },
    HandlerSpec {
        key_name: "System error minidump files",
        name: "Mini-vidages système",
        description: "Petits vidages créés après une erreur système.",
        consequence: "Ces fichiers de diagnostic ne seront plus disponibles.",
        risk: HandlerRisk::Optional,
        selected_by_default: false,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "Temporary Files",
        name: "Fichiers temporaires Windows",
        description: "Fichiers temporaires identifiés par le gestionnaire Windows.",
        consequence: "Les éléments utiles seront recréés par Windows ou l’application concernée.",
        risk: HandlerRisk::Routine,
        selected_by_default: true,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "Temporary Setup Files",
        name: "Fichiers temporaires d’installation",
        description: "Fichiers laissés par une installation Windows terminée.",
        consequence: "Un téléchargement d’installation pourra être nécessaire si l’opération reprend.",
        risk: HandlerRisk::Optional,
        selected_by_default: true,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "Temporary Sync Files",
        name: "Fichiers temporaires de synchronisation",
        description: "Fichiers temporaires gérés par le composant de synchronisation Windows.",
        consequence: "Les données de synchronisation nécessaires seront régénérées par Windows.",
        risk: HandlerRisk::Optional,
        selected_by_default: false,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "Thumbnail Cache",
        name: "Cache des miniatures",
        description: "Miniatures créées par l’Explorateur Windows.",
        consequence: "L’Explorateur recréera les miniatures au besoin.",
        risk: HandlerRisk::Routine,
        selected_by_default: true,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "Update Cleanup",
        name: "Nettoyage Windows Update",
        description: "Fichiers de mises à jour remplacés que Windows déclare nettoyables.",
        consequence: "Windows peut devoir reconstruire ou télécharger certains fichiers de mise à jour.",
        risk: HandlerRisk::Routine,
        selected_by_default: true,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "Upgrade Discarded Files",
        name: "Fichiers rejetés par une mise à niveau",
        description: "Fichiers de préparation rejetés par une mise à niveau Windows.",
        consequence: "Ces fichiers temporaires de mise à niveau ne seront plus disponibles.",
        risk: HandlerRisk::Optional,
        selected_by_default: false,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "User file versions",
        name: "Anciennes versions de fichiers (Historique des fichiers)",
        description: "Versions conservées par l’Historique des fichiers Windows.",
        consequence: "Les versions supprimées ne pourront plus être restaurées.",
        risk: HandlerRisk::Sensitive,
        selected_by_default: false,
        automatic: false,
        confirmation: Some(
            "Confirmer la suppression des anciennes versions de fichiers personnels.",
        ),
    },
    HandlerSpec {
        key_name: "Windows Defender",
        name: "Fichiers temporaires de Microsoft Defender",
        description: "Fichiers de diagnostic ou temporaires gérés par Microsoft Defender.",
        consequence: "Defender recréera les données temporaires dont il a besoin.",
        risk: HandlerRisk::Routine,
        selected_by_default: true,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "Windows Error Reporting Files",
        name: "Rapports d’erreurs Windows",
        description: "Rapports d’erreurs archivés par Windows.",
        consequence: "Les rapports supprimés ne seront plus disponibles pour un diagnostic.",
        risk: HandlerRisk::Optional,
        selected_by_default: false,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "Windows ESD installation files",
        name: "Fichiers d’installation ESD",
        description: "Fichiers utilisés par certaines fonctions de réinitialisation de Windows.",
        consequence: "La réinitialisation locale de Windows peut nécessiter un support externe.",
        risk: HandlerRisk::Sensitive,
        selected_by_default: false,
        automatic: false,
        confirmation: Some(
            "Confirmer la suppression des fichiers utilisés par la réinitialisation de Windows.",
        ),
    },
    HandlerSpec {
        key_name: "Windows Reset Log Files",
        name: "Journaux de réinitialisation Windows",
        description: "Journaux laissés par une réinitialisation de Windows.",
        consequence: "Les journaux supprimés ne seront plus disponibles pour un diagnostic.",
        risk: HandlerRisk::Optional,
        selected_by_default: false,
        automatic: true,
        confirmation: None,
    },
    HandlerSpec {
        key_name: "Windows Upgrade Log Files",
        name: "Journaux de mise à niveau Windows",
        description: "Journaux laissés par une mise à niveau Windows.",
        consequence: "Les journaux supprimés ne seront plus disponibles pour un diagnostic.",
        risk: HandlerRisk::Optional,
        selected_by_default: false,
        automatic: true,
        confirmation: None,
    },
];

pub fn handler_spec(key_name: &str) -> Option<&'static HandlerSpec> {
    HANDLERS.iter().find(|handler| handler.key_name.eq_ignore_ascii_case(key_name))
}

pub fn handler_is_automatic(key_name: &str) -> bool {
    handler_spec(key_name).is_some_and(|handler| handler.automatic)
}

/// Retourne les gestionnaires Cleanmgr enregistrés, y compris les catégories
/// propres à cette version de Windows. Les catégories que Windows ne permet
/// pas de cocher dans son interface sont exclues.
#[cfg(windows)]
pub fn registered_handler_keys() -> Vec<String> {
    use std::ptr::null_mut;

    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW,
    };

    let path = wide_null(VOLUME_CACHES_KEY);
    let mut root: HKEY = null_mut();
    if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut root) } != 0 {
        return Vec::new();
    }

    let mut handlers = Vec::new();
    for index in 0..4096 {
        let mut name = [0u16; 256];
        let mut name_length = name.len() as u32;
        let result = unsafe {
            RegEnumKeyExW(
                root,
                index,
                name.as_mut_ptr(),
                &mut name_length,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        if result != 0 {
            break;
        }
        let key_name = String::from_utf16_lossy(&name[..name_length as usize]);
        if key_name.eq_ignore_ascii_case("Offline Pages Files") {
            continue;
        }
        if open_handler_key(&key_name).is_ok() {
            handlers.push(key_name);
        }
    }
    unsafe { RegCloseKey(root) };
    handlers.sort_by_key(|name| name.to_ascii_lowercase());
    handlers
}

#[cfg(not(windows))]
pub fn registered_handler_keys() -> Vec<String> {
    Vec::new()
}
const IID_IUNKNOWN: windows_sys::core::GUID =
    windows_sys::core::GUID { data1: 0, data2: 0, data3: 0, data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46] };
const IID_IEMPTY_VOLUME_CACHE: windows_sys::core::GUID = windows_sys::core::GUID {
    data1: 0x8FCE_5227,
    data2: 0x04DA,
    data3: 0x11D1,
    data4: [0xA0, 0x04, 0x00, 0x80, 0x5F, 0x8A, 0xBE, 0x06],
};
const IID_IEMPTY_VOLUME_CACHE2: windows_sys::core::GUID = windows_sys::core::GUID {
    data1: 0x02B7_E3BA,
    data2: 0x4DB3,
    data3: 0x11D2,
    data4: [0xB2, 0xD9, 0x00, 0xC0, 0x4F, 0x8E, 0xEC, 0x8C],
};
const IID_IEMPTY_VOLUME_CACHE_CALLBACK: windows_sys::core::GUID = windows_sys::core::GUID {
    data1: 0x6E79_3361,
    data2: 0x73C6,
    data3: 0x11D0,
    data4: [0x84, 0x69, 0x00, 0xAA, 0x00, 0x44, 0x29, 0x01],
};
const S_OK: i32 = 0;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_ABORT: i32 = 0x8000_4004u32 as i32;
const STG_E_NOMOREFILES: i32 = 0x8003_0012u32 as i32;

#[derive(Clone, Copy, Debug, Default)]
pub struct PurgeResult {
    /// Certains gestionnaires ne transmettent aucune mesure pendant la purge.
    pub freed_bytes: Option<u64>,
}

#[cfg(windows)]
pub fn measure_handler(key_name: &str, cancel: &AtomicBool) -> Result<Option<u64>, String> {
    let handler = InitializedHandler::create(key_name)?;
    if !handler.initialized {
        return Ok(Some(0));
    }
    let callback = Callback::new(cancel, None);
    let mut bytes = 0u64;
    // SAFETY: l'interface et le callback restent vivants pendant l'appel COM.
    let result = unsafe {
        ((*(*handler.interface).vtable).get_space_used)(
            handler.interface,
            &mut bytes,
            callback.as_interface(),
        )
    };
    if cancel.load(Ordering::Acquire) {
        return Err("analyse Cleanmgr annulée".to_owned());
    }
    interpret_scan_result(result, bytes)
}

fn interpret_scan_result(result: i32, bytes: u64) -> Result<Option<u64>, String> {
    match result {
        S_OK => Ok((bytes != u64::MAX).then_some(bytes)),
        // S_FALSE signifie que le gestionnaire n'a pas pu calculer la taille.
        1 => Ok(None),
        _ => Err(hresult_error("IEmptyVolumeCache::GetSpaceUsed", result)),
    }
}

/// L'analyse préalable n'est qu'une estimation : la sélection autorise la
/// purge complète des éléments éligibles au moment de l'exécution.
#[cfg(windows)]
pub fn purge_handler(key_name: &str, cancel: &AtomicBool) -> Result<PurgeResult, String> {
    purge_handler_current(key_name, cancel)
}

/// Purge tous les fichiers de la catégorie Cleanmgr pendant la maintenance.
/// L'API Windows définit `-1` comme une demande de purge complète.
#[cfg(windows)]
pub fn purge_all_handler(key_name: &str, cancel: &AtomicBool) -> Result<PurgeResult, String> {
    purge_handler_current(key_name, cancel)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FileHistoryStatus {
    Ready,
    NoTarget,
    Unknown(String),
}

/// Purge les anciennes versions de l'Historique des fichiers via l'outil
/// Windows documenté. Le gestionnaire COM `fhcleanup.dll` provoque une
/// violation d'accès sur certaines configurations Windows.
#[cfg(windows)]
pub fn purge_file_history_versions(cancel: &AtomicBool) -> Result<FileHistoryStatus, String> {
    use std::os::windows::process::CommandExt;

    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    if cancel.load(Ordering::Acquire) {
        return Err("nettoyage de l’Historique des fichiers annulé avant démarrage".to_owned());
    }
    let executable = file_history_manager_path()?;
    if file_history_status() == FileHistoryStatus::NoTarget {
        return Ok(FileHistoryStatus::NoTarget);
    }
    let output = Command::new(executable)
        .args(["-cleanup", "0", "-quiet"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("impossible de lancer FhManagew.exe : {error}"))?;
    if output.status.success() {
        return Ok(FileHistoryStatus::Ready);
    }

    let code =
        output.status.code().map_or_else(|| "arrêt inattendu".to_owned(), |code| code.to_string());
    let detail = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if detail.is_empty() {
        Err(format!(
            "Windows n’a pas pu nettoyer l’Historique des fichiers (code {code}). Vérifiez que le lecteur de sauvegarde est connecté et que l’Historique des fichiers fonctionne."
        ))
    } else {
        Err(format!("FhManagew.exe a échoué (code {code}) : {detail}"))
    }
}

#[cfg(not(windows))]
pub fn purge_file_history_versions(_cancel: &AtomicBool) -> Result<FileHistoryStatus, String> {
    Err("l’Historique des fichiers est disponible uniquement sous Windows".to_owned())
}

/// Interroge uniquement la configuration courante, sans la créer ni la modifier.
#[cfg(windows)]
pub fn file_history_status() -> FileHistoryStatus {
    use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};

    #[repr(C)]
    struct Config {
        vtable: *const ConfigVtable,
    }
    #[repr(C)]
    struct ConfigVtable {
        query_interface: usize,
        add_ref: usize,
        release: unsafe extern "system" fn(*mut Config) -> u32,
        load: unsafe extern "system" fn(*mut Config) -> i32,
        unused: [usize; 8],
        get_target: unsafe extern "system" fn(*mut Config, *mut *mut Unknown) -> i32,
    }
    #[repr(C)]
    struct Unknown {
        vtable: *const UnknownVtable,
    }
    #[repr(C)]
    struct UnknownVtable {
        query_interface: usize,
        add_ref: usize,
        release: unsafe extern "system" fn(*mut Unknown) -> u32,
    }
    let clsid = windows_sys::core::GUID {
        data1: 0xED43_BB3C,
        data2: 0x09E9,
        data3: 0x498A,
        data4: [0x9D, 0xF6, 0x21, 0x77, 0x24, 0x4C, 0x6D, 0xB4],
    };
    let iid = windows_sys::core::GUID {
        data1: 0x6A5F_EA5B,
        data2: 0xBF8F,
        data3: 0x4EE5,
        data4: [0xB8, 0xC3, 0x44, 0xD8, 0xA0, 0xD7, 0x33, 0x1C],
    };
    let _apartment = match Apartment::initialize() {
        Ok(apartment) => apartment,
        Err(error) => return FileHistoryStatus::Unknown(error),
    };
    let mut raw = std::ptr::null_mut();
    let result = unsafe {
        CoCreateInstance(&clsid, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &iid, &mut raw)
    };
    if result < 0 || raw.is_null() {
        return FileHistoryStatus::Unknown(hresult_error(
            "Vérification de l’Historique des fichiers",
            result,
        ));
    }
    let config = raw.cast::<Config>();
    let load = unsafe { ((*(*config).vtable).load)(config) };
    let mut target = std::ptr::null_mut();
    let target_result = if load >= 0 {
        unsafe { ((*(*config).vtable).get_target)(config, &mut target) }
    } else {
        load
    };
    if !target.is_null() {
        unsafe { ((*(*target).vtable).release)(target) };
    }
    unsafe { ((*(*config).vtable).release)(config) };
    match target_result as u32 {
        // FHCFG_E_CONFIG_FILE_NOT_FOUND, FHCFG_E_TARGET_NOT_CONFIGURED,
        // HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND / ERROR_NOT_FOUND).
        0x8004_0301 | 0x8004_0307 | 0x8007_0002 | 0x8007_0490 => FileHistoryStatus::NoTarget,
        _ if target_result < 0 => FileHistoryStatus::Unknown(hresult_error(
            "Vérification de l’Historique des fichiers",
            target_result,
        )),
        _ if target.is_null() => FileHistoryStatus::NoTarget,
        _ => FileHistoryStatus::Ready,
    }
}

#[cfg(not(windows))]
pub fn file_history_status() -> FileHistoryStatus {
    FileHistoryStatus::Unknown("Historique des fichiers indisponible sur ce système".to_owned())
}

pub fn file_history_manager_availability() -> Result<(), String> {
    file_history_manager_path().map(|_| ())
}

fn file_history_manager_path() -> Result<PathBuf, String> {
    let executable = crate::windows::paths::system_directory()?.join("fhmanagew.exe");
    if executable.is_file() {
        Ok(executable)
    } else {
        Err("l’outil Windows FhManagew.exe est indisponible".to_owned())
    }
}

#[cfg(windows)]
fn purge_handler_current(key_name: &str, cancel: &AtomicBool) -> Result<PurgeResult, String> {
    if cancel.load(Ordering::Acquire) {
        return Err("nettoyage Cleanmgr annulé avant démarrage".to_owned());
    }

    let handler = InitializedHandler::create(key_name)?;
    purge_initialized_handler(&handler, key_name, cancel)
}

#[cfg(windows)]
fn purge_initialized_handler(
    handler: &InitializedHandler,
    key_name: &str,
    cancel: &AtomicBool,
) -> Result<PurgeResult, String> {
    if !handler.initialized {
        return Ok(PurgeResult { freed_bytes: Some(0) });
    }
    let freed = AtomicU64::new(0);
    let reported = AtomicBool::new(false);
    let callback = Callback::with_purge_progress(cancel, &freed, &reported);
    // Certains gestionnaires établissent la liste des fichiers dans
    // GetSpaceUsed : le scan et la purge doivent utiliser la même instance.
    let mut current_estimate = 0u64;
    let scan_result = unsafe {
        ((*(*handler.interface).vtable).get_space_used)(
            handler.interface,
            &mut current_estimate,
            callback.as_interface(),
        )
    };
    if scan_result != S_OK && scan_result != 1 {
        return Err(hresult_error("IEmptyVolumeCache::GetSpaceUsed", scan_result));
    }
    if cancel.load(Ordering::Acquire) {
        return Err("nettoyage Cleanmgr annulé après analyse".to_owned());
    }
    // SAFETY: le gestionnaire a été initialisé et le callback est valide.
    let purge_result = unsafe {
        ((*(*handler.interface).vtable).purge)(handler.interface, u64::MAX, callback.as_interface())
    };
    if downloaded_program_files_are_empty(key_name, scan_result, current_estimate, purge_result) {
        return Ok(PurgeResult { freed_bytes: Some(0) });
    }
    if purge_result != S_OK {
        return Err(hresult_error("IEmptyVolumeCache::Purge", purge_result));
    }
    if cancel.load(Ordering::Acquire) {
        return Err("nettoyage Cleanmgr interrompu".to_owned());
    }
    Ok(PurgeResult {
        freed_bytes: reported.load(Ordering::Acquire).then(|| freed.load(Ordering::Acquire)),
    })
}

fn downloaded_program_files_are_empty(
    key_name: &str,
    scan_result: i32,
    estimate: u64,
    purge_result: i32,
) -> bool {
    key_name.eq_ignore_ascii_case("Downloaded Program Files")
        && scan_result == S_OK
        && estimate == 0
        && purge_result == STG_E_NOMOREFILES
}

#[cfg(windows)]
struct Apartment;

#[cfg(windows)]
impl Apartment {
    fn initialize() -> Result<Self, String> {
        use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        // SAFETY: l'appel est effectué sur le worker dédié et le même thread
        // appellera CoUninitialize grâce au Drop ci-dessous.
        let result = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        if result < 0 { Err(hresult_error("CoInitializeEx", result)) } else { Ok(Self) }
    }
}

#[cfg(windows)]
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: CoInitializeEx a réussi sur ce thread.
        unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
    }
}

#[cfg(windows)]
struct RegistryKey(windows_sys::Win32::System::Registry::HKEY);

#[cfg(windows)]
impl Drop for RegistryKey {
    fn drop(&mut self) {
        // SAFETY: le handle provient de RegOpenKeyExW et n'est fermé qu'une fois.
        unsafe { windows_sys::Win32::System::Registry::RegCloseKey(self.0) };
    }
}

#[cfg(windows)]
fn open_handler_key(key_name: &str) -> Result<(RegistryKey, windows_sys::core::GUID), String> {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ, RegOpenKeyExW, RegQueryValueExW,
    };

    if key_name.is_empty()
        || key_name.contains(['\\', '/', '\0'])
        || key_name.encode_utf16().count() > 255
    {
        return Err("identifiant de gestionnaire Cleanmgr invalide".to_owned());
    }
    let path = wide_null(&format!("{VOLUME_CACHES_KEY}\\{key_name}"));
    let mut handle: HKEY = std::ptr::null_mut();
    // SAFETY: chemin UTF-16 terminé par NUL et sortie mutable valide.
    let status =
        unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut handle) };
    if status != 0 {
        return Err(format!("gestionnaire Cleanmgr non accessible (code {status})"));
    }
    let key = RegistryKey(handle);

    let mut value_type = 0u32;
    let mut byte_count = 0u32;
    // SAFETY: un nom nul désigne la valeur par défaut de la clé.
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            std::ptr::null(),
            std::ptr::null_mut(),
            &mut value_type,
            std::ptr::null_mut(),
            &mut byte_count,
        )
    };
    if status != 0 || value_type != REG_SZ || byte_count < 2 || byte_count > 1024 {
        return Err(format!("CLSID absent pour le gestionnaire {key_name}"));
    }
    let mut buffer = vec![0u16; (byte_count as usize).div_ceil(2)];
    // SAFETY: le buffer est dimensionné à partir de la taille donnée par le
    // Registre et la taille réelle est renvoyée par Windows.
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            std::ptr::null(),
            std::ptr::null_mut(),
            &mut value_type,
            buffer.as_mut_ptr().cast(),
            &mut byte_count,
        )
    };
    if status != 0 {
        return Err(format!("CLSID illisible pour le gestionnaire {key_name}"));
    }
    let end = buffer.iter().position(|character| *character == 0).unwrap_or(buffer.len());
    let value = String::from_utf16(&buffer[..end])
        .map_err(|_| format!("CLSID invalide pour le gestionnaire {key_name}"))?;
    let clsid = parse_guid(&value)
        .ok_or_else(|| format!("CLSID invalide pour le gestionnaire {key_name}"))?;
    Ok((key, clsid))
}

#[cfg(windows)]
struct InitializedHandler {
    _apartment: Apartment,
    _registry_key: RegistryKey,
    interface: *mut CacheInterface,
    initialized: bool,
}

#[cfg(windows)]
impl InitializedHandler {
    fn create(key_name: &str) -> Result<Self, String> {
        let (registry_key, clsid) = open_handler_key(key_name)?;
        Self::create_with_key(key_name, registry_key, clsid)
    }

    fn create_with_key(
        key_name: &str,
        registry_key: RegistryKey,
        clsid: windows_sys::core::GUID,
    ) -> Result<Self, String> {
        use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};

        let apartment = Apartment::initialize()?;
        let mut raw = std::ptr::null_mut();
        // SAFETY: CLSID vient de la clé allowlistée, l'interface demandée est
        // documentée et CoCreateInstance initialise le pointeur de sortie.
        let result = unsafe {
            CoCreateInstance(
                &clsid,
                std::ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_IEMPTY_VOLUME_CACHE,
                &mut raw,
            )
        };
        if result < 0 || raw.is_null() {
            return Err(hresult_error("CoCreateInstance Cleanmgr", result));
        }
        let interface = raw.cast::<CacheInterface>();
        let windows_directory = match crate::windows::paths::windows_directory() {
            Ok(path) => path,
            Err(error) => {
                // SAFETY: interface provient de CoCreateInstance.
                unsafe { ((*(*interface).vtable).release)(interface) };
                return Err(error);
            }
        };
        let volume = windows_directory
            .components()
            .next()
            .map(|component| component.as_os_str().to_string_lossy().to_string())
            .filter(|root| root.ends_with(':'));
        let Some(volume) = volume else {
            // SAFETY: interface provient de CoCreateInstance.
            unsafe { ((*(*interface).vtable).release)(interface) };
            return Err("lecteur Windows introuvable pour Cleanmgr".to_owned());
        };
        let volume = wide_null(&volume);
        let key_name_wide = wide_null(key_name);
        let mut display_name = std::ptr::null_mut();
        let mut description = std::ptr::null_mut();
        let mut button_text = std::ptr::null_mut();
        let mut flags = 0u32;
        // Windows récents utilisent IEmptyVolumeCache2::InitializeEx, qui
        // reçoit aussi le nom de la clé. Repli sur Initialize pour les anciens
        // gestionnaires qui n'exposent que l'interface de base.
        let mut raw_v2 = std::ptr::null_mut();
        // SAFETY: l'interface a été créée par CoCreateInstance et IID2 est
        // l'identifiant documenté de l'interface dérivée.
        let query_result = unsafe {
            ((*(*interface).vtable).query_interface)(
                interface,
                &IID_IEMPTY_VOLUME_CACHE2,
                &mut raw_v2,
            )
        };
        let result = if query_result >= 0 && !raw_v2.is_null() {
            let interface2 = raw_v2.cast::<CacheInterface2>();
            // SAFETY: le pointeur a été obtenu par QueryInterface; les sorties,
            // la clé et les chaînes vivent pendant InitializeEx.
            let result = unsafe {
                ((*(*interface2).vtable).initialize_ex)(
                    interface2,
                    registry_key.0,
                    volume.as_ptr(),
                    key_name_wide.as_ptr(),
                    &mut display_name,
                    &mut description,
                    &mut button_text,
                    &mut flags,
                )
            };
            // SAFETY: QueryInterface a ajouté une référence distincte.
            unsafe { ((*(*interface2).vtable).release)(interface2) };
            result
        } else {
            if !raw_v2.is_null() {
                // SAFETY: QueryInterface a renvoyé un pointeur d'interface.
                let interface2 = raw_v2.cast::<CacheInterface2>();
                unsafe { ((*(*interface2).vtable).release)(interface2) };
            }
            // SAFETY: la clé Registre, le volume et les sorties sont valides.
            unsafe {
                ((*(*interface).vtable).initialize)(
                    interface,
                    registry_key.0,
                    volume.as_ptr(),
                    &mut display_name,
                    &mut description,
                    &mut flags,
                )
            }
        };
        // SAFETY: les chaînes sont allouées par le fournisseur COM et la
        // convention de l'interface les libère avec CoTaskMemFree.
        unsafe {
            if !display_name.is_null() {
                windows_sys::Win32::System::Com::CoTaskMemFree(display_name.cast());
            }
            if !description.is_null() {
                windows_sys::Win32::System::Com::CoTaskMemFree(description.cast());
            }
            if !button_text.is_null() {
                windows_sys::Win32::System::Com::CoTaskMemFree(button_text.cast());
            }
        }
        if result < 0 {
            // SAFETY: interface provient de CoCreateInstance.
            unsafe { ((*(*interface).vtable).release)(interface) };
            return Err(hresult_error("IEmptyVolumeCache::Initialize", result));
        }
        let _ = flags;
        Ok(Self {
            _apartment: apartment,
            _registry_key: registry_key,
            interface,
            // S_FALSE signifie que le gestionnaire n'a rien à supprimer.
            initialized: result == S_OK,
        })
    }
}

#[cfg(windows)]
impl Drop for InitializedHandler {
    fn drop(&mut self) {
        // SAFETY: interface est détenue par cette structure depuis la réussite
        // de CoCreateInstance et est libérée même si Deactivate échoue.
        unsafe {
            if self.initialized {
                let mut flags = 0u32;
                ((*(*self.interface).vtable).deactivate)(self.interface, &mut flags);
            }
            ((*(*self.interface).vtable).release)(self.interface);
        }
    }
}

#[cfg(windows)]
#[repr(C)]
struct CacheInterface {
    vtable: *const CacheVTable,
}

#[cfg(windows)]
#[repr(C)]
struct CacheVTable {
    query_interface: unsafe extern "system" fn(
        *mut CacheInterface,
        *const windows_sys::core::GUID,
        *mut *mut std::ffi::c_void,
    ) -> i32,
    add_ref: unsafe extern "system" fn(*mut CacheInterface) -> u32,
    release: unsafe extern "system" fn(*mut CacheInterface) -> u32,
    initialize: unsafe extern "system" fn(
        *mut CacheInterface,
        windows_sys::Win32::System::Registry::HKEY,
        *const u16,
        *mut *mut u16,
        *mut *mut u16,
        *mut u32,
    ) -> i32,
    get_space_used:
        unsafe extern "system" fn(*mut CacheInterface, *mut u64, *mut CallbackInterface) -> i32,
    purge: unsafe extern "system" fn(*mut CacheInterface, u64, *mut CallbackInterface) -> i32,
    show_properties:
        unsafe extern "system" fn(*mut CacheInterface, windows_sys::Win32::Foundation::HWND) -> i32,
    deactivate: unsafe extern "system" fn(*mut CacheInterface, *mut u32) -> i32,
}

#[cfg(windows)]
#[repr(C)]
struct CacheInterface2 {
    vtable: *const CacheVTable2,
}

#[cfg(windows)]
#[repr(C)]
struct CacheVTable2 {
    query_interface: unsafe extern "system" fn(
        *mut CacheInterface2,
        *const windows_sys::core::GUID,
        *mut *mut std::ffi::c_void,
    ) -> i32,
    add_ref: unsafe extern "system" fn(*mut CacheInterface2) -> u32,
    release: unsafe extern "system" fn(*mut CacheInterface2) -> u32,
    initialize: unsafe extern "system" fn(
        *mut CacheInterface2,
        windows_sys::Win32::System::Registry::HKEY,
        *const u16,
        *mut *mut u16,
        *mut *mut u16,
        *mut u32,
    ) -> i32,
    get_space_used:
        unsafe extern "system" fn(*mut CacheInterface2, *mut u64, *mut CallbackInterface) -> i32,
    purge: unsafe extern "system" fn(*mut CacheInterface2, u64, *mut CallbackInterface) -> i32,
    show_properties: unsafe extern "system" fn(
        *mut CacheInterface2,
        windows_sys::Win32::Foundation::HWND,
    ) -> i32,
    deactivate: unsafe extern "system" fn(*mut CacheInterface2, *mut u32) -> i32,
    initialize_ex: unsafe extern "system" fn(
        *mut CacheInterface2,
        windows_sys::Win32::System::Registry::HKEY,
        *const u16,
        *const u16,
        *mut *mut u16,
        *mut *mut u16,
        *mut *mut u16,
        *mut u32,
    ) -> i32,
}

#[cfg(windows)]
#[repr(C)]
struct CallbackInterface {
    vtable: *const CallbackVTable,
}

#[cfg(windows)]
#[repr(C)]
struct CallbackVTable {
    query_interface: unsafe extern "system" fn(
        *mut CallbackInterface,
        *const windows_sys::core::GUID,
        *mut *mut std::ffi::c_void,
    ) -> i32,
    add_ref: unsafe extern "system" fn(*mut CallbackInterface) -> u32,
    release: unsafe extern "system" fn(*mut CallbackInterface) -> u32,
    scan_progress: unsafe extern "system" fn(*mut CallbackInterface, u64, u32, *const u16) -> i32,
    purge_progress:
        unsafe extern "system" fn(*mut CallbackInterface, u64, u64, u32, *const u16) -> i32,
}

#[cfg(windows)]
#[repr(C)]
struct Callback {
    interface: CallbackInterface,
    references: AtomicU32,
    cancel: *const AtomicBool,
    freed_bytes: Option<*const AtomicU64>,
    purge_reported: Option<*const AtomicBool>,
}

#[cfg(windows)]
impl Callback {
    fn new(cancel: &AtomicBool, freed_bytes: Option<&AtomicU64>) -> Self {
        static VTABLE: CallbackVTable = CallbackVTable {
            query_interface: callback_query_interface,
            add_ref: callback_add_ref,
            release: callback_release,
            scan_progress: callback_scan_progress,
            purge_progress: callback_purge_progress,
        };
        Self {
            interface: CallbackInterface { vtable: &VTABLE },
            references: AtomicU32::new(1),
            cancel,
            freed_bytes: freed_bytes.map(std::ptr::from_ref),
            purge_reported: None,
        }
    }

    fn with_purge_progress(cancel: &AtomicBool, freed: &AtomicU64, reported: &AtomicBool) -> Self {
        let mut callback = Self::new(cancel, Some(freed));
        callback.purge_reported = Some(std::ptr::from_ref(reported));
        callback
    }

    fn as_interface(&self) -> *mut CallbackInterface {
        std::ptr::from_ref(&self.interface).cast_mut()
    }
}

#[cfg(windows)]
unsafe extern "system" fn callback_query_interface(
    this: *mut CallbackInterface,
    iid: *const windows_sys::core::GUID,
    output: *mut *mut std::ffi::c_void,
) -> i32 {
    if this.is_null() || iid.is_null() || output.is_null() {
        return E_NOINTERFACE;
    }
    // SAFETY: les pointeurs proviennent de l'appelant COM et sont vérifiés.
    let iid = unsafe { &*iid };
    if !guid_eq(iid, &IID_IUNKNOWN) && !guid_eq(iid, &IID_IEMPTY_VOLUME_CACHE_CALLBACK) {
        // SAFETY: sortie vérifiée par la branche précédente.
        unsafe { *output = std::ptr::null_mut() };
        return E_NOINTERFACE;
    }
    // SAFETY: `this` est le premier champ de Callback et l'objet est vivant.
    let callback = unsafe { &*(this.cast::<Callback>()) };
    callback.references.fetch_add(1, Ordering::Relaxed);
    // SAFETY: sortie vérifiée par la branche précédente.
    unsafe { *output = this.cast() };
    S_OK
}

#[cfg(windows)]
fn guid_eq(left: &windows_sys::core::GUID, right: &windows_sys::core::GUID) -> bool {
    left.data1 == right.data1
        && left.data2 == right.data2
        && left.data3 == right.data3
        && left.data4 == right.data4
}

#[cfg(windows)]
unsafe extern "system" fn callback_add_ref(this: *mut CallbackInterface) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: `this` est un objet callback vivant pendant l'appel COM.
    unsafe { &*this.cast::<Callback>() }.references.fetch_add(1, Ordering::Relaxed) + 1
}

#[cfg(windows)]
unsafe extern "system" fn callback_release(this: *mut CallbackInterface) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: le callback appartient à la pile de l'appelant; seul son compteur
    // évolue ici et l'objet n'est jamais libéré par COM.
    unsafe { &*this.cast::<Callback>() }.references.fetch_sub(1, Ordering::Release) - 1
}

#[cfg(windows)]
unsafe extern "system" fn callback_scan_progress(
    this: *mut CallbackInterface,
    _space_used: u64,
    _flags: u32,
    _status: *const u16,
) -> i32 {
    if callback_cancelled(this) { E_ABORT } else { S_OK }
}

#[cfg(windows)]
unsafe extern "system" fn callback_purge_progress(
    this: *mut CallbackInterface,
    space_freed: u64,
    _space_to_free: u64,
    _flags: u32,
    _status: *const u16,
) -> i32 {
    if this.is_null() {
        return E_ABORT;
    }
    // SAFETY: `this` est un objet callback vivant pendant l'appel COM.
    let callback = unsafe { &*this.cast::<Callback>() };
    // Des gestionnaires renvoient des valeurs négatives converties en u64
    // (notamment -1) au lieu d'une mesure exploitable.
    let valid = space_freed <= i64::MAX as u64;
    if let Some(freed_bytes) = callback.freed_bytes {
        // SAFETY: l'AtomicU64 est conservé pendant l'appel synchrone à Purge.
        unsafe { &*freed_bytes }.store(if valid { space_freed } else { 0 }, Ordering::Release);
    }
    if let Some(reported) = callback.purge_reported {
        unsafe { &*reported }.store(valid, Ordering::Release);
    }
    if callback_cancelled(this) { E_ABORT } else { S_OK }
}

#[cfg(windows)]
fn callback_cancelled(this: *mut CallbackInterface) -> bool {
    if this.is_null() {
        return true;
    }
    // SAFETY: `this` est un objet callback vivant pendant l'appel COM.
    let callback = unsafe { &*this.cast::<Callback>() };
    // SAFETY: l'AtomicBool emprunté reste vivant jusqu'au retour COM.
    unsafe { &*callback.cancel }.load(Ordering::Acquire)
}

#[cfg(windows)]
fn wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn parse_guid(value: &str) -> Option<windows_sys::core::GUID> {
    let compact = value
        .chars()
        .filter(|character| *character != '{' && *character != '}' && *character != '-')
        .collect::<String>();
    if compact.len() != 32 || !compact.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some(windows_sys::core::GUID {
        data1: u32::from_str_radix(&compact[0..8], 16).ok()?,
        data2: u16::from_str_radix(&compact[8..12], 16).ok()?,
        data3: u16::from_str_radix(&compact[12..16], 16).ok()?,
        data4: [
            u8::from_str_radix(&compact[16..18], 16).ok()?,
            u8::from_str_radix(&compact[18..20], 16).ok()?,
            u8::from_str_radix(&compact[20..22], 16).ok()?,
            u8::from_str_radix(&compact[22..24], 16).ok()?,
            u8::from_str_radix(&compact[24..26], 16).ok()?,
            u8::from_str_radix(&compact[26..28], 16).ok()?,
            u8::from_str_radix(&compact[28..30], 16).ok()?,
            u8::from_str_radix(&compact[30..32], 16).ok()?,
        ],
    })
}

#[cfg(windows)]
fn hresult_error(action: &str, result: i32) -> String {
    format!("{action} a échoué (HRESULT 0x{:08X})", result as u32)
}

#[cfg(not(windows))]
fn open_handler_key(_key_name: &str) -> Result<(), String> {
    Err("Cleanmgr est disponible uniquement sous Windows".to_owned())
}

#[cfg(not(windows))]
fn hresult_error(action: &str, result: i32) -> String {
    format!("{action} a échoué (HRESULT 0x{:08X})", result as u32)
}

#[cfg(not(windows))]
pub fn measure_handler(_key_name: &str, _cancel: &AtomicBool) -> Result<Option<u64>, String> {
    Err("Cleanmgr est disponible uniquement sous Windows".to_owned())
}

#[cfg(not(windows))]
pub fn purge_handler(_key_name: &str, _cancel: &AtomicBool) -> Result<PurgeResult, String> {
    Err("Cleanmgr est disponible uniquement sous Windows".to_owned())
}

#[cfg(not(windows))]
pub fn purge_all_handler(_key_name: &str, _cancel: &AtomicBool) -> Result<PurgeResult, String> {
    Err("Cleanmgr est disponible uniquement sous Windows".to_owned())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn scan_interprets_unknown_space_without_a_huge_estimate() {
        assert_eq!(interpret_scan_result(S_OK, 7).unwrap(), Some(7));
        assert_eq!(interpret_scan_result(S_OK, u64::MAX).unwrap(), None);
        assert_eq!(interpret_scan_result(1, 0).unwrap(), None);
        assert!(interpret_scan_result(E_ABORT, 0).is_err());
    }

    #[test]
    fn no_more_files_is_only_ignored_for_the_specific_empty_handler() {
        assert!(downloaded_program_files_are_empty(
            "Downloaded Program Files",
            S_OK,
            0,
            STG_E_NOMOREFILES
        ));
        assert!(!downloaded_program_files_are_empty(
            "Downloaded Program Files",
            S_OK,
            1,
            STG_E_NOMOREFILES
        ));
        assert!(!downloaded_program_files_are_empty(
            "Downloaded Program Files",
            1,
            0,
            STG_E_NOMOREFILES
        ));
        assert!(!downloaded_program_files_are_empty("Temporary Files", S_OK, 0, STG_E_NOMOREFILES));
        assert!(!downloaded_program_files_are_empty("Downloaded Program Files", S_OK, 0, E_ABORT));
    }

    #[test]
    fn purge_callback_distinguishes_zero_from_no_report() {
        let cancel = AtomicBool::new(false);
        let bytes = AtomicU64::new(0);
        let reported = AtomicBool::new(false);
        let callback = Callback::with_purge_progress(&cancel, &bytes, &reported);
        assert!(!reported.load(Ordering::Acquire));
        unsafe { callback_purge_progress(callback.as_interface(), 0, 0, 0, std::ptr::null()) };
        assert!(reported.load(Ordering::Acquire));
        assert_eq!(bytes.load(Ordering::Acquire), 0);
        unsafe { callback_purge_progress(callback.as_interface(), 42, 0, 0, std::ptr::null()) };
        assert_eq!(bytes.load(Ordering::Acquire), 42);
        unsafe {
            callback_purge_progress(callback.as_interface(), u64::MAX, 0, 0, std::ptr::null())
        };
        assert!(!reported.load(Ordering::Acquire));
        assert_eq!(bytes.load(Ordering::Acquire), 0);
        unsafe {
            callback_purge_progress(callback.as_interface(), u64::MAX - 42, 0, 0, std::ptr::null())
        };
        assert!(!reported.load(Ordering::Acquire));
        unsafe { callback_purge_progress(callback.as_interface(), 13, 0, 0, std::ptr::null()) };
        assert!(reported.load(Ordering::Acquire));
        assert_eq!(bytes.load(Ordering::Acquire), 13);
        cancel.store(true, Ordering::Release);
        assert_eq!(
            unsafe { callback_purge_progress(callback.as_interface(), 42, 0, 0, std::ptr::null()) },
            E_ABORT
        );
    }

    #[test]
    #[ignore = "test Windows réel sur un dossier temporaire et une clé volatile isolés"]
    fn native_data_driven_cleaner_rescans_and_purges_only_fixture_files() {
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        use windows_sys::Win32::System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_CREATED_NEW_KEY, REG_OPTION_VOLATILE,
            REG_SZ, RegCreateKeyExW, RegDeleteKeyW, RegOpenKeyExW, RegSetValueExW,
        };
        let unique = format!(
            "AssistoolsCleanmgrTest-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        );
        let path = std::env::temp_dir().join(&unique);
        fs::create_dir(&path).unwrap();
        struct Fixture {
            path: PathBuf,
            key: Vec<u16>,
            created_key: bool,
        }
        impl Drop for Fixture {
            fn drop(&mut self) {
                if self.created_key {
                    unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, self.key.as_ptr()) };
                }
                let _ = fs::remove_dir_all(&self.path);
            }
        }
        let key_path = wide_null(&format!("Software\\{unique}"));
        let mut fixture = Fixture { path, key: key_path, created_key: false };
        let mut key: HKEY = std::ptr::null_mut();
        let mut disposition = 0;
        let result = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                fixture.key.as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_VOLATILE,
                KEY_READ | KEY_WRITE,
                std::ptr::null(),
                &mut key,
                &mut disposition,
            )
        };
        assert_eq!(result, 0, "création de la clé volatile de test");
        assert_eq!(disposition, REG_CREATED_NEW_KEY, "la clé de test doit être nouvelle");
        fixture.created_key = true;
        let guard = RegistryKey(key);
        let set_string = |name: &str, value: &str| {
            let name = wide_null(name);
            let value = wide_null(value);
            let status = unsafe {
                RegSetValueExW(
                    guard.0,
                    name.as_ptr(),
                    0,
                    REG_SZ,
                    value.as_ptr().cast(),
                    (value.len() * 2) as u32,
                )
            };
            assert_eq!(status, 0, "écriture de la clé de test");
        };
        set_string("Folder", &fixture.path.to_string_lossy());
        set_string("FileList", "assistools-fixture-*.tmp");
        set_string("Display", "Assistools test isolé");
        set_string("Description", "Fichiers temporaires de test uniquement");
        let open = || {
            let mut handle: HKEY = std::ptr::null_mut();
            assert_eq!(
                unsafe {
                    RegOpenKeyExW(HKEY_CURRENT_USER, fixture.key.as_ptr(), 0, KEY_READ, &mut handle)
                },
                0
            );
            let clsid = parse_guid("{C0E13E61-0CC6-11D1-BBB6-0060978B2AE6}").unwrap();
            InitializedHandler::create_with_key(
                "Assistools isolated test",
                RegistryKey(handle),
                clsid,
            )
            .expect("initialisation du gestionnaire Windows")
        };
        let first = fixture.path.join("assistools-fixture-one.tmp");
        let second = fixture.path.join("assistools-fixture-two.tmp");
        let protected = fixture.path.join("unselected.keep");
        fs::write(&first, b"preview").unwrap();
        fs::write(&protected, b"do not delete").unwrap();
        let cancel = AtomicBool::new(false);
        let old_estimate = {
            let handler = open();
            let callback = Callback::new(&cancel, None);
            let mut bytes = 0;
            let hr = unsafe {
                ((*(*handler.interface).vtable).get_space_used)(
                    handler.interface,
                    &mut bytes,
                    callback.as_interface(),
                )
            };
            assert_eq!(hr, S_OK);
            bytes
        };
        assert!(old_estimate > 0);
        fs::write(&first, vec![7; 16384]).unwrap();
        fs::write(&second, vec![8; 16384]).unwrap();
        let result = purge_initialized_handler(&open(), "fixture", &cancel)
            .expect("purge Windows du dossier de test");
        assert!(!first.exists(), "le fichier modifié doit être supprimé");
        assert!(!second.exists(), "le fichier ajouté après aperçu doit être supprimé");
        assert_eq!(fs::read(&protected).unwrap(), b"do not delete");
        eprintln!("aperçu initial {old_estimate} octets ; retour Windows {:?}", result.freed_bytes);
        let empty_estimate = {
            let handler = open();
            let callback = Callback::new(&cancel, None);
            let mut bytes = 123;
            let hr = unsafe {
                ((*(*handler.interface).vtable).get_space_used)(
                    handler.interface,
                    &mut bytes,
                    callback.as_interface(),
                )
            };
            assert_eq!(hr, S_OK);
            bytes
        };
        assert_eq!(empty_estimate, 0);
        let created_after_empty_preview = fixture.path.join("assistools-fixture-three.tmp");
        fs::write(&created_after_empty_preview, b"created after zero preview").unwrap();
        purge_initialized_handler(&open(), "fixture", &cancel)
            .expect("purge après estimation nulle");
        assert!(!created_after_empty_preview.exists());
        assert_eq!(fs::read(&protected).unwrap(), b"do not delete");

        // Même CLSID et mêmes paramètres FileList/Flags que DownloadsFolder,
        // mais racine strictement confinée au dossier temporaire de test.
        let downloads = fixture.path.join("isolated-downloads");
        fs::create_dir(&downloads).unwrap();
        let nested = downloads.join("nested");
        fs::create_dir(&nested).unwrap();
        fs::write(nested.join("document.txt"), b"fixture only").unwrap();
        set_string("Folder", &downloads.to_string_lossy());
        set_string("FileList", "*.*");
        let flags = 65u32;
        let flags_name = wide_null("Flags");
        let status = unsafe {
            RegSetValueExW(
                guard.0,
                flags_name.as_ptr(),
                0,
                windows_sys::Win32::System::Registry::REG_DWORD,
                (&flags as *const u32).cast(),
                4,
            )
        };
        assert_eq!(status, 0);
        purge_initialized_handler(&open(), "fixture", &cancel)
            .expect("purge DownloadsFolder isolée");
        assert!(!nested.exists(), "le sous-dossier sélectionné doit être supprimé");
        assert_eq!(fs::read(&protected).unwrap(), b"do not delete");
        drop(guard);
    }

    #[test]
    #[ignore = "interrogation Windows en lecture seule de la configuration courante"]
    fn inspect_actual_file_history_without_modifying_it() {
        let status = file_history_status();
        eprintln!("État Historique des fichiers : {status:?}");
        if status == FileHistoryStatus::NoTarget {
            assert_eq!(purge_file_history_versions(&AtomicBool::new(false)).unwrap(), status);
        }
    }

    #[test]
    #[ignore = "analyse native en lecture seule du gestionnaire demandé"]
    fn inspect_actual_cleanmgr_handler() {
        let name = std::env::var("ASSISTOOLS_TEST_CLEANMGR_HANDLER").expect("nom du gestionnaire");
        assert_ne!(name, "User file versions", "l’historique utilise une autre API");
        let result = measure_handler(&name, &AtomicBool::new(false));
        eprintln!("{name} : {result:?}");
    }
}
