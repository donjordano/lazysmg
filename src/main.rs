mod ui;
mod event_handler;
mod platform;
mod scanner;

use std::{
    error::Error,
    sync::mpsc,
};
use crossterm::{
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};
use ui::draw_app;
use event_handler::process_event;
use platform::{detect_storage_devices, StorageDevice};
use std::sync::{Arc, atomic::Ordering};
use scanner::{FileEntry, ListingMsg, ScanComplete, ScanShared, spawn_listing};

/// Which panel is focused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelFocus {
    Left,
    Right,
}

/// Application mode. We keep only Normal (with a possible scanning flag).
#[derive(Debug, Clone)]
pub enum AppMode {
    Normal,
    ConfirmEject(usize),
    Ejected(String),
    Scanning { device_index: usize, spinner_index: usize },
    FullScan { device_index: usize, spinner_index: usize },
    ConfirmFileOp { 
        op_type: FileOperation,
        source_path: String, // fixed when the prompt opens, so the list changing cannot retarget it
        target_path: Option<String> // For copy/move operations
    },
}

#[derive(Debug, Clone)]
pub enum FileOperation {
    Copy,
    Move,
    Delete,
}

/// Different scanning modes for the application
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanMode {
    /// Regular full scan of a device (external or ejectable)
    FullScan,
    /// Junk scan mode (system storage only)
    JunkScan,
}

/// Summary of a folder containing junk files
#[derive(Debug, Clone)]
pub struct FolderSummary {
    pub path: String,
    pub total_size: u64,
    pub file_count: usize,
}

/// Tracks progress during a full storage scan
#[derive(Debug, Clone)]
pub struct ScanProgress {
    pub total_bytes: u64,         // Total size of the storage device
    pub scanned_bytes: u64,       // Total bytes scanned so far
    pub files_processed: u64,     // Number of files processed
    pub in_progress: bool,        // Whether a full scan is in progress
    pub current_file: Option<String>, // Currently being processed file
}

/// Rows the file and folder tables show at once; scrolling logic must match.
pub const VISIBLE_ROWS: usize = 20;

/// Main application state.
#[derive(Debug)]
pub struct App {
    pub devices: Vec<StorageDevice>,
    pub selected: usize,
    pub file_entries: Option<Vec<FileEntry>>, // current directory listing for the selected device
    pub scanning: bool,                        // whether a directory listing is in progress
    pub focus: PanelFocus,
    pub full_scan_results: Option<Arc<Vec<FileEntry>>>, // results from a full device scan
    pub scan: Option<Arc<ScanShared>>,              // the running full/junk scan, if any
    pub scan_progress: ScanProgress,               // tracks progress during full scan
    pub selected_file_index: usize,                // currently selected file in the list
    pub clipboard: Option<(String, FileOperation)>, // stores path and operation type for copy/move
    pub file_list_offset: usize,                   // scrolling offset for file list
    pub device_results: std::collections::HashMap<String, Arc<Vec<FileEntry>>>, // results per device, keyed by mount point
    pub show_help: bool,                          // whether to show the help overlay
    pub scan_mode: ScanMode,                      // current scan mode
    pub folder_summaries: Option<Vec<FolderSummary>>, // folder summaries for junk scan
    pub selected_folder_index: usize,             // selected folder in junk scan view
    pub folder_view_mode: bool,                   // whether we're viewing folders or files
}

impl App {
    pub fn new(devices: Vec<StorageDevice>) -> App {
        App {
            devices,
            selected: 0,
            file_entries: None,
            scanning: false,
            focus: PanelFocus::Left,
            full_scan_results: None,
            scan: None,
            scan_progress: ScanProgress {
                total_bytes: 0,
                scanned_bytes: 0,
                files_processed: 0,
                in_progress: false,
                current_file: None,
            },
            selected_file_index: 0,
            clipboard: None,
            file_list_offset: 0,
            device_results: std::collections::HashMap::new(),
            show_help: false,
            scan_mode: ScanMode::FullScan,
            folder_summaries: None,
            selected_folder_index: 0,
            folder_view_mode: false,
        }
    }

