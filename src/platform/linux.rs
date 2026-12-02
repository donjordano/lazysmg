use std::{collections::HashSet, process::Command};
use sysinfo::Disks;
use super::StorageDevice;

/// Filesystems that are not storage the user can manage.
const PSEUDO_FS: &[&str] = &[
    "tmpfs", "devtmpfs", "ramfs", "squashfs", "overlay", "proc", "sysfs", "cgroup", "cgroup2",
    "efivarfs", "fusectl", "debugfs", "tracefs", "securityfs", "configfs", "bpf", "pstore",
    "autofs", "mqueue", "hugetlbfs", "binfmt_misc", "devpts", "nsfs", "fuse.portal",
    "fuse.gvfsd-fuse",
];

/// Mounts that exist for the system or for packaging, not for the user.
const HIDDEN_MOUNT_PREFIXES: &[&str] = &["/snap", "/var/lib/docker", "/var/lib/flatpak", "/run/user"];

fn is_real_mount(fs: &str, mount: &str, total: u64) -> bool {
    total > 0
        && !PSEUDO_FS.contains(&fs)
        && !HIDDEN_MOUNT_PREFIXES.iter().any(|p| mount.starts_with(p))
}

/// Removable drives are mounted by the desktop under /media or /run/media.
fn is_ejectable(removable: bool, mount: &str) -> bool {
    removable || mount.starts_with("/media/") || mount.starts_with("/run/media/")
}

/// Lists mounted drives. Pseudo filesystems are left out, and a drive mounted
/// several times (btrfs subvolumes, bind mounts) shows once, at its shortest mount.
pub fn detect_storage_devices() -> Vec<StorageDevice> {
    let Ok(disks) = Disks::new_with_refreshed_list() else {
        return Vec::new();
    };

    let mut devices: Vec<StorageDevice> = disks
        .iter()
        .filter_map(|disk| {
            let fs = disk.file_system().to_string_lossy().into_owned();
            let mount = disk.mount_point().to_string_lossy().into_owned();
            if !is_real_mount(&fs, &mount, disk.total_space()) {
                return None;
            }
            let removable = disk.is_removable();
            let mut info = vec![format!("FS: {}", fs), format!("Type: {}", disk.kind())];
            if removable {
                info.push("Removable".to_string());
            }
            Some(StorageDevice {
                name: disk.name().to_string_lossy().into_owned(),
                total_space: disk.total_space(),
                available_space: disk.available_space(),
                ejectable: is_ejectable(removable, &mount),
                mount_point: mount,
                vendor_info: Some(info.join(", ")),
            })
        })
        .collect();

    devices.sort_by(|a, b| a.mount_point.len().cmp(&b.mount_point.len()).then(a.mount_point.cmp(&b.mount_point)));
    let mut seen = HashSet::new();
    devices.retain(|d| seen.insert(d.name.clone()));
    devices
}

/// Unmounts a drive. `udisksctl` works without root for removable drives; plain
/// `umount` is the fallback when udisks is not installed.
pub fn eject_device(device: &StorageDevice) -> Result<(), Box<dyn std::error::Error>> {
    let output = match Command::new("udisksctl").args(["unmount", "-b", &device.name]).output() {
        Ok(output) => output,
        Err(_) => Command::new("umount").arg(&device.mount_point).output()?,
    };
    if output.status.success() {
        Ok(())
    } else {
        Err(format!("unmount failed: {}", String::from_utf8_lossy(&output.stderr).trim()).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pseudo_and_packaging_mounts_are_hidden() {
        assert!(is_real_mount("ext4", "/", 100));
        assert!(is_real_mount("btrfs", "/home", 100));
        assert!(!is_real_mount("tmpfs", "/tmp", 100));
        assert!(!is_real_mount("squashfs", "/snap/core/1", 100));
        assert!(!is_real_mount("ext4", "/var/lib/docker/x", 100));
        assert!(!is_real_mount("ext4", "/mnt/empty", 0));
    }

    #[test]
    fn ejectable_means_removable_or_desktop_mounted() {
        assert!(is_ejectable(true, "/mnt/usb"));
        assert!(is_ejectable(false, "/run/media/me/STICK"));
        assert!(!is_ejectable(false, "/home"));
    }
}
