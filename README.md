# Lazy Storage Manager

Lazy Storage Manager is a modular terminal-based application written in Rust for managing HDD/SSD storage. It runs on macOS and Linux. Windows is not supported.

The application features an interactive TUI built with [ratatui](https://crates.io/crates/ratatui) and [crossterm](https://crates.io/crates/crossterm). It provides key functionalities including:

- **Device management:**
  Displaying a list of storage devices and their details (e.g. name, mount point, total/free space, and vendor info). Devices that are ejectable (external drives) are marked with an eject icon.

- **File Listing & Scanning:**
  On startup, the application shows a quick (non‑recursive) directory listing of the selected device. The user can trigger a full deep scan of the storage device (using Shift‑S) which recursively scans all files, reports progress via a gauge, and then displays the files sorted by descending size.

- **File Operations:**
  Basic file operations (copy, move, delete) are supported through confirmation dialogs and are triggered via dedicated keys when the file list is focused.

- **Junk Scanning (Optional):**
  A separate module (`junk_scanner.rs`) is provided for scanning common junk directories (configurable by OS) to help identify unused or orphaned files. This feature leverages configuration files (e.g. TOML) to list known junk paths.

- **Help & Keyboard Shortcuts:**
  A detailed help overlay is available (triggered by the “?” key) to guide users with all available shortcuts and commands.

---
## Screenshots
- **Main Interface:**
  ![Main Interface](screenshots/main-interface.png)

- **Scan Progress:**
  ![Scan Progress](screenshots/scan-progress.png)

- **Help Overlay:**
  ![Help Overlay](screenshots/help-overlay.png)

- **Confirmation Overlay:**
  ![Scan Progress](screenshots/confirm-overlay.png)
---

## Project Structure

The project is organized into the following modules:

- **`main.rs`**
  Initializes the application, sets up terminal I/O, spawns background tasks for device detection and file listing, and maintains the main UI/event loop. It uses `tokio` for asynchronous tasks and spawns long‑running file system scans using `spawn_blocking` to keep the UI responsive.

- **`ui.rs`**
  Contains all the TUI-related code. It is responsible for drawing the panels including the device list, device details/usage gauge (left panel), file and folder listings, and the scan progress gauge (right panel). The UI also supports help overlays and popup dialogs for confirmation.

- **`event_handler.rs`**
  Manages all key and event handling. It processes navigation keys (j/k, arrow keys), panel focus switches (Ctrl‑l/Ctrl‑h), refresh commands, ejection confirmations, file operation commands, and triggers both quick (non‑recursive) directory listings and full recursive scans.

- **`scanner.rs`**
  Implements the file system scanning logic. It provides two main functions:
  - `list_directory`: A quick, non‑recursive listing of the selected device’s root.
  - `run_scan`: A full or junk scan that runs in the background, reports progress through atomic counters, can be cancelled, and returns a list of files sorted by size.

- **`junk_scanner.rs`**
  Loads the list of known “junk” directories for the current OS from `junk_paths.toml` (embedded in the binary, so edit it and rebuild). The scan itself lives in `scanner.rs`.

- **`platform/mod.rs`**
  Defines `StorageDevice` and picks the platform code at compile time. Also decides which drive is the "system" drive that gets a junk scan.

- **`platform/macos.rs`**
  Detects devices with the `sysinfo` crate, reads extra details (file system, manufacturer, protocol) from `diskutil`, and ejects with `diskutil eject`.

- **`platform/linux.rs`**
  Detects devices with the `sysinfo` crate. It hides pseudo filesystems (tmpfs, squashfs, overlay and so on) and Snap/Docker/Flatpak mounts, and shows a drive that is mounted more than once (for example btrfs subvolumes) only once. Drives that are removable, or mounted under `/media` or `/run/media`, can be ejected. Ejecting unmounts the drive with `udisksctl`, or with `umount` if `udisksctl` is not installed.

- **Configuration Files**
  A configuration file (e.g., `junk_paths.toml`) is used by the junk scanner to define directories that are considered “junk” on each operating system. This file makes the tool customizable without changing code.

---

## Features

- **Modular Design:**
  Code is organized into separate modules for UI, event handling, scanning, and platform-specific implementations.

- **Responsive TUI:**
  The terminal-based interface remains responsive during long file scans by running heavy I/O operations in background tasks.

- **File System Scanning:**
  - Quick listing: Shows immediate (non‑recursive) files and folders.
  - Full scan: Recursively scans the entire device, tracking progress with a gauge and displaying results sorted by file size.

- **Device and File Operations:**
  Supports device refresh, ejection, as well as file-level operations (copy, move, delete) with confirmations. Delete works on files only, never on folders, and copy and move refuse to overwrite an existing file.

- **Junk File Detection:**
  Pressing `S` on the system drive scans known junk locations (caches, logs, trash) instead of the whole drive, and groups the files by folder. Press `Tab` to switch between the folder view and the file view.

- **Help Overlay and Keyboard Shortcuts:**
  Provides an in‑app help screen that lists all available keyboard commands.

---

## Build Instructions

### Prerequisites

- **Rust:** Ensure you have the latest stable Rust toolchain installed. You can install it with [rustup](https://rustup.rs/).
- **Cargo:** The Rust build tool (included with rustup).

### Building

1. **Clone the repository:**
   ```bash
   git clone https://github.com/donjordano/lazysmg.git
   cd lazysmg
   ```

2. **Clean and build the project:**
   ```bash
   cargo clean
   cargo build --release
   ```

3. **Run the application:**
   ```bash
   cargo run --release
   ```

   Alternatively, you can run in debug mode (slower but with more error information):
   ```bash
   cargo run
   ```

### Platform notes

- **macOS:** uses `diskutil` for device details and for ejecting. It is part of macOS.
- **Linux:** ejecting a drive needs `udisksctl` (part of udisks2) to work without root. Without it, the app falls back to `umount`, which usually needs root. Deleting files in system locations such as `/var/log` needs the right permissions.
- To change the junk scanning paths, edit `src/platform/junk_paths.toml` and rebuild. It has one section per OS.

---

## Usage

### Keyboard Shortcuts

- **General:**
  - `q` – Quit the application.
  - `?` – Toggle the help overlay.

- **Navigation:**
  - `j` / `k` – Move up/down in the device list (left panel) or file listing (right panel).
  - `Ctrl-l` / `Ctrl-h` – Switch focus between left and right panels.

- **Device Operations:**
  - `r` – Refresh the device list.
  - `e` – Eject the selected device (if ejectable).

- **File Listing and Scanning:**
  - `s` – Quick scan: update the non‑recursive file listing.
  - `S` (Shift + s) – Scan the selected device. An external drive gets a full scan. The system drive gets a junk scan.
    Progress shows in the bottom right gauge and, when it finishes, the file listing (top right) shows files sorted by size, largest first.
  - `c` – Cancel a running scan.
  - `Tab` – After a junk scan, switch between the folder view and the file view.

- **File Operations (when the right panel is focused):**
  - `d` – Delete a file (with confirmation). Folders cannot be deleted.
  - `c` – Copy a file (with confirmation).
  - `m` – Move a file (with confirmation).

  Copy and move currently write to `<mount point>/copied_<name>` or `<mount point>/moved_<name>`. They stop with an error if that file already exists.

### Workflow

1. **Start the Application:**
   On launch, the app detects storage devices and displays a quick non‑recursive listing of the selected device’s files in the right panel.

2. **Switching Devices:**
   Use the left panel (j/k) to select a device. The quick listing updates automatically.

3. **Full Scan:**
   Press `S` (uppercase S) to scan. The bottom right panel shows a gauge with scan progress, and `c` cancels the scan. When it completes, the file listing in the top right panel updates with the results sorted by file size.

4. **File Operations:**
   With the file list in focus, use keys such as `d`, `c`, or `m` to delete, copy, or move files, respectively. Confirm the operation when prompted.

5. **Help and Exit:**
   Press `?` to display the help overlay, and `q` to exit the application.

---

## Contributing

Contributions are welcome! Feel free to open issues or pull requests with suggestions, bug fixes, or new features. For major changes, please open an issue first to discuss your proposal.

---

## License

Distributed under the MIT License. See [LICENSE](LICENSE) for more information.