use std::fs::File;
use std::io::Write;
use std::path::Path;

use renamer_core::{
    ConflictChoice, CoreError, TransactionOptions, TrashSink, execute_rename_with_options,
};
use renamer_gui::config::{
    AppSettings, PipelineFormState, RuleMode, load_settings_from_path, save_settings_to_path,
};
use renamer_gui::controller::GuiController;
use tempfile::TempDir;

struct TestTrashSink;
impl TrashSink for TestTrashSink {
    fn trash_file(&self, path: &Path) -> Result<(), String> {
        std::fs::remove_file(path).map_err(|e| e.to_string())
    }
}

#[test]
fn selection_shift_ctrl_and_batch_toggles() {
    let mut ctrl = GuiController::default();
    ctrl.add_paths_unchecked(vec![
        Path::new("dir/a.txt").to_path_buf(),
        Path::new("dir/b.txt").to_path_buf(),
        Path::new("dir/c.txt").to_path_buf(),
        Path::new("dir/d.txt").to_path_buf(),
    ]);

    // Click row 1, then Shift+Click row 3 => selects 1, 2, 3
    ctrl.click_row(1, false, false);
    ctrl.click_row(3, false, true);
    assert_eq!(ctrl.selected_ids.len(), 3);
    assert!(!ctrl.selected_ids.contains(&ctrl.collection.entries()[0].id));

    // Ctrl+Click row 2 => deselects row 2
    ctrl.click_row(2, true, false);
    assert_eq!(ctrl.selected_ids.len(), 2);

    // Batch toggle skip_prefix on selected rows (1 and 3)
    let id1 = ctrl.collection.entries()[1].id;
    ctrl.toggle_apply_prefix(id1);
    assert!(!ctrl.collection.entries()[0].overrides.skip_prefix);
    assert!(ctrl.collection.entries()[1].overrides.skip_prefix);
    assert!(!ctrl.collection.entries()[2].overrides.skip_prefix);
    assert!(ctrl.collection.entries()[3].overrides.skip_prefix);

    // Move selected rows up
    assert!(ctrl.move_selected_up());
    let names: Vec<_> = ctrl
        .collection
        .entries()
        .iter()
        .map(|e| e.orig_name.as_str())
        .collect();
    assert_eq!(names, vec!["b.txt", "a.txt", "d.txt", "c.txt"]);
}

#[test]
fn post_rename_banner_prevents_misleading_double_preview_until_edited() {
    let tmp = TempDir::new().unwrap();
    let f1 = tmp.path().join("photo.jpg");
    File::create(&f1).unwrap().write_all(b"img").unwrap();

    let mut ctrl = GuiController::default();
    ctrl.settings.classic.prefix = "IMG_".to_string();
    ctrl.add_paths(vec![f1]);
    assert_eq!(ctrl.preview.items[0].new_name, "IMG_01photo.jpg");

    let tx_items = ctrl.prepare_transaction().unwrap();
    let res = execute_rename_with_options(
        &tx_items,
        TransactionOptions::with_trash(&TestTrashSink),
        |_| ConflictChoice::Cancel,
        |_| {},
    );
    let report = ctrl.apply_rename_outcome(res, false);
    assert_eq!(report.title, "完成");
    assert!(ctrl.post_action_banner.is_some());

    // Immediately after rename, effective row display must NOT show IMG_01IMG_01photo.jpg
    let (display_name, is_changed, _, _, _) = ctrl.effective_row_display(&ctrl.preview.items[0]);
    assert_eq!(display_name, "IMG_01photo.jpg");
    assert!(!is_changed);

    // Once user modifies a rule, live preview resumes on the new filename
    ctrl.settings.classic.prefix = "NEXT_".to_string();
    ctrl.invalidate_post_action_and_recompute();
    let (next_display, next_changed, _, _, _) = ctrl.effective_row_display(&ctrl.preview.items[0]);
    assert_eq!(next_display, "NEXT_01IMG_01photo.jpg");
    assert!(next_changed);
}

