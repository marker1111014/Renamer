use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::sorting::{SortCriterion, sort_entries};
use crate::validation::{ValidationIssue, path_dedup_key};

/// Per-file overrides for the batch rename pipeline.
///
/// Kept completely separate from [`FileEntry::enabled`] so disabling a file
/// and skipping individual rules can never conflict.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemOverrides {
    pub skip_strip: bool,
    pub skip_prefix: bool,
    pub skip_numbering: bool,
    pub custom_name: Option<String>,
}

/// A single file tracked in the batch list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub id: u64,
    pub path: PathBuf,
    pub orig_name: String,
    pub parent_dir: PathBuf,
    /// Whether this file participates in the rename batch.
    pub enabled: bool,
    pub overrides: ItemOverrides,
}

impl FileEntry {
    pub fn new(id: u64, path: PathBuf) -> Option<Self> {
        let orig_name = path.file_name()?.to_string_lossy().into_owned();
        let parent_dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        Some(Self {
            id,
            path,
            orig_name,
            parent_dir,
            enabled: true,
            overrides: ItemOverrides::default(),
        })
    }
}

/// Result record for a successfully renamed file (also used by Undo history).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenamedRecord {
    pub id: u64,
    pub orig_path: PathBuf,
    pub new_path: PathBuf,
    pub orig_name: String,
    pub new_name: String,
}

/// Ordered collection of files with deduplication and stable item IDs.
#[derive(Debug, Default)]
pub struct FileCollection {
    entries: Vec<FileEntry>,
    next_id: u64,
    case_insensitive: bool,
}

impl FileCollection {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            next_id: 1,
            case_insensitive: cfg!(windows),
        }
    }

    pub fn with_case_sensitivity(case_insensitive: bool) -> Self {
        Self {
            entries: Vec::new(),
            next_id: 1,
            case_insensitive,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &[FileEntry] {
        &self.entries
    }

    pub fn entries_mut(&mut self) -> &mut [FileEntry] {
        &mut self.entries
    }

    /// Adds existing files on disk, normalizing to absolute paths and skipping duplicates/directories.
    pub fn add_paths<I>(&mut self, paths: I) -> usize
    where
        I: IntoIterator<Item = PathBuf>,
    {
        self.add_paths_inner(paths, true)
    }

    /// Adds paths without requiring them to exist on disk (primarily for unit tests / virtual previews).
    pub fn add_paths_unchecked<I>(&mut self, paths: I) -> usize
    where
        I: IntoIterator<Item = PathBuf>,
    {
        self.add_paths_inner(paths, false)
    }

    fn add_paths_inner<I>(&mut self, paths: I, require_existing_file: bool) -> usize
    where
        I: IntoIterator<Item = PathBuf>,
    {
        let mut seen: HashSet<String> = self
            .entries
            .iter()
            .map(|e| path_dedup_key(&e.path, self.case_insensitive))
            .collect();

        let mut added = 0;
        for raw_path in paths {
            if require_existing_file && !raw_path.is_file() {
                continue;
            }
            let abs_path = std::path::absolute(&raw_path).unwrap_or(raw_path);
            let key = path_dedup_key(&abs_path, self.case_insensitive);
            if !seen.insert(key) {
                continue;
            }
            if let Some(entry) = FileEntry::new(self.next_id, abs_path) {
                self.next_id += 1;
                self.entries.push(entry);
                added += 1;
            }
        }
        added
    }

    pub fn remove_by_ids(&mut self, ids: &[u64]) -> usize {
        if ids.is_empty() {
            return 0;
        }
        let remove_set: HashSet<u64> = ids.iter().copied().collect();
        let before = self.entries.len();
        self.entries.retain(|e| !remove_set.contains(&e.id));
        before - self.entries.len()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Moves a single item from `from_index` to `to_index` (for drag-and-drop reordering).
    pub fn move_item(&mut self, from_index: usize, to_index: usize) -> bool {
        let len = self.entries.len();
        if from_index >= len || to_index >= len {
            return false;
        }
        if from_index == to_index {
            return true;
        }
        let item = self.entries.remove(from_index);
        self.entries.insert(to_index, item);
        true
    }

    pub fn set_enabled(&mut self, ids: &[u64], enabled: bool) {
        let id_set: HashSet<u64> = ids.iter().copied().collect();
        for entry in &mut self.entries {
            if id_set.contains(&entry.id) {
                entry.enabled = enabled;
            }
        }
    }

    pub fn set_skip_strip(&mut self, ids: &[u64], skip: bool) {
        let id_set: HashSet<u64> = ids.iter().copied().collect();
        for entry in &mut self.entries {
            if id_set.contains(&entry.id) {
                entry.overrides.skip_strip = skip;
            }
        }
    }

    pub fn set_skip_prefix(&mut self, ids: &[u64], skip: bool) {
        let id_set: HashSet<u64> = ids.iter().copied().collect();
        for entry in &mut self.entries {
            if id_set.contains(&entry.id) {
                entry.overrides.skip_prefix = skip;
            }
        }
    }

    pub fn set_skip_numbering(&mut self, ids: &[u64], skip: bool) {
        let id_set: HashSet<u64> = ids.iter().copied().collect();
        for entry in &mut self.entries {
            if id_set.contains(&entry.id) {
                entry.overrides.skip_numbering = skip;
            }
        }
    }

    pub fn set_custom_name(&mut self, id: u64, custom_name: Option<String>) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.overrides.custom_name = custom_name;
        }
    }

    pub fn sort(&mut self, criterion: SortCriterion) {
        sort_entries(&mut self.entries, criterion);
    }

    /// Updates entries in place after a successful rename or undo batch.
    pub fn apply_rename_results(&mut self, records: &[RenamedRecord]) {
        for record in records {
            if let Some(entry) = self
                .entries
                .iter_mut()
                .find(|e| e.id == record.id || e.path == record.orig_path)
            {
                entry.path = record.new_path.clone();
                entry.orig_name = record.new_name.clone();
                entry.parent_dir = record
                    .new_path
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_default();
                entry.overrides.custom_name = None;
            }
        }
    }
}

/// Preview state of an individual item in a batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewStatus {
    Unchanged,
    WillRename,
    Disabled,
    Invalid(ValidationIssue),
    InternalConflict,
}

/// Computed preview row for a [`FileEntry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewItem {
    pub id: u64,
    pub orig_path: PathBuf,
    pub orig_name: String,
    pub parent_display: String,
    pub new_name: String,
    pub new_path: PathBuf,
    pub enabled: bool,
    pub overrides: ItemOverrides,
    pub status: PreviewStatus,
}

impl PreviewItem {
    pub fn is_valid_actionable(&self) -> bool {
        self.enabled
            && self.new_name != self.orig_name
            && matches!(self.status, PreviewStatus::WillRename)
    }
}

/// Summary counts for a [`PreviewBatch`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PreviewSummary {
    pub total_count: usize,
    pub enabled_count: usize,
    pub will_rename_count: usize,
    pub unchanged_count: usize,
    pub disabled_count: usize,
    pub invalid_count: usize,
    pub conflict_count: usize,
}

impl PreviewSummary {
    pub fn has_blocking_issues(&self) -> bool {
        self.invalid_count > 0 || self.conflict_count > 0
    }
}

/// Complete batch preview output ready for rendering and transaction building.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PreviewBatch {
    pub items: Vec<PreviewItem>,
    pub summary: PreviewSummary,
    pub rule_errors: Vec<String>,
}
