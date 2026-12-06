//! Optional integration test using an isolated, temporary Windows Cloud Files
//! provider. It never uses an actual OneDrive or Nextcloud account.
use std::{
    ffi::OsStr,
    fs,
    os::windows::ffi::OsStrExt,
    path::PathBuf,
    sync::atomic::{AtomicI32, AtomicUsize, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::Storage::{CloudFilters::*, FileSystem::FILE_ATTRIBUTE_NORMAL};

static CONTENT: [u8; 4096] = [0x5a; 4096];
static CALLBACK_COUNT: AtomicUsize = AtomicUsize::new(0);
static CALLBACK_RESULT: AtomicI32 = AtomicI32::new(0);

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(Some(0)).collect()
}

unsafe extern "system" fn fetch(
    info: *const CF_CALLBACK_INFO,
    params: *const CF_CALLBACK_PARAMETERS,
) {
    if info.is_null() || params.is_null() {
        return;
    }
    let info = unsafe { &*info };
    let fetch = unsafe { (*params).Anonymous.FetchData };
    let offset = fetch.RequiredFileOffset;
    let length = fetch.RequiredLength;
    if offset < 0 || length <= 0 || offset.saturating_add(length) > CONTENT.len() as i64 {
        CALLBACK_RESULT.store(-1, Ordering::Relaxed);
        return;
    }
    let operation = CF_OPERATION_INFO {
        StructSize: std::mem::size_of::<CF_OPERATION_INFO>() as u32,
        Type: CF_OPERATION_TYPE_TRANSFER_DATA,
        ConnectionKey: info.ConnectionKey,
        TransferKey: info.TransferKey,
        RequestKey: info.RequestKey,
        ..CF_OPERATION_INFO::default()
    };
    let mut parameters = CF_OPERATION_PARAMETERS::default();
    parameters.ParamSize = (std::mem::offset_of!(CF_OPERATION_PARAMETERS, Anonymous)
        + std::mem::size_of::<CF_OPERATION_PARAMETERS_0_0>()) as u32;
    parameters.Anonymous.TransferData = CF_OPERATION_PARAMETERS_0_0 {
        Flags: CF_OPERATION_TRANSFER_DATA_FLAG_NONE,
        CompletionStatus: 0,
        Buffer: unsafe { CONTENT.as_ptr().add(offset as usize) }.cast(),
        Offset: offset,
        Length: length,
    };
    let result = unsafe { CfExecute(&operation, &mut parameters) };
    CALLBACK_RESULT.store(result, Ordering::Relaxed);
    CALLBACK_COUNT.fetch_add(1, Ordering::Relaxed);
}

struct Fixture {
    parent: PathBuf,
    root: PathBuf,
    wide_root: Vec<u16>,
    registered: bool,
    connection: Option<CF_CONNECTION_KEY>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(key) = self.connection {
            unsafe { CfDisconnectSyncRoot(key) };
        }
        if self.registered {
            unsafe { CfUnregisterSyncRoot(self.wide_root.as_ptr()) };
        }
        // Only this named fixture file and its freshly created directory are touched.
        let _ = fs::remove_file(self.root.join("placeholder.bin"));
        let _ = fs::remove_dir(&self.root);
        let _ = fs::remove_file(self.parent.join("archive.zip"));
        let _ = fs::remove_dir(&self.parent);
    }
}

fn check(result: i32, operation: &str) {
    assert!(result >= 0, "{operation}: HRESULT 0x{:08X}", result as u32);
}

