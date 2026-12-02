use std::{error::Error, sync::{mpsc, Arc}, thread, time::Duration};
use crossterm::event::{self, Event, KeyCode, KeyModifiers};
use crate::{App, AppMode, PanelFocus, ScanProgress, FileOperation, ScanMode};
use crate::platform::{macos, junk_scanner};
use crate::scanner::{run_scan, spawn_listing, ListingMsg, ScanComplete, ScanShared};
use crate::perform_file_operation;
use tokio::sync::mpsc::Sender;

pub async fn process_event(
    app: &mut App,
    mode: &mut AppMode,
    async_tx: &Sender<ListingMsg>,
    progress_tx: &Sender<ScanComplete>,
) -> Result<bool, Box<dyn Error>> {
    if event::poll(Duration::from_millis(100))? {
        if let Event::Key(key) = event::read()? {
            // Global key handlers
            match key.code {
                // Toggle help screen
                KeyCode::Char('?') => {
                    app.show_help = !app.show_help;
                    return Ok(false);
                },
                _ => {}
            }

            // Handle panel switching with Ctrl-l and Ctrl-h.
            if key.modifiers.contains(KeyModifiers::CONTROL) {
                match key.code {
                    KeyCode::Char('l') => {
                        app.focus = PanelFocus::Right;
                    }
                    KeyCode::Char('h') => {
                        app.focus = PanelFocus::Left;
                    }
                    _ => {}
                }
            } else {
                // Process keys in Normal mode.
                match mode {
                    AppMode::Normal => {
                        match key.code {
                            KeyCode::Char('q') => return Ok(true),
                            KeyCode::Char('j') if app.focus == crate::PanelFocus::Left => {
                                app.next();
                            },
                            KeyCode::Char('k') if app.focus == crate::PanelFocus::Left => {
                                app.previous();
                            },
                            KeyCode::Char('j') | KeyCode::Down if app.focus == crate::PanelFocus::Right => {
                                app.next_file();
                            },
                            KeyCode::Char('k') | KeyCode::Up if app.focus == crate::PanelFocus::Right => {
                                app.previous_file();
                            },
                            KeyCode::Char('r') => {
                                app.refresh();
                            },
                            KeyCode::Char('e') => {
                                if app.devices.get(app.selected).is_some_and(|d| d.ejectable) {
                                    *mode = AppMode::ConfirmEject(app.selected);
                                }
                            },
                            // File operations when right panel is focused
                            KeyCode::Char('d') if app.focus == crate::PanelFocus::Right => {
                                if let Some(file) = app.get_selected_file_entry() {
                                    *mode = AppMode::ConfirmFileOp {
                                        op_type: crate::FileOperation::Delete,
                                        source_path: file.path.clone(),
                                        target_path: None,
                                    };
                                }
                            },
                            KeyCode::Char('c') if app.focus == crate::PanelFocus::Right => {
                                if let (Some(file), Some(dev)) = (app.get_selected_file_entry(), app.devices.get(app.selected)) {
                                    // For now, set a dummy target path
                                    let target_path = format!("{}/copied_{}", dev.mount_point,
                                        std::path::Path::new(&file.path).file_name().unwrap_or_default().to_string_lossy());
                                    *mode = AppMode::ConfirmFileOp {
                                        op_type: crate::FileOperation::Copy,
                                        source_path: file.path.clone(),
                                        target_path: Some(target_path),
                                    };
                                }
                            },
                            KeyCode::Char('m') if app.focus == crate::PanelFocus::Right => {
                                if let (Some(file), Some(dev)) = (app.get_selected_file_entry(), app.devices.get(app.selected)) {
                                    // For now, set a dummy target path
                                    let target_path = format!("{}/moved_{}", dev.mount_point,
                                        std::path::Path::new(&file.path).file_name().unwrap_or_default().to_string_lossy());
                                    *mode = AppMode::ConfirmFileOp {
                                        op_type: crate::FileOperation::Move,
                                        source_path: file.path.clone(),
                                        target_path: Some(target_path),
                                    };
                                }
                            },
                            KeyCode::Char('s') => {
                                // Recursive listing of the selected device
                                if let Some(dev) = app.devices.get(app.selected) {
                                    spawn_listing(async_tx.clone(), dev.mount_point.clone(), true);
                                    *mode = AppMode::Scanning { device_index: app.selected, spinner_index: 0 };
                                }
                            },
                            KeyCode::Tab => {
                                // Toggle folder view in junk scan mode
                                if app.folder_summaries.is_some() && app.scan_mode == crate::ScanMode::JunkScan {
                                    app.folder_view_mode = !app.folder_view_mode;
                                    // Reset indices when switching views
                                    if app.folder_view_mode {
                                        app.selected_file_index = 0;
                                    } else {
                                        app.selected_folder_index = 0;
                                    }
                                    app.file_list_offset = 0;
                                }
                            },
                            KeyCode::Char('S') => {
                                // Full scan (external drives) or junk scan (system storage)
                                if let Some(device) = app.devices.get(app.selected) {
                                    let is_system_storage = !device.ejectable;
                                    let (paths, scan_mode) = if is_system_storage {
                                        match junk_scanner::get_junk_paths_for_current_os() {
                                            Ok(p) => (p, ScanMode::JunkScan),
                                            Err(err) => {
                                                *mode = AppMode::Ejected(format!("Junk scan failed: {}", err));
                                                return Ok(false);
                                            }
                                        }
                                    } else {
                                        (vec![device.mount_point.clone()], ScanMode::FullScan)
                                    };

                                    app.folder_view_mode = false;
                                    app.selected_folder_index = 0;
                                    app.scan_progress = ScanProgress {
                                        total_bytes: device.total_space,
                                        scanned_bytes: 0,
                                        files_processed: 0,
                                        in_progress: true,
                                        current_file: None,
                                    };
                                    app.scan_mode = scan_mode;

                                    let shared = ScanShared::new();
                                    if let Some(old) = app.scan.replace(shared.clone()) {
                                        old.cancel();
                                    }
                                    let tx = progress_tx.clone();
                                    let junk = is_system_storage;
                                    tokio::task::spawn_blocking(move || run_scan(paths, shared, tx, junk));

                                    *mode = AppMode::FullScan { device_index: app.selected, spinner_index: 0 };
                                }
                            },
                            _ => {}
                        }
                    },
                    AppMode::ConfirmEject(index) => {
                        match key.code {
                            KeyCode::Char('y') | KeyCode::Char('Y') => {
                                if let Some(device) = app.devices.get(*index) {
                                    // Clone the device info we need before borrowing
                                    let device_name = device.name.clone();
                                    // Unused variable - remove it
                                    // let device_mount = device.mount_point.clone();

                                    match macos::eject_device(device) {
                                        Ok(()) => {
                                            // Use refresh instead of manual removal to ensure consistency
                                            app.refresh();
                                            // Clear any file listings for the ejected device
                                            app.file_entries = None;
                                            app.full_scan_results = None;
                                            *mode = AppMode::Ejected(format!("Ejected Device: {} successfully", device_name));
                                        },
                                        Err(err) => {
                                            // Still refresh in case of partial ejection
                                            app.refresh();
                                            *mode = AppMode::Ejected(format!("Failed to eject {}: {}", device_name, err));
                                        },
                                    }
                                } else {
                                    *mode = AppMode::Normal;
                                }
                            },
                            KeyCode::Char('n') | KeyCode::Char('N') => {
                                *mode = AppMode::Normal;
                            },
                            _ => {}
                        }
                    },
                    AppMode::Ejected(_) => {
                        *mode = AppMode::Normal;
                    },
                    AppMode::ConfirmFileOp { op_type, source_path, target_path } => {
                        match key.code {
                            KeyCode::Char('y') | KeyCode::Char('Y') => {
                                let op_type_clone = op_type.clone();
                                let source_path = source_path.clone();
                                let target_path_clone = target_path.clone();

                                match perform_file_operation(&op_type_clone, &source_path, target_path_clone.as_deref()) {
                                    Ok(result) => {
                                        app.selected_file_index = 0;
                                        app.file_list_offset = 0;

                                        // Drop the deleted path from every cached list.
                                        if let FileOperation::Delete = op_type_clone {
                                            if let Some(ref mut entries) = app.full_scan_results {
                                                Arc::make_mut(entries).retain(|e| e.path != source_path);
                                            }
                                            for entries in app.device_results.values_mut() {
                                                Arc::make_mut(entries).retain(|e| e.path != source_path);
                                            }
                                        }

                                        // Trigger a refresh of the regular file listing as well
                                        if let Some(dev) = app.devices.get(app.selected) {
                                            let mount = dev.mount_point.clone();
                                            app.file_entries = None;
                                            app.scanning = true;
                                            spawn_listing(async_tx.clone(), mount, false);
                                        }

                                        *mode = AppMode::Ejected(format!("File operation result: {}", result));
                                    },
                                    Err(err) => {
                                        *mode = AppMode::Ejected(format!("Operation failed: {}", err));
                                    }
                                }
                            },
                            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                                *mode = AppMode::Normal;
                            },
                            _ => {}
                        }
                    },
                    AppMode::Scanning { .. } => {
                        // Allow quitting or canceling during regular scan
                        match key.code {
                            KeyCode::Char('q') => {
                                return Ok(true);
                            },
                            KeyCode::Char('c') => {
                                app.scanning = false;
                                *mode = AppMode::Normal;
                            },
                            _ => {}
                        }
                    },
                    AppMode::FullScan { .. } => {
                        match key.code {
                            // Allow quitting during full scan
                            KeyCode::Char('q') => {
                                return Ok(true);
                            },
                            // Cancel the full scan
                            KeyCode::Char('c') => {
                                if let Some(scan) = app.scan.take() {
                                    scan.cancel();
                                }
                                app.scan_progress.in_progress = false;
                                *mode = AppMode::Normal;
                            },
                            _ => {}
                        }
                    },
                }
            }
        }
    }
    Ok(false)
}

pub fn start_device_listener(tx: mpsc::Sender<Vec<crate::platform::macos::StorageDevice>>) {
    thread::spawn(move || {
        let mut old_devices = crate::platform::macos::detect_storage_devices();
        let mut last_check = std::time::Instant::now();

        loop {
            // Always check if we have an ejection event
            let new_devices = crate::platform::macos::detect_storage_devices();

            // Send updated devices if there's a change or after a full refresh interval
            let time_since_refresh = last_check.elapsed();
            if new_devices != old_devices || time_since_refresh.as_secs() >= 5 {
                if let Err(e) = tx.send(new_devices.clone()) {
                    eprintln!("Error sending device update: {}", e);
                    break;
                }
                old_devices = new_devices;
                last_check = std::time::Instant::now();
            }

            thread::sleep(Duration::from_millis(500));
        }
    });
}
