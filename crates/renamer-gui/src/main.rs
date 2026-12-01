#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod windows_native;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use renamer_core::{
    ConflictChoice, CoreError, OsTrashSink, ProgressUpdate, RenameResult, RenameTransactionItem,
    SortCriterion, TransactionOptions, collect_paths, execute_rename_with_options,
};
use renamer_gui::config::{AppSettings, RuleMode, load_settings, save_settings};
use renamer_gui::controller::GuiController;
use renamer_gui::fonts::configure_app_fonts;
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{
    CloseRequestResponse, ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel,
};

slint::include_modules!();

enum WorkerMessage {
    ScanFinished {
        found: Vec<PathBuf>,
        was_cancelled: bool,
    },
    RenameProgress(ProgressUpdate),
    RenameConflict {
        target_name: String,
        target_path: String,
        reply_tx: mpsc::Sender<ConflictChoice>,
    },
    RenameFinished {
        outcome: Result<RenameResult, CoreError>,
        is_undo: bool,
    },
}

struct AppRuntime {
    ctrl: GuiController,
    active_cancel: Option<Arc<AtomicBool>>,
    conflict_tx: Option<mpsc::Sender<ConflictChoice>>,
    worker_tx: mpsc::Sender<WorkerMessage>,
    worker_rx: mpsc::Receiver<WorkerMessage>,
    pending_close: bool,
    dark_titlebar_applied: bool,
    pending_dropped_paths: Vec<PathBuf>,
    rows_model: Rc<VecModel<FileRowData>>,
    preview_modal_model: Rc<VecModel<PreviewRowData>>,
    error_modal_model: Rc<VecModel<ErrorRowData>>,
    presets_modal_model: Rc<VecModel<PresetItemData>>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    configure_app_fonts();

    slint::BackendSelector::new()
        .backend_name("winit".into())
        .select()?;

    let settings = load_settings();
    let ui = RenamerWindow::new()?;

    let rows_model = Rc::new(VecModel::<FileRowData>::default());
    let preview_modal_model = Rc::new(VecModel::<PreviewRowData>::default());
    let error_modal_model = Rc::new(VecModel::<ErrorRowData>::default());
    let presets_modal_model = Rc::new(VecModel::<PresetItemData>::default());

    ui.set_file_rows(ModelRc::from(rows_model.clone()));
    ui.set_preview_modal_rows(ModelRc::from(preview_modal_model.clone()));
    ui.set_result_errors(ModelRc::from(error_modal_model.clone()));
    ui.set_presets_model(ModelRc::from(presets_modal_model.clone()));

    let (worker_tx, worker_rx) = mpsc::channel();

    let runtime = Rc::new(RefCell::new(AppRuntime {
        ctrl: GuiController::new(settings),
        active_cancel: None,
        conflict_tx: None,
        worker_tx,
        worker_rx,
        pending_close: false,
        dark_titlebar_applied: false,
        pending_dropped_paths: Vec::new(),
        rows_model,
        preview_modal_model,
        error_modal_model,
        presets_modal_model,
    }));

    apply_settings_to_ui(&ui, &runtime.borrow().ctrl.settings);
    sync_presets_model(&runtime.borrow());
    refresh_ui_from_controller(&ui, &runtime.borrow());

    // Restore persisted window size
    {
        let st = runtime.borrow();
        let w = st.ctrl.settings.window_width.max(760.0);
        let h = st.ctrl.settings.window_height.max(580.0);
        ui.window().set_size(slint::LogicalSize::new(w, h));
    }

    setup_drag_helper(&ui);
    setup_winit_events(&ui, &runtime);
    setup_callbacks(&ui, &runtime);

    // Load CLI file/folder arguments once the Slint event loop is running
    let cli_inputs: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if !cli_inputs.is_empty() {
        let ui_weak = ui.as_weak();
        let rt_clone = runtime.clone();
        Timer::single_shot(Duration::from_millis(10), move || {
            if let Some(app) = ui_weak.upgrade() {
                start_background_scan(&app, &rt_clone, cli_inputs);
            }
        });
    }

    ui.run()?;
    Ok(())
}

fn setup_drag_helper(ui: &RenamerWindow) {
    let drag_helper = ui.global::<DragHelper>();
    drag_helper.on_row_to_transfer(|idx| {
        slint::DataTransfer::from(SharedString::from(format!("renamer-row:{idx}")))
    });
    drag_helper.on_can_drop_row(|data| {
        data.plain_text()
            .is_ok_and(|s| s.starts_with("renamer-row:"))
    });
    drag_helper.on_transfer_to_row(|data| {
        data.plain_text()
            .ok()
            .and_then(|s| s.strip_prefix("renamer-row:")?.parse::<i32>().ok())
            .unwrap_or(-1)
    });
}