#[test]
#[ignore = "crée temporairement un fournisseur Cloud Files isolé dans le dossier temporaire"]
fn cloud_placeholder_round_trip() {
    let id = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let base = std::env::temp_dir();
    let parent = base.join(format!("assistools-cloud-fixture-{}-{id}", std::process::id()));
    assert_eq!(parent.parent(), Some(base.as_path()));
    fs::create_dir(&parent).unwrap();
    let root = parent.join("source");
    let mut fixture = Fixture {
        wide_root: wide(root.as_os_str()),
        parent,
        root,
        registered: false,
        connection: None,
    };
    fs::create_dir(&fixture.root).unwrap();
    let name = wide(OsStr::new("Assistools test temporaire"));
    let version = wide(OsStr::new("1"));
    let registration = CF_SYNC_REGISTRATION {
        StructSize: std::mem::size_of::<CF_SYNC_REGISTRATION>() as u32,
        ProviderName: name.as_ptr(),
        ProviderVersion: version.as_ptr(),
        ..CF_SYNC_REGISTRATION::default()
    };
    let mut policies = CF_SYNC_POLICIES {
        StructSize: std::mem::size_of::<CF_SYNC_POLICIES>() as u32,
        ..CF_SYNC_POLICIES::default()
    };
    policies.Hydration.Primary = CF_HYDRATION_POLICY_FULL;
    policies.Population.Primary = CF_POPULATION_POLICY_ALWAYS_FULL;
    check(
        unsafe {
            CfRegisterSyncRoot(
                fixture.wide_root.as_ptr(),
                &registration,
                &policies,
                CF_REGISTER_FLAG_NONE,
            )
        },
        "CfRegisterSyncRoot",
    );
    fixture.registered = true;
    let callbacks = [
        CF_CALLBACK_REGISTRATION { Type: CF_CALLBACK_TYPE_FETCH_DATA, Callback: Some(fetch) },
        CF_CALLBACK_REGISTRATION { Type: CF_CALLBACK_TYPE_NONE, Callback: None },
    ];
    let mut connection = 0;
    check(
        unsafe {
            CfConnectSyncRoot(
                fixture.wide_root.as_ptr(),
                callbacks.as_ptr(),
                std::ptr::null(),
                CF_CONNECT_FLAG_NONE,
                &mut connection,
            )
        },
        "CfConnectSyncRoot",
    );
    fixture.connection = Some(connection);
    let filename = wide(OsStr::new("placeholder.bin"));
    let mut placeholder = CF_PLACEHOLDER_CREATE_INFO::default();
    placeholder.RelativeFileName = filename.as_ptr();
    placeholder.FsMetadata.BasicInfo.FileAttributes = FILE_ATTRIBUTE_NORMAL;
    placeholder.FsMetadata.FileSize = CONTENT.len() as i64;
    let identity = [1u8];
    placeholder.FileIdentity = identity.as_ptr().cast();
    placeholder.FileIdentityLength = identity.len() as u32;
    let mut processed = 0;
    check(
        unsafe {
            CfCreatePlaceholders(
                fixture.wide_root.as_ptr(),
                &mut placeholder,
                1,
                CF_CREATE_FLAG_NONE,
                &mut processed,
            )
        },
        "CfCreatePlaceholders",
    );
    check(placeholder.Result, "création du fichier cloud");
    assert_eq!(processed, 1);
    let source = super::sources::BackupSource {
        name: "Cloud test".into(),
        path: fixture.root.clone(),
        selected: true,
        custom: true,
    };
    let scan = super::scan::scan(&[source], |_, _| {});
    assert!(scan.issues.is_empty(), "{:?}", scan.issues);
    assert_eq!(scan.files.len(), 1);
    assert!(scan.files[0].hydrate, "le fichier en ligne doit être détecté");

    let test_exe = std::env::current_exe().unwrap();
    let mut child = std::process::Command::new(test_exe)
        .args(["--exact", "backup::cloud_test::cloud_fixture_child", "--ignored", "--nocapture"])
        .env("ASSISTOOLS_CLOUD_FIXTURE", &fixture.root)
        .env("ASSISTOOLS_CLOUD_ARCHIVE", fixture.parent.join("archive.zip"))
        .spawn()
        .unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > Duration::from_secs(20) {
            let _ = child.kill();
            let _ = child.wait();
            panic!(
                "Le test cloud a dépassé 20 secondes (callbacks : {}, résultat : 0x{:08X})",
                CALLBACK_COUNT.load(Ordering::Relaxed),
                CALLBACK_RESULT.load(Ordering::Relaxed) as u32
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(status.success(), "échec de l’hydratation du fichier isolé");
    assert!(CALLBACK_COUNT.load(Ordering::Relaxed) > 0);
    check(CALLBACK_RESULT.load(Ordering::Relaxed), "CfExecute");
    assert_eq!(fs::read(fixture.root.join("placeholder.bin")).unwrap(), CONTENT);
    let key = fixture.connection.take().unwrap();
    check(unsafe { CfDisconnectSyncRoot(key) }, "CfDisconnectSyncRoot");
    check(unsafe { CfUnregisterSyncRoot(fixture.wide_root.as_ptr()) }, "CfUnregisterSyncRoot");
    fixture.registered = false;
    fs::remove_file(fixture.root.join("placeholder.bin")).unwrap();
    fs::remove_dir(&fixture.root).unwrap();
    fs::remove_file(fixture.parent.join("archive.zip")).unwrap();
    fs::remove_dir(&fixture.parent).unwrap();
    assert!(!fixture.parent.exists());
}

#[test]
#[ignore = "processus auxiliaire du test Cloud Files"]
fn cloud_fixture_child() {
    let Some(path) = std::env::var_os("ASSISTOOLS_CLOUD_FIXTURE") else { return };
    let destination = PathBuf::from(std::env::var_os("ASSISTOOLS_CLOUD_ARCHIVE").unwrap());
    let source = super::sources::BackupSource {
        name: "Cloud test".into(),
        path: PathBuf::from(path),
        selected: true,
        custom: true,
    };
    eprintln!("Analyse du fichier cloud isolé");
    let scan = super::scan::scan(std::slice::from_ref(&source), |_, _| {});
    assert!(scan.files[0].hydrate);
    eprintln!("Démarrage de la sauvegarde cloud isolée");
    let mut cloud_progress = 0;
    let report = super::create::create_archive(&destination, &[source], scan, |p| {
        eprintln!("Phase : {}", p.phase);
        if p.phase == "Téléchargement des fichiers cloud" {
            cloud_progress = cloud_progress.max(p.done);
        }
    })
    .unwrap();
    assert_eq!(cloud_progress, CONTENT.len() as u64);
    assert!(report.verified);
    assert_eq!(report.files, 1);
}
