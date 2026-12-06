#[cfg(not(windows))]
use std::sync::mpsc::Receiver;

#[derive(Clone, Debug, Default)]
pub struct HardwareSnapshot {
    pub storage: StorageInfo,
    pub memory: MemoryInfo,
    pub processor: ProcessorInfo,
    pub battery: Option<BatteryInfo>,
}

#[derive(Clone, Debug, Default)]
pub struct StorageInfo {
    pub root: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub media: String,
    pub model: String,
}

#[derive(Clone, Debug, Default)]
pub struct MemoryInfo {
    pub used_bytes: u64,
    pub total_bytes: u64,
    pub used_percent: u8,
    pub pagefile_used_bytes: u64,
    pub pagefile_total_bytes: u64,
    pub memory_type: String,
    pub speed_mt_s: Option<u32>,
    pub nominal_speed_mt_s: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct BatteryInfo {
    pub designed_capacity_mwh: u32,
    pub full_charged_capacity_mwh: u32,
    pub health_percent: Option<u8>,
    pub cycle_count: Option<u32>,
    pub chemistry: String,
    pub capacity_relative: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ProcessorInfo {
    pub name: String,
    pub physical_cores: u32,
    pub logical_processors: u32,
    pub current_mhz: Option<u32>,
    pub max_mhz: Option<u32>,
    pub usage_percent: Option<u8>,
    pub cpu_alert: bool,
}

#[cfg(windows)]
mod platform {
    use super::{BatteryInfo, HardwareSnapshot, MemoryInfo, ProcessorInfo, StorageInfo};
    use std::{
        ffi::c_void,
        mem::size_of,
        ptr::{null, null_mut, read_unaligned},
        sync::mpsc::{self, Receiver, Sender},
        thread,
        time::Duration,
    };

    use windows_sys::Win32::{
        Devices::DeviceAndDriverInstallation::{
            DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, GUID_DEVCLASS_BATTERY, HDEVINFO,
            SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
            SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
            SetupDiGetDeviceInterfaceDetailW,
        },
        Foundation::{
            CloseHandle, FILETIME, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
        },
        Storage::FileSystem::{
            BusTypeAta, BusTypeAtapi, BusTypeNvme, BusTypeSata, BusTypeScsi, BusTypeUsb,
            BusTypeVirtual, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE,
            GetDiskFreeSpaceExW, GetDriveTypeW, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
            OPEN_EXISTING,
        },
        System::{
            IO::DeviceIoControl,
            Ioctl::{
                DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY,
                PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_QUERY,
                StorageDeviceProperty, StorageDeviceSeekPenaltyProperty, VOLUME_DISK_EXTENTS,
            },
            Power::{
                BATTERY_CAPACITY_RELATIVE, BATTERY_INFORMATION, BATTERY_IS_SHORT_TERM,
                BATTERY_QUERY_INFORMATION, BATTERY_SYSTEM_BATTERY, BATTERY_UNKNOWN_CAPACITY,
                BatteryInformation, CallNtPowerInformation, IOCTL_BATTERY_QUERY_INFORMATION,
                IOCTL_BATTERY_QUERY_TAG, PROCESSOR_POWER_INFORMATION, ProcessorInformation,
            },
            ProcessStatus::{
                ENUM_PAGE_FILE_INFORMATION, EnumPageFilesW, GetPerformanceInfo,
                PERFORMANCE_INFORMATION,
            },
            Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
            SystemInformation::{
                GROUP_AFFINITY, GetLogicalProcessorInformationEx, GetSystemFirmwareTable,
                GlobalMemoryStatusEx, MEMORYSTATUSEX, PROCESSOR_RELATIONSHIP, RSMB,
                RelationProcessorCore, SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
            },
            Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount, GetSystemTimes},
        },
    };

    const MAX_DEVICE_QUERY_BYTES: usize = 1024 * 1024;
    const DRIVE_FIXED: u32 = 3;
    const CPU_ALERT_START_PERCENT: u8 = 95;
    const CPU_ALERT_CLEAR_PERCENT: u8 = 85;
    const CPU_ALERT_REQUIRED_SAMPLES: u8 = 3;

    pub fn spawn_collector() -> Receiver<HardwareSnapshot> {
        let (sender, receiver) = mpsc::channel();
        thread::Builder::new()
            .name("assistools-hardware".to_owned())
            .spawn(move || collect_loop(sender))
            .expect("le collecteur matériel Assistools ne peut pas démarrer");
        receiver
    }

    fn collect_loop(sender: Sender<HardwareSnapshot>) {
        let mut cpu_times = CpuTimes::default();
        let mut snapshot = collect_snapshot();
        refresh_cpu_usage(&mut snapshot.processor, &mut cpu_times);
        if sender.send(snapshot.clone()).is_err() {
            return;
        }

        loop {
            thread::sleep(Duration::from_secs(2));
            refresh_dynamic(&mut snapshot, &mut cpu_times);
            if sender.send(snapshot.clone()).is_err() {
                break;
            }
        }
    }

    fn collect_snapshot() -> HardwareSnapshot {
        let mut snapshot = HardwareSnapshot {
            storage: collect_storage(),
            memory: collect_memory().unwrap_or_default(),
            processor: collect_processor(),
            battery: collect_battery(),
        };

        let (memory_type, speed_mt_s, nominal_speed_mt_s) = read_smbios_memory_info();
        snapshot.memory.memory_type = memory_type.unwrap_or_else(|| "Mémoire vive".to_owned());
        snapshot.memory.speed_mt_s = speed_mt_s;
        snapshot.memory.nominal_speed_mt_s = nominal_speed_mt_s;
        snapshot
    }

    fn collect_battery() -> Option<BatteryInfo> {
        let device_info: HDEVINFO = unsafe {
            SetupDiGetClassDevsW(
                &GUID_DEVCLASS_BATTERY,
                null(),
                null_mut(),
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            )
        };
        if device_info == INVALID_HANDLE_VALUE as isize {
            return None;
        }

        let mut result = None;
        for index in 0..32 {
            let mut interface_data = SP_DEVICE_INTERFACE_DATA {
                cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..Default::default()
            };
            let found = unsafe {
                SetupDiEnumDeviceInterfaces(
                    device_info,
                    null(),
                    &GUID_DEVCLASS_BATTERY,
                    index,
                    &mut interface_data,
                )
            } != 0;
            if !found {
                break;
            }

            let Some(path) = battery_device_path(device_info, &interface_data) else {
                continue;
            };
            if let Some(battery) = query_battery_device(&path) {
                result = Some(battery);
                break;
            }
        }

        unsafe {
            SetupDiDestroyDeviceInfoList(device_info);
        }
        result
    }

    fn battery_device_path(
        device_info: HDEVINFO,
        interface_data: &SP_DEVICE_INTERFACE_DATA,
    ) -> Option<Vec<u16>> {
        let mut required_bytes = 0u32;
        unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                device_info,
                interface_data,
                null_mut(),
                0,
                &mut required_bytes,
                null_mut(),
            );
        }
        if required_bytes < size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32 {
            return None;
        }

