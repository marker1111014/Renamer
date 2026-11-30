use std::collections::HashSet;
use std::path::PathBuf;

use renamer_core::{
    CoreError, FileCollection, PreviewBatch, PreviewStatus, RenameResult, RenameTransactionItem,
    SortCriterion, UndoHistory, build_transaction_items, compute_previews,
};

use crate::config::{AppSettings, RuleMode, SavedPreset};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutcomeReport {
    pub title: String,
    pub summary: String,
    pub errors: Vec<(String, String)>,
    pub warnings: Vec<String>,
}

#[derive(Debug)]
pub struct GuiController {
    pub collection: FileCollection,
    pub selected_ids: HashSet<u64>,
    pub anchor_index: Option<usize>,
    pub settings: AppSettings,
    pub undo_history: UndoHistory,
    pub preview: PreviewBatch,
    /// Displays completed state right after rename/undo instead of immediately re-applying rules.
    pub post_action_banner: Option<String>,
    pub is_busy: bool,
    pub is_scanning: bool,
}

impl Default for GuiController {
    fn default() -> Self {
        Self::new(AppSettings::default())
    }
}

impl GuiController {
    pub fn new(settings: AppSettings) -> Self {
        Self {
            collection: FileCollection::new(),
            selected_ids: HashSet::new(),
            anchor_index: None,
            settings,
            undo_history: UndoHistory::new(),
            preview: PreviewBatch::default(),
            post_action_banner: None,
            is_busy: false,
            is_scanning: false,
        }
    }

    pub fn recompute_preview(&mut self) {
        let pipeline = self.settings.active_pipeline();
        self.preview = compute_previews(self.collection.entries(), &pipeline);
    }

    pub fn invalidate_post_action_and_recompute(&mut self) {
        self.post_action_banner = None;
        self.recompute_preview();
    }

    pub fn add_paths(&mut self, paths: Vec<PathBuf>) -> usize {
        let added = self.collection.add_paths(paths);
        if added > 0 {
            self.post_action_banner = None;
            self.recompute_preview();
        }
        added
    }

    pub fn add_paths_unchecked(&mut self, paths: Vec<PathBuf>) -> usize {
        let added = self.collection.add_paths_unchecked(paths);
        if added > 0 {
            self.post_action_banner = None;
            self.recompute_preview();
        }
        added
    }

    pub fn remove_selected(&mut self) -> usize {
        if self.selected_ids.is_empty() {
            return 0;
        }
        let ids: Vec<u64> = self.selected_ids.iter().copied().collect();
        let removed = self.collection.remove_by_ids(&ids);
        self.selected_ids.clear();
        self.anchor_index = None;
        if removed > 0 {
            self.post_action_banner = None;
            self.recompute_preview();
        }
        removed
    }

    pub fn clear_all(&mut self) {
        self.collection.clear();
        self.selected_ids.clear();
        self.anchor_index = None;
        self.post_action_banner = None;
        self.recompute_preview();
    }

    pub fn click_row(&mut self, index: usize, ctrl: bool, shift: bool) {
        let entries = self.collection.entries();
        if index >= entries.len() {
            return;
        }
        let clicked_id = entries[index].id;

        if shift {
            let anchor = self.anchor_index.unwrap_or(index).min(entries.len() - 1);
            if !ctrl {
                self.selected_ids.clear();
            }
            let (lo, hi) = if anchor <= index {
                (anchor, index)
            } else {
                (index, anchor)
            };
            for entry in &entries[lo..=hi] {
                self.selected_ids.insert(entry.id);
            }
        } else if ctrl {
            if !self.selected_ids.remove(&clicked_id) {
                self.selected_ids.insert(clicked_id);
            }
            self.anchor_index = Some(index);
        } else {
            self.selected_ids.clear();
            self.selected_ids.insert(clicked_id);
            self.anchor_index = Some(index);
        }
    }

    pub fn select_all(&mut self) {
        self.selected_ids = self.collection.entries().iter().map(|e| e.id).collect();
        if !self.collection.is_empty() {
            self.anchor_index = Some(0);
        }
    }

    pub fn move_row(&mut self, from_index: usize, to_index: usize) -> bool {
        if self.collection.move_item(from_index, to_index) {
            self.anchor_index = Some(to_index);
            self.post_action_banner = None;
            self.recompute_preview();
            true
        } else {
            false
        }
    }