fn setup_winit_events(ui: &RenamerWindow, runtime: &Rc<RefCell<AppRuntime>>) {
    let drop_timer = Rc::new(Timer::default());
    let ui_weak = ui.as_weak();
    let rt_weak = Rc::downgrade(runtime);
    let timer_clone = drop_timer.clone();

    ui.window().on_winit_window_event(move |slint_win, event| {
        let Some(rt) = rt_weak.upgrade() else {
            return EventResult::Propagate;
        };

        // Apply Windows dark titlebar once underlying winit window exists
        {
            let mut st = rt.borrow_mut();
            if !st.dark_titlebar_applied {
                slint_win.with_winit_window(|winit_win| {
                    windows_native::apply_windows_dark_titlebar(winit_win);
                });
                st.dark_titlebar_applied = true;
            }
        }

        match event {
            winit::event::WindowEvent::HoveredFile(_) => {
                if let Some(app) = ui_weak.upgrade() {
                    app.set_external_drag_hover(true);
                }
            }
            winit::event::WindowEvent::HoveredFileCancelled => {
                if let Some(app) = ui_weak.upgrade() {
                    app.set_external_drag_hover(false);
                }
            }
            winit::event::WindowEvent::DroppedFile(path) => {
                let mut st = rt.borrow_mut();
                if st.ctrl.is_busy {
                    return EventResult::Propagate;
                }
                st.pending_dropped_paths.push(path.clone());
                drop(st);

                let ui_weak_inner = ui_weak.clone();
                let rt_inner = rt.clone();
                timer_clone.start(
                    TimerMode::SingleShot,
                    Duration::from_millis(35),
                    move || {
                        let Some(app) = ui_weak_inner.upgrade() else {
                            return;
                        };
                        app.set_external_drag_hover(false);
                        let paths = {
                            let mut st = rt_inner.borrow_mut();
                            std::mem::take(&mut st.pending_dropped_paths)
                        };
                        if !paths.is_empty() {
                            start_background_scan(&app, &rt_inner, paths);
                        }
                    },
                );
            }
            _ => {}
        }

        EventResult::Propagate
    });
}