        let mut buffer = vec![0u8; required_bytes as usize];
        let detail = buffer.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
        unsafe {
            (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
        }
        let success = unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                device_info,
                interface_data,
                detail,
                required_bytes,
                null_mut(),
                null_mut(),
            )
        } != 0;
        if !success {
            return None;
        }

        let path_capacity = buffer.len().saturating_sub(4) / 2;
        let path =
            unsafe { std::slice::from_raw_parts((*detail).DevicePath.as_ptr(), path_capacity) };
        let length = path.iter().position(|character| *character == 0).unwrap_or(path.len());
        Some(path[..length].iter().copied().chain(std::iter::once(0)).collect())
    }

    fn query_battery_device(path: &[u16]) -> Option<BatteryInfo> {
        let handle = open_battery_handle(path)?;
        let wait = 0u32;
        let mut battery_tag = 0u32;
        let mut returned = 0u32;
        let tag_success = unsafe {
            DeviceIoControl(
                handle.0,
                IOCTL_BATTERY_QUERY_TAG,
                &wait as *const _ as *const c_void,
                size_of::<u32>() as u32,
                &mut battery_tag as *mut _ as *mut c_void,
                size_of::<u32>() as u32,
                &mut returned,
                null_mut(),
            )
        } != 0;
        if !tag_success || battery_tag == 0 {
            return None;
        }

        let query = BATTERY_QUERY_INFORMATION {
            BatteryTag: battery_tag,
            InformationLevel: BatteryInformation,
            AtRate: 0,
        };
        let mut information = BATTERY_INFORMATION::default();
        let information_success = unsafe {
            DeviceIoControl(
                handle.0,
                IOCTL_BATTERY_QUERY_INFORMATION,
                &query as *const _ as *const c_void,
                size_of::<BATTERY_QUERY_INFORMATION>() as u32,
                &mut information as *mut _ as *mut c_void,
                size_of::<BATTERY_INFORMATION>() as u32,
                &mut returned,
                null_mut(),
            )
        } != 0;
        if !information_success
            || information.Capabilities & BATTERY_SYSTEM_BATTERY == 0
            || information.Capabilities & BATTERY_IS_SHORT_TERM != 0
        {
            return None;
        }

        let capacity_relative = information.Capabilities & BATTERY_CAPACITY_RELATIVE != 0;
        let designed_capacity = known_capacity(information.DesignedCapacity);
        let full_charged_capacity = known_capacity(information.FullChargedCapacity);
        let health_percent = (designed_capacity > 0 && full_charged_capacity > 0).then(|| {
            ((full_charged_capacity as f64 / designed_capacity as f64) * 100.0)
                .round()
                .clamp(0.0, 100.0) as u8
        });
        let cycle_count = (information.CycleCount > 0).then_some(information.CycleCount);

        Some(BatteryInfo {
            designed_capacity_mwh: designed_capacity,
            full_charged_capacity_mwh: full_charged_capacity,
            health_percent,
            cycle_count,
            chemistry: battery_chemistry(information.Chemistry, information.Technology),
            capacity_relative,
        })
    }

    fn open_battery_handle(path: &[u16]) -> Option<OwnedHandle> {
        for access in [GENERIC_READ | GENERIC_WRITE, GENERIC_READ] {
            let handle = unsafe {
                CreateFileW(
                    path.as_ptr(),
                    access,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    null(),
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    null_mut(),
                )
            };
            if handle != INVALID_HANDLE_VALUE && handle != null_mut() {
                return Some(OwnedHandle(handle));
            }
        }
        None
    }

    fn known_capacity(value: u32) -> u32 {
        (value != BATTERY_UNKNOWN_CAPACITY).then_some(value).unwrap_or(0)
    }

    fn battery_chemistry(value: [u8; 4], technology: u8) -> String {
        let raw = String::from_utf8_lossy(&value).trim_matches('\0').trim().to_ascii_uppercase();
        match raw.as_str() {
            "LION" | "LI-I" => "Lithium-ion".to_owned(),
            "LIPO" | "LIPOLY" => "Lithium-polymère".to_owned(),
            "NIMH" => "NiMH".to_owned(),
            "NICD" => "NiCd".to_owned(),
            "PBAC" => "Plomb".to_owned(),
            _ if technology == 1 => "Batterie rechargeable".to_owned(),
            _ => raw,
        }
    }

    fn refresh_dynamic(snapshot: &mut HardwareSnapshot, cpu_times: &mut CpuTimes) {
        if let Some(memory) = collect_memory() {
            memory_type_and_speed(&mut snapshot.memory, &memory);
            snapshot.memory.used_bytes = memory.used_bytes;
            snapshot.memory.total_bytes = memory.total_bytes;
            snapshot.memory.used_percent = memory.used_percent;
            snapshot.memory.pagefile_used_bytes = memory.pagefile_used_bytes;
            snapshot.memory.pagefile_total_bytes = memory.pagefile_total_bytes;
        }

        if let Some(storage) = refresh_storage_space(&snapshot.storage.root) {
            snapshot.storage.free_bytes = storage.free_bytes;
            snapshot.storage.total_bytes = storage.total_bytes;
        }

        let (current_mhz, max_mhz) = read_cpu_frequency(snapshot.processor.logical_processors);
        if current_mhz.is_some() {
            snapshot.processor.current_mhz = current_mhz;
        }
        if max_mhz.is_some() {
            snapshot.processor.max_mhz = max_mhz;
        }
        refresh_cpu_usage(&mut snapshot.processor, cpu_times);
    }

    #[derive(Default)]
    struct CpuTimes {
        idle: Option<u64>,
        kernel: Option<u64>,
        user: Option<u64>,
        high_usage_samples: u8,
        alert: bool,
    }

    fn refresh_cpu_usage(processor: &mut ProcessorInfo, previous: &mut CpuTimes) {
        let mut idle = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let success = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } != 0;
        if !success {
            return;
        }

        let current = (filetime_to_u64(idle), filetime_to_u64(kernel), filetime_to_u64(user));
        let previous_values = match (previous.idle, previous.kernel, previous.user) {
            (Some(idle), Some(kernel), Some(user)) => (idle, kernel, user),
            _ => {
                previous.idle = Some(current.0);
                previous.kernel = Some(current.1);
                previous.user = Some(current.2);
                return;
            }
        };

        let idle_delta = current.0.saturating_sub(previous_values.0);
        let kernel_delta = current.1.saturating_sub(previous_values.1);
        let user_delta = current.2.saturating_sub(previous_values.2);
        let total_delta = kernel_delta.saturating_add(user_delta);
        if total_delta > 0 {
            let busy_delta = total_delta.saturating_sub(idle_delta.min(total_delta));
            let usage_percent =
                ((busy_delta as f64 / total_delta as f64) * 100.0).round().min(100.0) as u8;
            processor.usage_percent = Some(usage_percent);

            if usage_percent >= CPU_ALERT_START_PERCENT {
                previous.high_usage_samples = previous.high_usage_samples.saturating_add(1);
            } else if usage_percent < CPU_ALERT_CLEAR_PERCENT {
                previous.high_usage_samples = 0;
                previous.alert = false;
            } else if !previous.alert {
                previous.high_usage_samples = 0;
            }

            if previous.high_usage_samples >= CPU_ALERT_REQUIRED_SAMPLES {
                previous.alert = true;
            }
            processor.cpu_alert = previous.alert;
        }

        previous.idle = Some(current.0);
        previous.kernel = Some(current.1);
        previous.user = Some(current.2);
    }

    fn filetime_to_u64(value: FILETIME) -> u64 {
        ((value.dwHighDateTime as u64) << 32) | value.dwLowDateTime as u64
    }

    fn memory_type_and_speed(target: &mut MemoryInfo, fresh: &MemoryInfo) {
        if target.memory_type.is_empty() || target.memory_type == "Mémoire vive" {
            target.memory_type = fresh.memory_type.clone();
        }
        if target.speed_mt_s.is_none() {
            target.speed_mt_s = fresh.speed_mt_s;
        }
        if target.nominal_speed_mt_s.is_none() {
            target.nominal_speed_mt_s = fresh.nominal_speed_mt_s;
        }
    }

    fn collect_memory() -> Option<MemoryInfo> {
        let mut status =
            MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        let success = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
        if !success {
            return None;
        }

        let (pagefile_used_bytes, pagefile_total_bytes) =
            collect_pagefile_usage().unwrap_or_default();
        Some(MemoryInfo {
            used_bytes: status.ullTotalPhys.saturating_sub(status.ullAvailPhys),
            total_bytes: status.ullTotalPhys,
            used_percent: status.dwMemoryLoad.min(100) as u8,
            pagefile_used_bytes,
            pagefile_total_bytes,
            ..Default::default()
        })
    }

    #[derive(Default)]
    struct PagefileTotals {
        used_pages: usize,
        total_pages: usize,
    }

    fn collect_pagefile_usage() -> Option<(u64, u64)> {
        let mut totals = PagefileTotals::default();
        let enumerated = unsafe {
            EnumPageFilesW(
                Some(pagefile_callback),
                &mut totals as *mut PagefileTotals as *mut c_void,
            )
        } != 0;
        if !enumerated || totals.total_pages == 0 {
            return None;
        }

        let page_size = system_page_size()?;
        Some((
            (totals.used_pages as u64).saturating_mul(page_size),
            (totals.total_pages as u64).saturating_mul(page_size),
        ))
    }

    unsafe extern "system" fn pagefile_callback(
        context: *mut c_void,
        information: *mut ENUM_PAGE_FILE_INFORMATION,
        _filename: *const u16,
    ) -> i32 {
        if context.is_null() || information.is_null() {
            return 0;
        }

        let totals = unsafe { &mut *(context as *mut PagefileTotals) };
        let information = unsafe { &*information };
        totals.used_pages = totals.used_pages.saturating_add(information.TotalInUse);
        totals.total_pages = totals.total_pages.saturating_add(information.TotalSize);
        1
    }

    fn system_page_size() -> Option<u64> {
        let mut performance = PERFORMANCE_INFORMATION {
            cb: size_of::<PERFORMANCE_INFORMATION>() as u32,
            ..Default::default()
        };
        let success = unsafe {
            GetPerformanceInfo(&mut performance, size_of::<PERFORMANCE_INFORMATION>() as u32)
        } != 0;
        (success && performance.PageSize > 0).then_some(performance.PageSize as u64)
    }

    fn collect_storage() -> StorageInfo {
        let Some(root) = system_root() else {
            return StorageInfo { media: "Stockage système".to_owned(), ..Default::default() };
        };

        let mut storage = StorageInfo {
            root: root.clone(),
            media: "Disque système".to_owned(),
            ..Default::default()
        };
        if unsafe { GetDriveTypeW(wide_null(&root).as_ptr()) } != DRIVE_FIXED {
            return storage;
        }

        if let Some(space) = query_free_space(&root) {
            storage.free_bytes = space.0;
            storage.total_bytes = space.1;
        }
        if let Some(disk_number) = query_disk_number(&root) {
            if let Some(details) = query_disk_details(disk_number) {
                storage.media = details.media;
                storage.model = details.model;
            }
        }
        storage
    }

    fn refresh_storage_space(root: &str) -> Option<StorageInfo> {
        let (free_bytes, total_bytes) = query_free_space(root)?;
        Some(StorageInfo { root: root.to_owned(), free_bytes, total_bytes, ..Default::default() })
    }

    fn system_root() -> Option<String> {
        let windows_directory = super::super::paths::windows_directory().ok()?;
        let text = windows_directory.to_string_lossy();
        let drive = text.get(..2)?;
        if drive.as_bytes().get(1).copied()? != b':' {
            return None;
        }
        Some(format!("{drive}\\"))
    }

    fn query_free_space(root: &str) -> Option<(u64, u64)> {
        let root = wide_null(root);
        let mut free_for_caller = 0u64;
        let mut total = 0u64;
        let mut free_total = 0u64;
        let success = unsafe {
            GetDiskFreeSpaceExW(root.as_ptr(), &mut free_for_caller, &mut total, &mut free_total)
        } != 0;
        success.then_some((free_for_caller, total))
    }

    fn query_disk_number(root: &str) -> Option<u32> {
        let volume_path = format!(r"\\.\{}", root.trim_end_matches('\\'));
        let handle = open_query_handle(&volume_path)?;
        let mut output = vec![0u64; 64];
        let mut returned = 0u32;
        let success = unsafe {
            DeviceIoControl(
                handle.0,
                IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
                null(),
                0,
                output.as_mut_ptr() as *mut c_void,
                (output.len() * size_of::<u64>()) as u32,
                &mut returned,
                null_mut(),
            )
        } != 0;
        if !success || returned < size_of::<VOLUME_DISK_EXTENTS>() as u32 {
            return None;
        }

        let extents = unsafe { read_unaligned(output.as_ptr() as *const VOLUME_DISK_EXTENTS) };
        (extents.NumberOfDiskExtents > 0).then_some(extents.Extents[0].DiskNumber)
    }

    #[derive(Default)]
    struct DiskDetails {
        media: String,
        model: String,
    }

    #[allow(non_upper_case_globals)]
    fn query_disk_details(disk_number: u32) -> Option<DiskDetails> {
        let path = format!(r"\\.\PhysicalDrive{disk_number}");
        let handle = open_query_handle(&path)?;

        let query = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        let mut descriptor_buffer = vec![0u64; 512];
        let descriptor_bytes = descriptor_buffer.len() * size_of::<u64>();
        let mut returned = 0u32;
        let descriptor_ok = unsafe {
            DeviceIoControl(
                handle.0,
                IOCTL_STORAGE_QUERY_PROPERTY,
                &query as *const _ as *const c_void,
                size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                descriptor_buffer.as_mut_ptr() as *mut c_void,
                descriptor_bytes as u32,
                &mut returned,
                null_mut(),
            )
        } != 0;
        if !descriptor_ok || returned < size_of::<STORAGE_DEVICE_DESCRIPTOR>() as u32 {
            return None;
        }

        let descriptor = unsafe {
            read_unaligned(descriptor_buffer.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR)
        };
        let descriptor_length = (returned as usize).min(descriptor_bytes);
        let descriptor_data = unsafe {
            std::slice::from_raw_parts(descriptor_buffer.as_ptr() as *const u8, descriptor_length)
        };
        let vendor = descriptor_string(descriptor_data, descriptor.VendorIdOffset);
        let product = descriptor_string(descriptor_data, descriptor.ProductIdOffset);
        let model = combine_descriptor_strings(vendor, product);

        let incurs_seek_penalty = query_seek_penalty(handle.0);
        let media = match descriptor.BusType {
            BusTypeNvme => "NVMe · SSD",
            BusTypeSata => match incurs_seek_penalty {
                Some(true) => "SATA · HDD",
                Some(false) => "SATA · SSD",
                None => "SATA",
            },
            BusTypeAta => match incurs_seek_penalty {
                Some(true) => "ATA · HDD",
                Some(false) => "ATA · SSD",
                None => "ATA",
            },
            BusTypeAtapi => "ATAPI",
            BusTypeUsb => match incurs_seek_penalty {
                Some(true) => "USB · HDD",
                Some(false) => "USB · SSD",
                None => "USB",
            },
            BusTypeVirtual => "Disque virtuel",
            BusTypeScsi => "SCSI",
            _ => match incurs_seek_penalty {
                Some(true) => "HDD",
                Some(false) => "SSD",
                None => "Disque",
            },
        }
        .to_owned();

        Some(DiskDetails { media, model })
    }

    fn query_seek_penalty(handle: HANDLE) -> Option<bool> {
        let seek_query = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceSeekPenaltyProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        let mut penalty = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
        let mut penalty_bytes = 0u32;
        let success = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_STORAGE_QUERY_PROPERTY,
                &seek_query as *const _ as *const c_void,
                size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                &mut penalty as *mut _ as *mut c_void,
                size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
                &mut penalty_bytes,
                null_mut(),
            )
        } != 0;
        (success && penalty_bytes >= size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32)
            .then_some(penalty.IncursSeekPenalty)
    }

    fn descriptor_string(data: &[u8], offset: u32) -> Option<String> {
        let start = offset as usize;
        if start == 0 || start >= data.len() {
            return None;
        }
        let end = data[start..]
            .iter()
            .position(|byte| *byte == 0)
            .map_or(data.len(), |position| start + position);
        let value = String::from_utf8_lossy(&data[start..end])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        (!value.is_empty()).then_some(value)
    }

    fn combine_descriptor_strings(vendor: Option<String>, product: Option<String>) -> String {
        match (vendor, product) {
            (Some(vendor), Some(product)) if !product.eq_ignore_ascii_case(&vendor) => {
                format!("{vendor} {product}")
            }
            (Some(vendor), _) => vendor,
            (_, Some(product)) => product,
            (None, None) => String::new(),
        }
    }

    fn collect_processor() -> ProcessorInfo {
        let (physical_cores, logical_processors) = query_processor_counts();
        let (current_mhz, max_mhz) = read_cpu_frequency(logical_processors);
        ProcessorInfo {
            name: read_cpu_name().unwrap_or_else(|| "Processeur".to_owned()),
            physical_cores,
            logical_processors,
            current_mhz,
            max_mhz,
            usage_percent: None,
            cpu_alert: false,
        }
    }

    fn query_processor_counts() -> (u32, u32) {
        let active_processors = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
        let mut byte_length = 0u32;
        let mut physical_cores = 0;
        let mut logical_from_masks = 0;
        if unsafe {
            GetLogicalProcessorInformationEx(RelationProcessorCore, null_mut(), &mut byte_length)
        } == 0
            && byte_length > 0
        {
            let word_count = (byte_length as usize).div_ceil(size_of::<u64>());
            let mut buffer = vec![0u64; word_count];
            let success = unsafe {
                GetLogicalProcessorInformationEx(
                    RelationProcessorCore,
                    buffer.as_mut_ptr() as *mut SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
                    &mut byte_length,
                )
            } != 0;
            if success {
                let records = unsafe {
                    std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), byte_length as usize)
                };
                (physical_cores, logical_from_masks) = parse_processor_core_records(records);
            }
        }

        let logical_processors =
            if active_processors > 0 { active_processors } else { logical_from_masks };
        (physical_cores, logical_processors)
    }

    fn parse_processor_core_records(records: &[u8]) -> (u32, u32) {
        let record_header_size =
            std::mem::offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);
        let relationship_offset = record_header_size;
        let group_count_offset =
            relationship_offset + std::mem::offset_of!(PROCESSOR_RELATIONSHIP, GroupCount);
        let group_mask_offset =
            relationship_offset + std::mem::offset_of!(PROCESSOR_RELATIONSHIP, GroupMask);
        let mut physical_cores = 0u32;
        let mut logical_processors = 0u32;
        let mut offset = 0usize;

        while offset + record_header_size <= records.len() {
            let record = unsafe { records.as_ptr().add(offset) };
            let relationship = unsafe { read_unaligned(record.cast::<i32>()) };
            let record_size =
                unsafe { read_unaligned(record.add(size_of::<u32>()).cast::<u32>()) } as usize;
            if record_size < record_header_size || record_size > records.len() - offset {
                break;
            }

            if relationship == RelationProcessorCore {
                if record_size < group_count_offset + size_of::<u16>() {
                    break;
                }
                let group_count = unsafe {
                    read_unaligned(record.add(group_count_offset).cast::<u16>()) as usize
                };
                let Some(mask_bytes) = group_count.checked_mul(size_of::<GROUP_AFFINITY>()) else {
                    break;
                };
                let Some(required_size) = group_mask_offset.checked_add(mask_bytes) else {
                    break;
                };
                if group_count == 0 || record_size < required_size {
                    break;
                }

                physical_cores += 1;
                for group_index in 0..group_count {
                    let mask_offset = group_mask_offset + group_index * size_of::<GROUP_AFFINITY>();
                    let affinity =
                        unsafe { read_unaligned(record.add(mask_offset).cast::<GROUP_AFFINITY>()) };
                    logical_processors += affinity.Mask.count_ones();
                }
            }

            offset += record_size;
        }

        (physical_cores, logical_processors)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn processor_core_record(mask: usize) -> Vec<u8> {
            let header_size =
                std::mem::offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);
            let group_count_offset =
                header_size + std::mem::offset_of!(PROCESSOR_RELATIONSHIP, GroupCount);
            let group_mask_offset =
                header_size + std::mem::offset_of!(PROCESSOR_RELATIONSHIP, GroupMask);
            let record_size = group_mask_offset + size_of::<GROUP_AFFINITY>();
            let mut record = vec![0u8; record_size];

            record[..size_of::<i32>()].copy_from_slice(&RelationProcessorCore.to_ne_bytes());
            record[size_of::<u32>()..size_of::<u32>() * 2]
                .copy_from_slice(&(record_size as u32).to_ne_bytes());
            record[group_count_offset..group_count_offset + size_of::<u16>()]
                .copy_from_slice(&1u16.to_ne_bytes());
            record[group_mask_offset..group_mask_offset + size_of::<usize>()]
                .copy_from_slice(&mask.to_ne_bytes());
            record
        }

        #[test]
        fn counts_four_cores_and_eight_threads_from_variable_size_records() {
            let mut records = Vec::new();
            for _ in 0..4 {
                records.extend(processor_core_record(0b11));
            }

            assert_eq!(parse_processor_core_records(&records), (4, 8));
        }

        #[test]
        fn ignores_a_truncated_core_record() {
            let mut record = processor_core_record(0b11);
            record.pop();

            assert_eq!(parse_processor_core_records(&record), (0, 0));
        }
    }

    fn read_cpu_name() -> Option<String> {
        let subkey = wide_null(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");
        let value = wide_null("ProcessorNameString");
        let mut byte_length = 0u32;
        let first = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                null_mut(),
                &mut byte_length,
            )
        };
        if first != 0 || byte_length == 0 {
            return None;
        }

        let mut buffer = vec![0u16; (byte_length as usize / 2).saturating_add(1)];
        let mut bytes_written = (buffer.len() * 2) as u32;
        let result = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                buffer.as_mut_ptr() as *mut c_void,
                &mut bytes_written,
            )
        };
        if result != 0 {
            return None;
        }

        let length = (bytes_written as usize / 2).min(buffer.len());
        let name = String::from_utf16_lossy(&buffer[..length]).trim_matches('\0').trim().to_owned();
        (!name.is_empty()).then(|| clean_cpu_name(&name))
    }

    fn clean_cpu_name(name: &str) -> String {
        let mut cleaned = name.replace("(R)", "").replace("(TM)", "");
        cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some(rest) = cleaned.strip_prefix("Intel Processor ") {
            cleaned = format!("Intel {rest}");
        }
        cleaned
    }

    fn read_cpu_frequency(logical_processors: u32) -> (Option<u32>, Option<u32>) {
        let count = logical_processors.max(1) as usize;
        let mut values = vec![PROCESSOR_POWER_INFORMATION::default(); count];
        let status = unsafe {
            CallNtPowerInformation(
                ProcessorInformation,
                null(),
                0,
                values.as_mut_ptr() as *mut c_void,
                (values.len() * size_of::<PROCESSOR_POWER_INFORMATION>()) as u32,
            )
        };
        if status != 0 {
            return (None, None);
        }

        let current = average_frequency(values.iter().map(|value| value.CurrentMhz));
        let maximum = average_frequency(values.iter().map(|value| value.MaxMhz));
        (current, maximum)
    }

    fn average_frequency(values: impl Iterator<Item = u32>) -> Option<u32> {
        let values = values.filter(|value| *value > 0).collect::<Vec<_>>();
        if values.is_empty() {
            return None;
        }
        Some((values.iter().map(|value| *value as u64).sum::<u64>() / values.len() as u64) as u32)
    }

    fn read_smbios_memory_info() -> (Option<String>, Option<u32>, Option<u32>) {
        let size = unsafe { GetSystemFirmwareTable(RSMB, 0, null_mut(), 0) } as usize;
        if size < 8 || size > MAX_DEVICE_QUERY_BYTES {
            return (None, None, None);
        }

        let mut data = vec![0u8; size];
        let written =
            unsafe { GetSystemFirmwareTable(RSMB, 0, data.as_mut_ptr(), data.len() as u32) }
                as usize;
        if written < 8 || written > data.len() {
            return (None, None, None);
        }

        let table_length = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as usize;
        let start = 8usize;
        let end = start.saturating_add(table_length).min(written);
        let mut offset = start;
        let mut memory_type = None;
        let mut configured_speeds = Vec::new();
        let mut nominal_speeds = Vec::new();
        let mut populated_devices = 0usize;

        while offset + 4 <= end {
            let structure_type = data[offset];
            let structure_length = data[offset + 1] as usize;
            if structure_length < 4 || offset + structure_length > end {
                break;
            }

            if structure_type == 17 {
                if structure_length < 14
                    || u16::from_le_bytes([data[offset + 12], data[offset + 13]]) == 0
                {
                    let mut next = offset + structure_length;
                    while next + 1 < end {
                        if data[next] == 0 && data[next + 1] == 0 {
                            next += 2;
                            break;
                        }
                        next += 1;
                    }
                    offset = next;
                    continue;
                }
                populated_devices += 1;
                if memory_type.is_none() && structure_length > 18 {
                    memory_type = memory_type_label(data[offset + 18]);
                }

                let nominal = if structure_length >= 23 {
                    let speed = u16::from_le_bytes([data[offset + 21], data[offset + 22]]);
                    if speed == u16::MAX && structure_length >= 88 {
                        let extended = u32::from_le_bytes([
                            data[offset + 84],
                            data[offset + 85],
                            data[offset + 86],
                            data[offset + 87],
                        ]);
                        (extended > 0).then_some(extended)
                    } else if speed > 0 && speed < u16::MAX {
                        Some(speed as u32)
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(speed) = nominal {
                    nominal_speeds.push(speed);
                }

                let configured = if structure_length >= 34 {
                    let speed = u16::from_le_bytes([data[offset + 32], data[offset + 33]]);
                    if speed == u16::MAX && structure_length >= 92 {
                        let extended = u32::from_le_bytes([
                            data[offset + 88],
                            data[offset + 89],
                            data[offset + 90],
                            data[offset + 91],
                        ]);
                        (extended > 0).then_some(extended)
                    } else if speed > 0 && speed < u16::MAX {
                        Some(speed as u32)
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(speed) = configured.or(nominal) {
                    configured_speeds.push(speed);
                }
            }

            let mut next = offset + structure_length;
            while next + 1 < end {
                if data[next] == 0 && data[next + 1] == 0 {
                    next += 2;
                    break;
                }
                next += 1;
            }
            offset = next;
        }

        let configured_speed = configured_speeds.into_iter().min();
        let nominal_speed = (populated_devices > 0 && nominal_speeds.len() == populated_devices)
            .then(|| nominal_speeds.into_iter().min())
            .flatten();

        (memory_type, configured_speed, nominal_speed)
    }

    fn memory_type_label(value: u8) -> Option<String> {
        let label = match value {
            20 => "DDR",
            21 => "DDR2",
            22 => "DDR2 FB-DIMM",
            24 => "DDR3",
            26 => "DDR4",
            30 => "LPDDR4",
            34 => "DDR5",
            35 => "LPDDR5",
            _ => return None,
        };
        Some(label.to_owned())
    }

    fn open_query_handle(path: &str) -> Option<OwnedHandle> {
        let path = wide_null(path);
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle == null_mut() {
            None
        } else {
            Some(OwnedHandle(handle))
        }
    }

    fn wide_null(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct OwnedHandle(HANDLE);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if self.0 != null_mut() && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }
}

#[cfg(windows)]
pub use platform::spawn_collector;

#[cfg(not(windows))]
pub fn spawn_collector() -> Receiver<HardwareSnapshot> {
    let (_sender, receiver) = std::sync::mpsc::channel();
    receiver
}