    pub fn move_selected_up(&mut self) -> bool {
        let len = self.collection.len();
        if len <= 1 || self.selected_ids.is_empty() {
            return false;
        }
        let mut moved = false;
        for i in 1..len {
            let cur_id = self.collection.entries()[i].id;
            let prev_id = self.collection.entries()[i - 1].id;
            if self.selected_ids.contains(&cur_id) && !self.selected_ids.contains(&prev_id) {
                self.collection.move_item(i, i - 1);
                moved = true;
            }
        }
        if moved {
            self.post_action_banner = None;
            self.recompute_preview();
        }
        moved
    }

    pub fn move_selected_down(&mut self) -> bool {
        let len = self.collection.len();
        if len <= 1 || self.selected_ids.is_empty() {
            return false;
        }
        let mut moved = false;
        for i in (0..len - 1).rev() {
            let cur_id = self.collection.entries()[i].id;
            let next_id = self.collection.entries()[i + 1].id;
            if self.selected_ids.contains(&cur_id) && !self.selected_ids.contains(&next_id) {
                self.collection.move_item(i, i + 1);
                moved = true;
            }
        }
        if moved {
            self.post_action_banner = None;
            self.recompute_preview();
        }
        moved
    }

    fn target_ids_for_item(&self, target_id: u64) -> Vec<u64> {
        if self.selected_ids.contains(&target_id) && !self.selected_ids.is_empty() {
            self.selected_ids.iter().copied().collect()
        } else {
            vec![target_id]
        }
    }