    pub fn next(&mut self) {
        if !self.devices.is_empty() {
            self.selected = (self.selected + 1) % self.devices.len();
        }
    }

    pub fn previous(&mut self) {
        if !self.devices.is_empty() {
            if self.selected == 0 {
                self.selected = self.devices.len() - 1;
            } else {
                self.selected -= 1;
            }
        }
    }

    pub fn refresh(&mut self) {
        self.devices = detect_storage_devices();
        if self.devices.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.devices.len() {
            self.selected = self.devices.len() - 1;
        }
    }
    
    pub fn next_file(&mut self) {
        let max_index = if let Some(ref entries) = self.full_scan_results {
            entries.len().saturating_sub(1)
        } else if let Some(ref entries) = self.file_entries {
            entries.len().saturating_sub(1)
        } else {
            0
        };
        
        if max_index > 0 && self.selected_file_index < max_index {
            self.selected_file_index += 1;
            
            if self.selected_file_index >= self.file_list_offset + VISIBLE_ROWS {
                self.file_list_offset = self.selected_file_index + 1 - VISIBLE_ROWS;
            }
        }
    }
    
    pub fn previous_file(&mut self) {
        if self.selected_file_index > 0 {
            self.selected_file_index -= 1;
            
            // Adjust scroll offset if needed (maintain visibility)
            if self.selected_file_index < self.file_list_offset {
                self.file_list_offset = self.selected_file_index;
            }
        }
    }
    
    pub fn get_selected_file_entry(&self) -> Option<&FileEntry> {
        if let Some(ref entries) = self.full_scan_results {
            if self.selected_file_index < entries.len() {
                return Some(&entries[self.selected_file_index]);
            }
        } else if let Some(ref entries) = self.file_entries {
            if self.selected_file_index < entries.len() {
                return Some(&entries[self.selected_file_index]);
            }
        }
        None
    }
}

/// Performs file operations
pub fn perform_file_operation(
    op_type: &FileOperation, 
    source_path: &str, 
    target_path: Option<&str>
) -> Result<String, Box<dyn std::error::Error>> {
    use std::fs;
    use std::path::Path;
    
    match op_type {
        FileOperation::Copy => {
            if let Some(target) = target_path {
                let source_path = Path::new(source_path);
                let target_path = Path::new(target);
                
                if target_path.exists() {
                    return Err(format!("Target already exists: {}", target_path.display()).into());
                }
                if let Some(parent) = target_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                
                // Perform the copy
                fs::copy(source_path, target_path)?;
                Ok(format!("Copied {} to {}", source_path.display(), target_path.display()))
            } else {
                Err("Target path not provided for copy operation".into())
            }
        },
        FileOperation::Move => {
            if let Some(target) = target_path {
                let source_path = Path::new(source_path);
                let target_path = Path::new(target);
                
                if target_path.exists() {
                    return Err(format!("Target already exists: {}", target_path.display()).into());
                }
                if let Some(parent) = target_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                
                // Perform the move
                fs::rename(source_path, target_path)?;
                Ok(format!("Moved {} to {}", source_path.display(), target_path.display()))
            } else {
                Err("Target path not provided for move operation".into())
            }
        },
        FileOperation::Delete => {
            let path = Path::new(source_path);
            // symlink_metadata: a symlink to a directory is removed as a link, never followed.
            if fs::symlink_metadata(path)?.is_dir() {
                return Err(format!("Refusing to delete a directory: {}", path.display()).into());
            }
            fs::remove_file(path)?;
            Ok(format!("Deleted file: {}", path.display()))
        },
    }
}

fn restore_terminal() {
    let _ = disable_raw_mode();
    let _ = execute!(std::io::stdout(), LeaveAlternateScreen);
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    enable_raw_mode()?;
    let mut stdout = std::io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    // A panic must not leave the shell in raw mode on the alternate screen.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        default_hook(info);
    }));

    let result = run(&mut terminal).await;
    restore_terminal();
    let _ = terminal.show_cursor();
    result
}

