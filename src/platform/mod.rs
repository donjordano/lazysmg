#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
pub mod junk_scanner;

#[cfg(target_os = "linux")]
pub use linux::{detect_storage_devices, eject_device};
#[cfg(target_os = "macos")]
pub use macos::{detect_storage_devices, eject_device};

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("lazysmg supports macOS and Linux only");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageDevice {
    pub name: String,
    pub total_space: u64,
    pub available_space: u64,
    pub mount_point: String,
    pub ejectable: bool,
    pub vendor_info: Option<String>,
}

/// True for the drive that holds the user's files. That one gets a junk scan
/// (caches, logs, trash) instead of a scan of every file.
pub fn is_system_storage(device: &StorageDevice) -> bool {
    if device.ejectable {
        return false;
    }
    // macOS splits the system across several volumes, so every internal one counts.
    if cfg!(target_os = "macos") {
        return true;
    }
    std::env::var_os("HOME")
        .is_some_and(|home| std::path::Path::new(&home).starts_with(&device.mount_point))
}
