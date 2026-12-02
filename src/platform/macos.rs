use std::{collections::HashMap, process::Command, sync::Mutex};
use sysinfo::{DiskExt, System, SystemExt};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageDevice {
    pub name: String,
    pub total_space: u64,
    pub available_space: u64,
    pub mount_point: String,
    pub ejectable: bool,
    pub vendor_info: Option<String>,
}

/// Detects storage devices (local and mounted) on macOS using the sysinfo crate.
/// For each disk, we additionally run "diskutil info <mount_point>" and attempt to extract:
/// - File System Personality (FS type)
/// - Device / Media Name (Manufacturer)
/// - Protocol
pub fn detect_storage_devices() -> Vec<StorageDevice> {
    let mut sys = System::new();
    sys.refresh_disks_list();
    sys.refresh_disks();

    sys.disks()
        .iter()
        .map(|disk| {
            let mount_str = disk.mount_point().to_string_lossy().to_string();
            // Consider device ejectable if mount point starts with "/Volumes/"
            let ejectable = ["/Volumes/", "/media/", "/run/media/"].iter().any(|p| mount_str.starts_with(p));

            let vendor_info = vendor_info_cached(&mount_str);

            StorageDevice {
                name: disk.name().to_string_lossy().to_string(),
                total_space: disk.total_space(),
                available_space: disk.available_space(),
                mount_point: mount_str,
                ejectable,
                vendor_info,
            }
        })
        .collect()
}

/// Ejects a storage device on macOS by invoking "diskutil eject <mount_point>".
/// Returns Ok(()) if the command succeeds; otherwise returns an error.
pub fn eject_device(device: &StorageDevice) -> Result<(), Box<dyn std::error::Error>> {
    use std::process::Command;
    let output = if cfg!(target_os = "macos") {
        Command::new("diskutil").arg("eject").arg(&device.mount_point).output()?
    } else {
        Command::new("umount").arg(&device.mount_point).output()?
    };
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "diskutil error: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into())
    }
}

/// `diskutil info` costs a process spawn per disk and its answer does not change while
/// a disk stays mounted, so ask once per mount point. Only macOS has `diskutil`.
fn vendor_info_cached(mount: &str) -> Option<String> {
    static CACHE: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);
    let mut guard = CACHE.lock().ok()?;
    guard
        .get_or_insert_with(HashMap::new)
        .entry(mount.to_string())
        .or_insert_with(|| if cfg!(target_os = "macos") { read_vendor_info(mount) } else { None })
        .clone()
}

fn read_vendor_info(mount: &str) -> Option<String> {
    let output = Command::new("diskutil").arg("info").arg(mount).output().ok()?;
    let info_str = String::from_utf8_lossy(&output.stdout);
    let (mut media, mut protocol, mut fs_type) = (None, None, None);
    for line in info_str.lines() {
        let value = line.split(':').nth(1).map(|s| s.trim().to_string());
        if line.contains("Device / Media Name:") {
            media = value;
        } else if line.contains("Protocol:") {
            protocol = value;
        } else if line.contains("File System Personality:") {
            fs_type = value;
        }
    }
    let mut parts = Vec::new();
    if let Some(v) = fs_type { parts.push(format!("FS: {}", v)); }
    if let Some(v) = media { parts.push(format!("Manufacturer: {}", v)); }
    if let Some(v) = protocol { parts.push(format!("Protocol: {}", v)); }
    if parts.is_empty() { None } else { Some(parts.join(", ")) }
}