fn setup_callbacks(ui: &RenamerWindow, runtime: &Rc<RefCell<AppRuntime>>) {
    // Worker message pump executed safely on main UI thread
    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_pump_worker_events(move || {
            let Some(app) = ui_w.upgrade() else { return };
            loop {
                let msg = {
                    let st = rt.borrow();
                    st.worker_rx.try_recv().ok()
                };
                let Some(msg) = msg else { break };

                match msg {
                    WorkerMessage::ScanFinished {
                        found,
                        was_cancelled,
                    } => {
                        let should_close = {
                            let mut st = rt.borrow_mut();
                            st.ctrl.is_busy = false;
                            st.ctrl.is_scanning = false;
                            st.active_cancel = None;
                            if !was_cancelled && !found.is_empty() {
                                st.ctrl.add_paths(found);
                            }
                            refresh_ui_from_controller(&app, &st);
                            st.pending_close
                        };
                        if should_close {
                            let _ = app.hide();
                            return;
                        }
                    }
                    WorkerMessage::RenameProgress(prog) => {
                        let pct = if prog.total > 0 {
                            prog.current as f32 / prog.total as f32
                        } else {
                            0.0
                        };
                        let label = format!("{} ({:.0}%)", prog.message, pct * 100.0);
                        app.set_progress_value(pct);
                        app.set_progress_text(label.into());
                    }
                    WorkerMessage::RenameConflict {
                        target_name,
                        target_path,
                        reply_tx,
                    } => {
                        let pending_close = {
                            let mut st = rt.borrow_mut();
                            if st.pending_close {
                                true
                            } else {
                                st.conflict_tx = Some(reply_tx.clone());
                                false
                            }
                        };
                        if pending_close {
                            let _ = reply_tx.send(ConflictChoice::Cancel);
                        } else {
                            app.set_conflict_target_name(target_name.into());
                            app.set_conflict_target_path(target_path.into());
                            app.set_conflict_modal_open(true);
                        }
                    }
                    WorkerMessage::RenameFinished { outcome, is_undo } => {
                        let (report, should_close, err_model) = {
                            let mut st = rt.borrow_mut();
                            st.active_cancel = None;
                            st.conflict_tx = None;
                            let report = st.ctrl.apply_rename_outcome(outcome, is_undo);
                            refresh_ui_from_controller(&app, &st);
                            (report, st.pending_close, st.error_modal_model.clone())
                        };

                        if should_close {
                            let _ = app.hide();
                            return;
                        }

                        let err_rows: Vec<ErrorRowData> = report
                            .errors
                            .iter()
                            .map(|(file_name, reason)| ErrorRowData {
                                file_name: file_name.clone().into(),
                                reason: reason.clone().into(),
                            })
                            .collect();
                        let has_errors = !err_rows.is_empty();
                        err_model.set_vec(err_rows);

                        app.set_result_title(report.title.into());
                        app.set_result_summary(report.summary.into());
                        app.set_result_has_errors(has_errors);
                        app.set_result_warnings(report.warnings.join("\n").into());
                        app.set_result_modal_open(true);
                    }
                }
            }
        });
    }

    // Rules & scan options changed
    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_rules_changed(move || {
            let Some(app) = ui_w.upgrade() else { return };
            let mut st = rt.borrow_mut();
            sync_rules_from_ui(&app, &mut st.ctrl.settings);
            st.ctrl.invalidate_post_action_and_recompute();
            refresh_ui_from_controller(&app, &st);
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_scan_options_changed(move || {
            let Some(app) = ui_w.upgrade() else { return };
            let mut st = rt.borrow_mut();
            st.ctrl.settings.recursive_scan = app.get_recursive_scan();
            st.ctrl.settings.extensions_filter = app.get_extensions_filter().to_string();
        });
    }

    // Add files
    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_add_files_clicked(move || {
            let Some(app) = ui_w.upgrade() else { return };
            if rt.borrow().ctrl.is_busy {
                return;
            }
            if let Some(files) = rfd::FileDialog::new()
                .set_title("選擇要重新命名的檔案")
                .pick_files()
                && !files.is_empty()
            {
                let mut st = rt.borrow_mut();
                st.ctrl.add_paths(files);
                refresh_ui_from_controller(&app, &st);
            }
        });
    }

    // Add directory
    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_add_folder_clicked(move || {
            let Some(app) = ui_w.upgrade() else { return };
            if rt.borrow().ctrl.is_busy {
                return;
            }
            if let Some(dir) = rfd::FileDialog::new()
                .set_title("選擇要加入的資料夾")
                .pick_folder()
            {
                start_background_scan(&app, &rt, vec![dir]);
            }
        });
    }

    // Sort
    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_sort_selected(move |key| {
            let Some(app) = ui_w.upgrade() else { return };
            let criterion = match key.as_str() {
                "name_asc" => SortCriterion::NameAsc,
                "name_desc" => SortCriterion::NameDesc,
                "mtime_asc" => SortCriterion::ModifiedAsc,
                "mtime_desc" => SortCriterion::ModifiedDesc,
                "size_asc" => SortCriterion::SizeAsc,
                "size_desc" => SortCriterion::SizeDesc,
                "ext_asc" => SortCriterion::ExtensionAsc,
                "ext_desc" => SortCriterion::ExtensionDesc,
                "path_asc" => SortCriterion::PathAsc,
                "path_desc" => SortCriterion::PathDesc,
                _ => return,
            };
            let mut st = rt.borrow_mut();
            st.ctrl.sort(criterion);
            refresh_ui_from_controller(&app, &st);
        });
    }

    // Row selection & ordering
    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_row_clicked(move |idx, ctrl, shift| {
            let Some(app) = ui_w.upgrade() else { return };
            if idx < 0 {
                return;
            }
            let mut st = rt.borrow_mut();
            st.ctrl.click_row(idx as usize, ctrl, shift);
            refresh_ui_from_controller(&app, &st);
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_select_all(move || {
            let Some(app) = ui_w.upgrade() else { return };
            let mut st = rt.borrow_mut();
            st.ctrl.select_all();
            refresh_ui_from_controller(&app, &st);
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_remove_selected(move || {
            let Some(app) = ui_w.upgrade() else { return };
            let mut st = rt.borrow_mut();
            if st.ctrl.is_busy {
                return;
            }
            st.ctrl.remove_selected();
            refresh_ui_from_controller(&app, &st);
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_row_toggle_enabled(move |id| {
            let Some(app) = ui_w.upgrade() else { return };
            let mut st = rt.borrow_mut();
            st.ctrl.toggle_row_enabled(id as u64);
            refresh_ui_from_controller(&app, &st);
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_row_toggle_apply_prefix(move |id| {
            let Some(app) = ui_w.upgrade() else { return };
            let mut st = rt.borrow_mut();
            st.ctrl.toggle_apply_prefix(id as u64);
            refresh_ui_from_controller(&app, &st);
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_row_toggle_apply_strip(move |id| {
            let Some(app) = ui_w.upgrade() else { return };
            let mut st = rt.borrow_mut();
            st.ctrl.toggle_apply_strip(id as u64);
            refresh_ui_from_controller(&app, &st);
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_row_toggle_apply_numbering(move |id| {
            let Some(app) = ui_w.upgrade() else { return };
            let mut st = rt.borrow_mut();
            st.ctrl.toggle_apply_numbering(id as u64);
            refresh_ui_from_controller(&app, &st);
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_row_custom_name_saved(move |id, new_name| {
            let Some(app) = ui_w.upgrade() else { return };
            let mut st = rt.borrow_mut();
            st.ctrl
                .set_custom_name(id as u64, Some(new_name.to_string()));
            refresh_ui_from_controller(&app, &st);
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_row_custom_name_cleared(move |id| {
            let Some(app) = ui_w.upgrade() else { return };
            let mut st = rt.borrow_mut();
            st.ctrl.set_custom_name(id as u64, None);
            refresh_ui_from_controller(&app, &st);
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_row_move_up(move |idx| {
            let Some(app) = ui_w.upgrade() else { return };
            if idx <= 0 {
                return;
            }
            let mut st = rt.borrow_mut();
            st.ctrl.move_row(idx as usize, (idx - 1) as usize);
            refresh_ui_from_controller(&app, &st);
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_row_move_down(move |idx| {
            let Some(app) = ui_w.upgrade() else { return };
            if idx < 0 {
                return;
            }
            let mut st = rt.borrow_mut();
            st.ctrl.move_row(idx as usize, (idx + 1) as usize);
            refresh_ui_from_controller(&app, &st);
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_row_reorder_drop(move |from_idx, to_idx| {
            let Some(app) = ui_w.upgrade() else { return };
            if from_idx < 0 || to_idx < 0 {
                return;
            }
            let mut st = rt.borrow_mut();
            st.ctrl.move_row(from_idx as usize, to_idx as usize);
            refresh_ui_from_controller(&app, &st);
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_move_selected_up(move || {
            let Some(app) = ui_w.upgrade() else { return };
            let mut st = rt.borrow_mut();
            if st.ctrl.move_selected_up() {
                refresh_ui_from_controller(&app, &st);
            }
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_move_selected_down(move || {
            let Some(app) = ui_w.upgrade() else { return };
            let mut st = rt.borrow_mut();
            if st.ctrl.move_selected_down() {
                refresh_ui_from_controller(&app, &st);
            }
        });
    }

    // Clear / Undo / Rename confirmations & execution
    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_request_clear(move || {
            let Some(app) = ui_w.upgrade() else { return };
            let st = rt.borrow();
            if st.ctrl.is_busy || st.ctrl.collection.is_empty() {
                return;
            }
            drop(st);
            app.set_confirm_kind(0);
            app.set_confirm_title("清空列表".into());
            app.set_confirm_message("確定要清空清單內所有已加入的檔案嗎？".into());
            app.set_confirm_btn_label("清空".into());
            app.set_confirm_danger(true);
            app.set_confirm_modal_open(true);
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_request_undo(move || {
            let Some(app) = ui_w.upgrade() else { return };
            let st = rt.borrow();
            if st.ctrl.is_busy {
                return;
            }
            let Some(batch) = st.ctrl.undo_history.peek() else {
                return;
            };
            let count = batch.records.len();
            drop(st);
            app.set_confirm_kind(1);
            app.set_confirm_title("確認復原".into());
            app.set_confirm_message(
                format!("即將還原上次重新命名的 {count} 個檔案名稱，是否確定執行？").into(),
            );
            app.set_confirm_btn_label("執行復原".into());
            app.set_confirm_danger(false);
            app.set_confirm_modal_open(true);
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_confirm_accepted(move |kind| {
            let Some(app) = ui_w.upgrade() else { return };
            match kind {
                0 => {
                    let mut st = rt.borrow_mut();
                    st.ctrl.clear_all();
                    refresh_ui_from_controller(&app, &st);
                }
                1 => {
                    let items = {
                        let st = rt.borrow();
                        st.ctrl
                            .undo_history
                            .peek()
                            .map(|b| b.build_undo_items())
                            .unwrap_or_default()
                    };
                    if !items.is_empty() {
                        start_rename_worker(&app, &rt, items, true);
                    }
                }
                2 => {
                    let mut st = rt.borrow_mut();
                    st.pending_close = true;
                    if let Some(flag) = &st.active_cancel {
                        flag.store(true, Ordering::Relaxed);
                    }
                    if let Some(tx) = st.conflict_tx.take() {
                        let _ = tx.send(ConflictChoice::Cancel);
                    }
                }
                _ => {}
            }
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_start_rename_clicked(move || {
            let Some(app) = ui_w.upgrade() else { return };
            let prep = {
                let mut st = rt.borrow_mut();
                if st.ctrl.is_busy {
                    return;
                }
                sync_rules_from_ui(&app, &mut st.ctrl.settings);
                let result = st.ctrl.prepare_transaction();
                let preview_rows: Vec<PreviewRowData> = st
                    .ctrl
                    .preview
                    .items
                    .iter()
                    .filter(|item| item.enabled)
                    .enumerate()
                    .map(|(i, item)| PreviewRowData {
                        index: i as i32,
                        orig_name: item.orig_name.clone().into(),
                        new_name: item.new_name.clone().into(),
                        parent_dir: item.parent_display.clone().into(),
                        is_changed: item.new_name != item.orig_name,
                    })
                    .collect();
                let changed_count = preview_rows.iter().filter(|r| r.is_changed).count();
                (result, preview_rows, changed_count, st.preview_modal_model.clone())
            };

            match prep.0 {
                Err(CoreError::ValidationFailed(items)) => {
                    let st = rt.borrow();
                    let err_rows: Vec<ErrorRowData> = items
                        .iter()
                        .map(|(p, issue)| ErrorRowData {
                            file_name: p.display().to_string().into(),
                            reason: issue.to_string().into(),
                        })
                        .collect();
                    st.error_modal_model.set_vec(err_rows);
                    drop(st);
                    app.set_result_title("目標檔名包含不合法字元或保留名稱".into());
                    app.set_result_summary(
                        "請先修正以下不合法的目標檔名再執行重新命名：".into(),
                    );
                    app.set_result_has_errors(true);
                    app.set_result_warnings("".into());
                    app.set_result_modal_open(true);
                }
                Err(CoreError::InternalConflicts(_)) => {
                    app.set_result_title("偵測到批次內部重複目標檔名".into());
                    app.set_result_summary(
                        "同目錄中有多個檔案會被命名為相同名稱。為防止檔案互相覆蓋遺失，請先調整起始數字、前綴或個別規則。".into(),
                    );
                    app.set_result_has_errors(false);
                    app.set_result_warnings("".into());
                    app.set_result_modal_open(true);
                }
                Err(other) => {
                    app.set_result_title("無法開始重新命名".into());
                    app.set_result_summary(other.to_string().into());
                    app.set_result_has_errors(false);
                    app.set_result_warnings("".into());
                    app.set_result_modal_open(true);
                }
                Ok(tx_items) if tx_items.is_empty() => {
                    app.set_result_title("沒有需要變更的檔案".into());
                    app.set_result_summary(
                        "目前沒有任何啟用且名稱會發生變動的檔案，請調整規則後再試。".into(),
                    );
                    app.set_result_has_errors(false);
                    app.set_result_warnings("".into());
                    app.set_result_modal_open(true);
                }
                Ok(_) => {
                    let total = prep.1.len() as i32;
                    prep.3.set_vec(prep.1);
                    app.set_preview_modal_total(total);
                    app.set_preview_modal_changed(prep.2 as i32);
                    app.set_preview_modal_open(true);
                }
            }
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_preview_confirmed(move || {
            let Some(app) = ui_w.upgrade() else { return };
            let items = {
                let mut st = rt.borrow_mut();
                match st.ctrl.prepare_transaction() {
                    Ok(items) => items,
                    Err(_) => return,
                }
            };
            if !items.is_empty() {
                start_rename_worker(&app, &rt, items, false);
            }
        });
    }

    {
        let rt = runtime.clone();
        ui.on_conflict_decided(move |code| {
            let choice = match code {
                0 => ConflictChoice::Overwrite,
                1 => ConflictChoice::OverwriteAll,
                2 => ConflictChoice::Skip,
                3 => ConflictChoice::SkipAll,
                _ => ConflictChoice::Cancel,
            };
            let mut st = rt.borrow_mut();
            if let Some(tx) = st.conflict_tx.take() {
                let _ = tx.send(choice);
            }
        });
    }

    {
        let rt = runtime.clone();
        ui.on_cancel_active_task(move || {
            let mut st = rt.borrow_mut();
            if let Some(flag) = &st.active_cancel {
                flag.store(true, Ordering::Relaxed);
            }
            if let Some(tx) = st.conflict_tx.take() {
                let _ = tx.send(ConflictChoice::Cancel);
            }
        });
    }

    // Presets
    {
        let rt = runtime.clone();
        ui.on_save_preset(move |name| {
            let mut st = rt.borrow_mut();
            if st.ctrl.save_preset(name.as_str()) {
                sync_presets_model(&st);
                save_settings(&st.ctrl.settings);
            }
        });
    }

    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.on_apply_preset(move |name| {
            let Some(app) = ui_w.upgrade() else { return };
            let mut st = rt.borrow_mut();
            if st.ctrl.apply_preset(name.as_str()) {
                apply_settings_to_ui(&app, &st.ctrl.settings);
                refresh_ui_from_controller(&app, &st);
            }
        });
    }

    {
        let rt = runtime.clone();
        ui.on_delete_preset(move |name| {
            let mut st = rt.borrow_mut();
            if st.ctrl.delete_preset(name.as_str()) {
                sync_presets_model(&st);
                save_settings(&st.ctrl.settings);
            }
        });
    }

    // Window Close Request Handling (prevent thread crash + persist settings)
    {
        let ui_w = ui.as_weak();
        let rt = runtime.clone();
        ui.window().on_close_requested(move || {
            let Some(app) = ui_w.upgrade() else {
                return CloseRequestResponse::HideWindow;
            };
            let scale = app.window().scale_factor().max(1.0);
            let phys = app.window().size();
            let logical_w = phys.width as f32 / scale;
            let logical_h = phys.height as f32 / scale;

            let mut st = rt.borrow_mut();
            sync_rules_from_ui(&app, &mut st.ctrl.settings);
            st.ctrl.settings.window_width = logical_w;
            st.ctrl.settings.window_height = logical_h;
            save_settings(&st.ctrl.settings);

            if st.ctrl.is_busy {
                drop(st);
                app.set_confirm_kind(2);
                app.set_confirm_title("作業進行中".into());
                app.set_confirm_message(
                    "目前仍在掃描或執行檔案重新命名，確定要中止作業並待安全回滾完成後關閉嗎？"
                        .into(),
                );
                app.set_confirm_btn_label("中止並關閉".into());
                app.set_confirm_danger(true);
                app.set_confirm_modal_open(true);
                CloseRequestResponse::KeepWindowShown
            } else {
                CloseRequestResponse::HideWindow
            }
        });
    }
}

fn dispatch_worker_message(
    ui_weak: &slint::Weak<RenamerWindow>,
    tx: &mpsc::Sender<WorkerMessage>,
    msg: WorkerMessage,
) {
    if tx.send(msg).is_ok() {
        let weak = ui_weak.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(app) = weak.upgrade() {
                app.invoke_pump_worker_events();
            }
        });
    }
}

fn start_background_scan(
    ui: &RenamerWindow,
    runtime: &Rc<RefCell<AppRuntime>>,
    inputs: Vec<PathBuf>,
) {
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let (scan_options, worker_tx) = {
        let mut st = runtime.borrow_mut();
        if st.ctrl.is_busy {
            return;
        }
        st.ctrl.is_busy = true;
        st.ctrl.is_scanning = true;
        st.active_cancel = Some(cancel_flag.clone());
        st.ctrl.settings.recursive_scan = ui.get_recursive_scan();
        st.ctrl.settings.extensions_filter = ui.get_extensions_filter().to_string();
        refresh_ui_from_controller(ui, &st);
        (st.ctrl.settings.scan_options(), st.worker_tx.clone())
    };

    ui.set_progress_value(0.0);
    ui.set_progress_text("正在背景掃描檔案與資料夾…".into());

    let ui_weak = ui.as_weak();

    std::thread::spawn(move || {
        let found = collect_paths(&inputs, &scan_options, Some(&cancel_flag));
        let was_cancelled = cancel_flag.load(Ordering::Relaxed);
        dispatch_worker_message(
            &ui_weak,
            &worker_tx,
            WorkerMessage::ScanFinished {
                found,
                was_cancelled,
            },
        );
    });
}

fn start_rename_worker(
    ui: &RenamerWindow,
    runtime: &Rc<RefCell<AppRuntime>>,
    items: Vec<RenameTransactionItem>,
    is_undo: bool,
) {
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let worker_tx = {
        let mut st = runtime.borrow_mut();
        if st.ctrl.is_busy {
            return;
        }
        st.ctrl.is_busy = true;
        st.ctrl.is_scanning = false;
        st.active_cancel = Some(cancel_flag.clone());
        refresh_ui_from_controller(ui, &st);
        st.worker_tx.clone()
    };

    ui.set_progress_value(0.0);
    ui.set_progress_text(
        if is_undo {
            "準備復原…"
        } else {
            "準備重新命名…"
        }
        .into(),
    );

    let ui_weak = ui.as_weak();
    let cancel_worker = cancel_flag.clone();

    std::thread::spawn(move || {
        let sink = OsTrashSink;
        let opts = TransactionOptions {
            case_insensitive_conflicts: cfg!(windows),
            cancel: Some(&cancel_worker),
            trash_sink: &sink,
        };

        let ui_prog = ui_weak.clone();
        let tx_prog = worker_tx.clone();
        let ui_conf = ui_weak.clone();
        let tx_conf = worker_tx.clone();

        let outcome = execute_rename_with_options(
            &items,
            opts,
            move |ctx| {
                let (reply_tx, reply_rx) = mpsc::channel::<ConflictChoice>();
                dispatch_worker_message(
                    &ui_conf,
                    &tx_conf,
                    WorkerMessage::RenameConflict {
                        target_name: ctx.target_name,
                        target_path: ctx.target_path.display().to_string(),
                        reply_tx,
                    },
                );
                reply_rx.recv().unwrap_or(ConflictChoice::Cancel)
            },
            move |prog| {
                dispatch_worker_message(&ui_prog, &tx_prog, WorkerMessage::RenameProgress(prog));
            },
        );

        dispatch_worker_message(
            &ui_weak,
            &worker_tx,
            WorkerMessage::RenameFinished { outcome, is_undo },
        );
    });
}

fn sync_rules_from_ui(ui: &RenamerWindow, settings: &mut AppSettings) {
    settings.mode = if ui.get_active_mode() == 1 {
        RuleMode::Pipeline
    } else {
        RuleMode::Classic
    };

    settings.classic.strip = ui.get_classic_strip().max(0) as usize;
    settings.classic.strip_all = ui.get_classic_strip_all();
    settings.classic.prefix = ui.get_classic_prefix().to_string();
    settings.classic.start = ui.get_classic_start().max(0) as u64;
    settings.classic.auto_pad = ui.get_classic_auto_pad();

    settings.pipeline.strip_enabled = ui.get_pipe_strip_enabled();
    settings.pipeline.strip_prefix = ui.get_pipe_strip_prefix().max(0) as usize;
    settings.pipeline.strip_suffix = ui.get_pipe_strip_suffix().max(0) as usize;
    settings.pipeline.strip_all = ui.get_pipe_strip_all();

    settings.pipeline.find_replace_enabled = ui.get_pipe_find_enabled();
    settings.pipeline.find_text = ui.get_pipe_find_text().to_string();
    settings.pipeline.replace_text = ui.get_pipe_replace_text().to_string();
    settings.pipeline.use_regex = ui.get_pipe_use_regex();
    settings.pipeline.case_sensitive = ui.get_pipe_case_sensitive();

    settings.pipeline.numbering_enabled = ui.get_pipe_num_enabled();
    settings.pipeline.start = ui.get_pipe_num_start().max(0) as u64;
    settings.pipeline.step = ui.get_pipe_num_step().max(1) as u64;
    settings.pipeline.auto_pad = ui.get_pipe_num_auto_pad();
    settings.pipeline.num_at_suffix = ui.get_pipe_num_at_suffix();

    settings.pipeline.affix_enabled = ui.get_pipe_affix_enabled();
    settings.pipeline.prefix = ui.get_pipe_prefix().to_string();
    settings.pipeline.suffix = ui.get_pipe_suffix().to_string();

    settings.pipeline.case_mode = ui.get_pipe_case_mode().max(0) as usize;
    settings.pipeline.ext_mode = ui.get_pipe_ext_mode().max(0) as usize;
    settings.pipeline.ext_replace = ui.get_pipe_ext_replace().to_string();
}

fn apply_settings_to_ui(ui: &RenamerWindow, settings: &AppSettings) {
    ui.set_active_mode(match settings.mode {
        RuleMode::Classic => 0,
        RuleMode::Pipeline => 1,
    });
    ui.set_recursive_scan(settings.recursive_scan);
    ui.set_extensions_filter(settings.extensions_filter.clone().into());

    ui.set_classic_strip(settings.classic.strip as i32);
    ui.set_classic_strip_all(settings.classic.strip_all);
    ui.set_classic_prefix(settings.classic.prefix.clone().into());
    ui.set_classic_start(settings.classic.start as i32);
    ui.set_classic_auto_pad(settings.classic.auto_pad);

    ui.set_pipe_strip_enabled(settings.pipeline.strip_enabled);
    ui.set_pipe_strip_prefix(settings.pipeline.strip_prefix as i32);
    ui.set_pipe_strip_suffix(settings.pipeline.strip_suffix as i32);
    ui.set_pipe_strip_all(settings.pipeline.strip_all);

    ui.set_pipe_find_enabled(settings.pipeline.find_replace_enabled);
    ui.set_pipe_find_text(settings.pipeline.find_text.clone().into());
    ui.set_pipe_replace_text(settings.pipeline.replace_text.clone().into());
    ui.set_pipe_use_regex(settings.pipeline.use_regex);
    ui.set_pipe_case_sensitive(settings.pipeline.case_sensitive);

    ui.set_pipe_num_enabled(settings.pipeline.numbering_enabled);
    ui.set_pipe_num_start(settings.pipeline.start as i32);
    ui.set_pipe_num_step(settings.pipeline.step as i32);
    ui.set_pipe_num_auto_pad(settings.pipeline.auto_pad);
    ui.set_pipe_num_at_suffix(settings.pipeline.num_at_suffix);

    ui.set_pipe_affix_enabled(settings.pipeline.affix_enabled);
    ui.set_pipe_prefix(settings.pipeline.prefix.clone().into());
    ui.set_pipe_suffix(settings.pipeline.suffix.clone().into());

    ui.set_pipe_case_mode(settings.pipeline.case_mode as i32);
    ui.set_pipe_ext_mode(settings.pipeline.ext_mode as i32);
    ui.set_pipe_ext_replace(settings.pipeline.ext_replace.clone().into());
}

fn sync_presets_model(st: &AppRuntime) {
    let presets: Vec<PresetItemData> = st
        .ctrl
        .settings
        .presets
        .iter()
        .map(|p| PresetItemData {
            name: p.name.clone().into(),
        })
        .collect();
    st.presets_modal_model.set_vec(presets);
}

fn refresh_ui_from_controller(ui: &RenamerWindow, st: &AppRuntime) {
    let rows: Vec<FileRowData> = st
        .ctrl
        .preview
        .items
        .iter()
        .map(|item| {
            let (new_name, is_changed, is_conflict, is_invalid, error_hint) =
                st.ctrl.effective_row_display(item);
            FileRowData {
                id: item.id as i32,
                orig_name: item.orig_name.clone().into(),
                new_name: new_name.into(),
                parent_dir: item.parent_display.clone().into(),
                full_path: item.orig_path.display().to_string().into(),
                enabled: item.enabled,
                selected: st.ctrl.selected_ids.contains(&item.id),
                is_changed,
                is_conflict,
                is_invalid,
                error_hint: error_hint.into(),
                skip_prefix: item.overrides.skip_prefix,
                skip_strip: item.overrides.skip_strip,
                skip_numbering: item.overrides.skip_numbering,
                has_custom_name: item.overrides.custom_name.is_some(),
            }
        })
        .collect();

    st.rows_model.set_vec(rows);

    ui.set_count_badge_text(format!("{} 個檔案", st.ctrl.collection.len()).into());
    ui.set_status_text(st.ctrl.status_text().into());
    ui.set_rule_error_text(st.ctrl.preview.rule_errors.join("；").into());
    ui.set_can_undo(st.ctrl.undo_history.can_undo());
    ui.set_has_selection(!st.ctrl.selected_ids.is_empty());
    ui.set_is_busy(st.ctrl.is_busy);
    ui.set_is_scanning(st.ctrl.is_scanning);
}