#[test]
fn settings_and_presets_roundtrip_json() {
    let tmp = TempDir::new().unwrap();
    let cfg_path = tmp.path().join("nested").join("settings.json");

    let mut ctrl = GuiController::default();
    ctrl.settings.mode = RuleMode::Pipeline;
    ctrl.settings.extensions_filter = " .JPG , png ; webp ".to_string();
    ctrl.settings.pipeline = PipelineFormState {
        find_replace_enabled: true,
        find_text: "IMG_".to_string(),
        replace_text: "TRIP_".to_string(),
        case_mode: 1,
        ext_mode: 1,
        ..Default::default()
    };
    assert!(ctrl.save_preset("旅遊照片"));
    save_settings_to_path(&cfg_path, &ctrl.settings).unwrap();

    let loaded: AppSettings = load_settings_from_path(&cfg_path);
    assert_eq!(loaded.mode, RuleMode::Pipeline);
    assert_eq!(loaded.presets.len(), 1);
    assert_eq!(loaded.presets[0].name, "旅遊照片");
    assert_eq!(
        loaded.scan_options().extensions_filter,
        vec!["jpg", "png", "webp"]
    );

    let mut ctrl2 = GuiController::new(loaded);
    ctrl2.settings.mode = RuleMode::Classic;
    assert!(ctrl2.apply_preset("旅遊照片"));
    assert_eq!(ctrl2.settings.mode, RuleMode::Pipeline);
    assert_eq!(ctrl2.settings.pipeline.find_text, "IMG_");
    assert!(ctrl2.delete_preset("旅遊照片"));
    assert!(ctrl2.settings.presets.is_empty());
}

#[test]
fn apply_rename_outcome_handles_core_error_cleanly() {
    let mut ctrl = GuiController::default();
    let report = ctrl.apply_rename_outcome(Err(CoreError::Cancelled), true);
    assert_eq!(report.title, "復原失敗");
    assert!(!ctrl.is_busy);
}

#[test]
fn traditional_chinese_font_fallback_covers_ui_glyphs() {
    use renamer_gui::fonts::build_cjk_prioritized_collection;
    use slint::fontique_012::fontique::{
        FallbackKey, GenericFamily, QueryFamily, QueryStatus, Script,
    };

    let mut collection = build_cjk_prioritized_collection();
    let mut source_cache = Default::default();

    // Ensure SystemUi and Han fallback include at least one font when system fonts exist.
    let sys_count = collection.generic_families(GenericFamily::SystemUi).count();
    let hani = Script::from_bytes(*b"Hani");
    let fb_count = collection
        .fallback_families(FallbackKey::new(hani, None))
        .count();

    if collection.family_names().next().is_some() {
        assert!(sys_count > 0);
        assert!(fb_count > 0);

        let installed_families: Vec<String> =
            collection.family_names().map(str::to_owned).collect();
        let has_tc_system_font = {
            let mut probe = collection.query(&mut source_cache);
            probe.set_families(
                installed_families
                    .iter()
                    .map(|name| QueryFamily::from(name.as_str())),
            );
            let mut found = false;
            probe.matches_with(|font| {
                if let Some(charmap) = font.charmap()
                    && charmap.map('檔').is_some_and(|gid| gid != 0)
                {
                    found = true;
                    QueryStatus::Stop
                } else {
                    QueryStatus::Continue
                }
            });
            found
        };

        if !has_tc_system_font {
            return;
        }

        let sample_chars = "檔案預覽重新命名設定編號篩選遞迴復原略前置清除覆蓋資源回收桶";
        for ch in sample_chars.chars() {
            let mut query = collection.query(&mut source_cache);
            query.set_families([
                QueryFamily::Generic(GenericFamily::SystemUi),
                QueryFamily::Generic(GenericFamily::SansSerif),
            ]);
            query.set_fallbacks(FallbackKey::new(hani, None));

            let mut matched = false;
            query.matches_with(|font| {
                if let Some(charmap) = font.charmap()
                    && charmap.map(ch).is_some_and(|gid| gid != 0)
                {
                    matched = true;
                    QueryStatus::Stop
                } else {
                    QueryStatus::Continue
                }
            });
            assert!(
                matched,
                "Expected prioritized font stack to provide glyph for '{ch}' (U+{:04X})",
                ch as u32
            );
        }
    }
}