    pub fn toggle_row_enabled(&mut self, id: u64) {
        let Some(current) = self
            .collection
            .entries()
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.enabled)
        else {
            return;
        };
        let ids = self.target_ids_for_item(id);
        self.collection.set_enabled(&ids, !current);
        self.post_action_banner = None;
        self.recompute_preview();
    }

    pub fn toggle_apply_prefix(&mut self, id: u64) {
        let Some(currently_skip) = self
            .collection
            .entries()
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.overrides.skip_prefix)
        else {
            return;
        };
        let ids = self.target_ids_for_item(id);
        self.collection.set_skip_prefix(&ids, !currently_skip);
        self.post_action_banner = None;
        self.recompute_preview();
    }

    pub fn toggle_apply_strip(&mut self, id: u64) {
        let Some(currently_skip) = self
            .collection
            .entries()
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.overrides.skip_strip)
        else {
            return;
        };
        let ids = self.target_ids_for_item(id);
        self.collection.set_skip_strip(&ids, !currently_skip);
        self.post_action_banner = None;
        self.recompute_preview();
    }

    pub fn toggle_apply_numbering(&mut self, id: u64) {
        let Some(currently_skip) = self
            .collection
            .entries()
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.overrides.skip_numbering)
        else {
            return;
        };
        let ids = self.target_ids_for_item(id);
        self.collection.set_skip_numbering(&ids, !currently_skip);
        self.post_action_banner = None;
        self.recompute_preview();
    }

    pub fn set_custom_name(&mut self, id: u64, custom_name: Option<String>) {
        let normalized = custom_name.filter(|s| !s.is_empty());
        self.collection.set_custom_name(id, normalized);
        self.post_action_banner = None;
        self.recompute_preview();
    }

    pub fn sort(&mut self, criterion: SortCriterion) {
        self.collection.sort(criterion);
        self.post_action_banner = None;
        self.recompute_preview();
    }

    pub fn prepare_transaction(&mut self) -> Result<Vec<RenameTransactionItem>, CoreError> {
        self.post_action_banner = None;
        self.recompute_preview();
        build_transaction_items(&self.preview)
    }

    pub fn apply_rename_outcome(
        &mut self,
        outcome: Result<RenameResult, CoreError>,
        is_undo: bool,
    ) -> OutcomeReport {
        self.is_busy = false;
        self.is_scanning = false;

        match outcome {
            Err(err) => OutcomeReport {
                title: if is_undo {
                    "復原失敗".into()
                } else {
                    "重新命名失敗".into()
                },
                summary: err.to_string(),
                errors: Vec::new(),
                warnings: Vec::new(),
            },
            Ok(result) => {
                if !result.successes.is_empty() {
                    self.collection.apply_rename_results(&result.successes);
                    if is_undo {
                        self.undo_history.commit_pop();
                    } else {
                        self.undo_history.push(result.successes.clone());
                    }
                }

                let errors: Vec<(String, String)> = result
                    .errors
                    .iter()
                    .map(|e| (e.source_path.display().to_string(), e.reason.clone()))
                    .collect();

                let title = if result.cancelled {
                    "作業已取消".to_string()
                } else if !errors.is_empty() {
                    if is_undo {
                        "復原失敗並已回滾".to_string()
                    } else {
                        "重新命名失敗並已回滾".to_string()
                    }
                } else if is_undo {
                    "復原完成".to_string()
                } else {
                    "完成".to_string()
                };

                let summary = if result.cancelled {
                    if result.rolled_back {
                        "作業已取消，所有受影響的檔案與舊檔皆已安全還原。".to_string()
                    } else {
                        "作業已取消。".to_string()
                    }
                } else if !errors.is_empty() {
                    if result.rolled_back {
                        format!(
                            "發生 {} 個錯誤，為確保資料安全，整批操作已完整回滾。",
                            errors.len()
                        )
                    } else {
                        format!("發生 {} 個錯誤。", errors.len())
                    }
                } else if is_undo {
                    format!("已成功還原 {} 個檔案名稱！", result.successes.len())
                } else {
                    let mut parts = vec![format!("成功重新命名 {} 個檔案", result.successes.len())];
                    if !result.skipped.is_empty() {
                        parts.push(format!("{} 個跳過", result.skipped.len()));
                    }
                    parts.join("，")
                };

                if !result.successes.is_empty() && errors.is_empty() && !result.cancelled {
                    self.post_action_banner = Some(format!(
                        "✅ {summary}（調整任意規則或順序後即可進行下一批預覽）"
                    ));
                }

                self.recompute_preview();

                OutcomeReport {
                    title,
                    summary,
                    errors,
                    warnings: result.warnings,
                }
            }
        }
    }

    pub fn save_preset(&mut self, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let preset = SavedPreset {
            name: trimmed.to_string(),
            mode: self.settings.mode,
            classic: self.settings.classic.clone(),
            pipeline: self.settings.pipeline.clone(),
        };
        if let Some(existing) = self.settings.presets.iter_mut().find(|p| p.name == trimmed) {
            *existing = preset;
        } else {
            self.settings.presets.push(preset);
        }
        true
    }

    pub fn apply_preset(&mut self, name: &str) -> bool {
        let Some(preset) = self
            .settings
            .presets
            .iter()
            .find(|p| p.name == name)
            .cloned()
        else {
            return false;
        };
        self.settings.mode = preset.mode;
        self.settings.classic = preset.classic;
        self.settings.pipeline = preset.pipeline;
        self.post_action_banner = None;
        self.recompute_preview();
        true
    }

    pub fn delete_preset(&mut self, name: &str) -> bool {
        let before = self.settings.presets.len();
        self.settings.presets.retain(|p| p.name != name);
        self.settings.presets.len() != before
    }

    pub fn status_text(&self) -> String {
        if let Some(banner) = &self.post_action_banner {
            return banner.clone();
        }
        let total = self.collection.len();
        if total == 0 {
            return "尚未加入任何檔案 — 可點擊上方按鈕或從檔案總管拖曳檔案／資料夾".to_string();
        }

        let s = &self.preview.summary;
        let mut parts = vec![format!("已加入 {total} 個檔案")];
        if s.will_rename_count > 0 {
            parts.push(format!("{} 個將被變更", s.will_rename_count));
        }
        if s.disabled_count > 0 {
            parts.push(format!("{} 個已停用", s.disabled_count));
        }
        if s.invalid_count > 0 {
            parts.push(format!("❌ {} 個檔名不合法！", s.invalid_count));
        } else if s.conflict_count > 0 {
            parts.push(format!("⚠ 偵測到 {} 個新檔名重複衝突！", s.conflict_count));
        } else if s.will_rename_count == 0 {
            parts.push("目前規則不會變更任何檔名".to_string());
        } else {
            let mode_label = match self.settings.mode {
                RuleMode::Classic => "簡易模式",
                RuleMode::Pipeline => "進階管線",
            };
            parts.push(format!("{mode_label}就緒，確認後點擊「開始重新命名」"));
        }

        parts.join("  |  ")
    }

    pub fn effective_row_display(
        &self,
        item: &renamer_core::PreviewItem,
    ) -> (String, bool, bool, bool, String) {
        if self.post_action_banner.is_some() {
            return (item.orig_name.clone(), false, false, false, String::new());
        }
        match &item.status {
            PreviewStatus::WillRename => (item.new_name.clone(), true, false, false, String::new()),
            PreviewStatus::Unchanged | PreviewStatus::Disabled => {
                (item.new_name.clone(), false, false, false, String::new())
            }
            PreviewStatus::InternalConflict => (
                item.new_name.clone(),
                false,
                true,
                false,
                "同目錄下新檔名重複".to_string(),
            ),
            PreviewStatus::Invalid(issue) => {
                (item.new_name.clone(), false, false, true, issue.to_string())
            }
        }
    }
}