async fn run(terminal: &mut Terminal<CrosstermBackend<std::io::Stdout>>) -> Result<(), Box<dyn Error>> {

    // Create an mpsc channel for device updates.
    let (device_tx, device_rx) = mpsc::channel();
    event_handler::start_device_listener(device_tx);

    // Directory listings (tagged with their mount) and finished full/junk scans.
    let (scan_tx, mut scan_rx) = tokio::sync::mpsc::channel::<ListingMsg>(8);
    let (progress_tx, mut progress_rx) = tokio::sync::mpsc::channel::<ScanComplete>(1);

    let devices = detect_storage_devices();
    let mut app = App::new(devices);
    let mut mode = AppMode::Normal;
    let spinner_chars = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

    // When the app starts, if there is at least one device, trigger a directory listing for it.
    let mut last_selected = app.selected;
    if let Some(dev) = app.devices.get(app.selected) {
        spawn_listing(scan_tx.clone(), dev.mount_point.clone(), false);
        app.scanning = true;
        mode = AppMode::Scanning { device_index: app.selected, spinner_index: 0 };
    }

    loop {
        // Update device list from listener.
        if let Ok(new_devices) = device_rx.try_recv() {
            let prev_selected = app.devices.get(app.selected).map(|d| d.mount_point.clone());
            app.devices = new_devices;

            if app.devices.is_empty() {
                app.selected = 0;
                app.file_entries = None;
                app.full_scan_results = None;
            } else if let Some(prev_mount) = prev_selected {
                if let Some(index) = app.devices.iter().position(|dev| dev.mount_point == prev_mount) {
                    app.selected = index;
                } else {
                    // Previous device is gone: select the first one and list it.
                    app.selected = 0;
                    app.file_entries = None;
                    app.full_scan_results = None;
                    mode = AppMode::Scanning { device_index: app.selected, spinner_index: 0 };
                    last_selected = app.selected;
                    spawn_listing(scan_tx.clone(), app.devices[0].mount_point.clone(), false);
                    app.scanning = true;
                }
            } else if app.selected >= app.devices.len() {
                app.selected = app.devices.len() - 1;
                app.file_entries = None;
                app.full_scan_results = None;
            }
        }

        // When in Normal mode, check if the selection changed.
        if let AppMode::Normal = mode {
            if !app.devices.is_empty() && app.selected != last_selected {
                app.selected_file_index = 0;
                app.file_list_offset = 0;
                app.full_scan_results = None;

                if let Some(entries) = app.device_results.get(&app.devices[app.selected].mount_point) {
                    // Reuse the full scan we already have for this device.
                    app.full_scan_results = Some(Arc::clone(entries));
                } else {
                    app.scanning = true;
                    app.file_entries = None;
                    spawn_listing(scan_tx.clone(), app.devices[app.selected].mount_point.clone(), false);
                    mode = AppMode::Scanning { device_index: app.selected, spinner_index: 0 };
                }
                last_selected = app.selected;
            }
        }

        if let AppMode::Scanning { ref mut spinner_index, .. } | AppMode::FullScan { ref mut spinner_index, .. } = mode {
            *spinner_index = (*spinner_index + 1) % spinner_chars.len();
        }

        // Directory listings. A result for a device that is no longer selected is dropped.
        while let Ok((mount, result)) = scan_rx.try_recv() {
            if app.devices.get(app.selected).map(|d| d.mount_point.as_str()) != Some(mount.as_str()) {
                continue;
            }
            app.scanning = false;
            match result {
                Ok(entries) => {
                    app.file_entries = Some(entries);
                    if let AppMode::Scanning { .. } = mode {
                        mode = AppMode::Normal;
                    }
                }
                Err(e) => {
                    if let AppMode::Scanning { .. } = mode {
                        mode = AppMode::Ejected(format!("Scan failed: {}", e));
                    }
                }
            }
        }

        // Progress of a running full/junk scan is read from counters the scan updates.
        if let Some(scan) = &app.scan {
            app.scan_progress.scanned_bytes = scan.bytes.load(Ordering::Relaxed);
            app.scan_progress.files_processed = scan.files.load(Ordering::Relaxed);
            app.scan_progress.current_file = scan.current.lock().ok().and_then(|c| c.clone());
        }

        while let Ok(done) = progress_rx.try_recv() {
            // A scan that was cancelled or replaced has no matching id; ignore it.
            if app.scan.as_ref().map(|s| s.id) != Some(done.id) {
                continue;
            }
            app.scan = None;
            let results = Arc::new(done.results);
            app.scan_progress.in_progress = false;
            app.scan_progress.files_processed = results.len() as u64;
            app.scan_progress.current_file = None;
            if let Some(dev) = app.devices.get(app.selected) {
                app.device_results.insert(dev.mount_point.clone(), Arc::clone(&results));
            }
            app.full_scan_results = Some(results);
            match done.folders {
                Some(folders) => {
                    app.folder_summaries = Some(
                        folders
                            .into_iter()
                            .map(|(path, total_size, file_count)| FolderSummary { path, total_size, file_count })
                            .collect(),
                    );
                    app.scan_mode = ScanMode::JunkScan;
                }
                None => app.folder_summaries = None,
            }
            if let AppMode::FullScan { .. } = mode {
                mode = AppMode::Normal;
            }
        }

        // Draw UI.
        draw_app(terminal, &app, &mode, &spinner_chars)?;

        // Process key events (waits up to 100 ms for a key).
        if process_event(&mut app, &mut mode, &scan_tx, &progress_tx).await? {
            break;
        }
    }

    // Stop a running scan so the runtime can shut down.
    if let Some(scan) = &app.scan {
        scan.cancel();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("lazysmg-test-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn delete_removes_a_file_but_refuses_a_directory() {
        let d = temp_dir("delete");
        let file = d.join("a.txt");
        fs::write(&file, "x").unwrap();
        perform_file_operation(&FileOperation::Delete, file.to_str().unwrap(), None).unwrap();
        assert!(!file.exists());

        let sub = d.join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("keep.txt"), "x").unwrap();
        assert!(perform_file_operation(&FileOperation::Delete, sub.to_str().unwrap(), None).is_err());
        assert!(sub.join("keep.txt").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn copy_and_move_never_overwrite_an_existing_target() {
        let d = temp_dir("copy");
        let (src, dst) = (d.join("src.txt"), d.join("dst.txt"));
        fs::write(&src, "new").unwrap();
        fs::write(&dst, "old").unwrap();
        for op in [FileOperation::Copy, FileOperation::Move] {
            let r = perform_file_operation(&op, src.to_str().unwrap(), dst.to_str());
            assert!(r.is_err());
        }
        assert_eq!(fs::read_to_string(&dst).unwrap(), "old");
        assert!(src.exists());

        let fresh = d.join("fresh.txt");
        perform_file_operation(&FileOperation::Copy, src.to_str().unwrap(), fresh.to_str()).unwrap();
        assert_eq!(fs::read_to_string(&fresh).unwrap(), "new");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn selection_scrolls_with_the_visible_window_and_stops_at_the_end() {
        let mut app = App::new(vec![]);
        let n = VISIBLE_ROWS + 5;
        app.file_entries = Some(
            (0..n).map(|i| FileEntry { name: i.to_string(), path: i.to_string(), size: 0 }).collect(),
        );
        for _ in 0..n + 3 {
            app.next_file();
            // The selected row must always be inside the window the UI draws.
            assert!(app.selected_file_index >= app.file_list_offset);
            assert!(app.selected_file_index < app.file_list_offset + VISIBLE_ROWS);
        }
        assert_eq!(app.selected_file_index, n - 1);
    }
}
