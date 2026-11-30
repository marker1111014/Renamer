use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::CoreError;
use crate::model::{PreviewBatch, RenamedRecord};
use crate::validation::{conflict_key, split_stem_ext, validate_filename};

/// User decision when a target path already exists on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictChoice {
    Overwrite,
    OverwriteAll,
    Skip,
    SkipAll,
    Cancel,
}

/// Information passed to the UI when a target file conflict occurs on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictContext {
    pub id: u64,
    pub source_path: PathBuf,
    pub target_path: PathBuf,
    pub target_name: String,
}

/// Progress notification emitted during a rename transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgressUpdate {
    pub current: usize,
    pub total: usize,
    pub message: String,
}

/// An input entry for [`execute_rename`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameTransactionItem {
    pub id: u64,
    pub source_path: PathBuf,
    pub new_name: String,
}

/// A file skipped during transaction execution due to an on-disk conflict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedRecord {
    pub id: u64,
    pub source_path: PathBuf,
    pub target_name: String,
}

/// A file that encountered an error during transaction execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameErrorRecord {
    pub id: u64,
    pub source_path: PathBuf,
    pub target_name: String,
    pub reason: String,
}

/// Full outcome of a rename or undo transaction.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RenameResult {
    pub successes: Vec<RenamedRecord>,
    pub skipped: Vec<SkippedRecord>,
    pub errors: Vec<RenameErrorRecord>,
    pub warnings: Vec<String>,
    pub cancelled: bool,
    pub rolled_back: bool,
}

/// Abstraction for disposing of overwritten target backups after commit.
pub trait TrashSink {
    fn trash_file(&self, path: &Path) -> Result<(), String>;
}

/// Default production sink that moves overwritten backup files to the OS Recycle Bin / Trash.
#[derive(Debug, Default, Clone, Copy)]
pub struct OsTrashSink;

impl TrashSink for OsTrashSink {
    fn trash_file(&self, path: &Path) -> Result<(), String> {
        trash::delete(path).map_err(|e| e.to_string())
    }
}

/// Options controlling transaction execution.
pub struct TransactionOptions<'a> {
    pub case_insensitive_conflicts: bool,
    pub cancel: Option<&'a AtomicBool>,
    pub trash_sink: &'a dyn TrashSink,
}

impl<'a> TransactionOptions<'a> {
    pub fn with_trash(trash_sink: &'a dyn TrashSink) -> Self {
        Self {
            case_insensitive_conflicts: cfg!(windows),
            cancel: None,
            trash_sink,
        }
    }
}

/// A committed batch stored for Undo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoBatch {
    pub records: Vec<RenamedRecord>,
}

impl UndoBatch {
    /// Builds reverse transaction entries restoring `new_path` -> `orig_name`.
    pub fn build_undo_items(&self) -> Vec<RenameTransactionItem> {
        self.records
            .iter()
            .map(|r| RenameTransactionItem {
                id: r.id,
                source_path: r.new_path.clone(),
                new_name: r.orig_name.clone(),
            })
            .collect()
    }
}

/// Stack of completed rename batches supporting safe commit-on-success Undo.
#[derive(Debug, Default)]
pub struct UndoHistory {
    batches: Vec<UndoBatch>,
}

impl UndoHistory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, records: Vec<RenamedRecord>) {
        if !records.is_empty() {
            self.batches.push(UndoBatch { records });
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.batches.is_empty()
    }

    pub fn len(&self) -> usize {
        self.batches.len()
    }

    pub fn is_empty(&self) -> bool {
        self.batches.is_empty()
    }

    pub fn peek(&self) -> Option<&UndoBatch> {
        self.batches.last()
    }

    /// Pops the top batch only after an undo transaction actually succeeded.
    pub fn commit_pop(&mut self) -> Option<UndoBatch> {
        self.batches.pop()
    }

    pub fn clear(&mut self) {
        self.batches.clear();
    }
}

/// Extracts actionable rename items from a [`PreviewBatch`], rejecting invalid names or conflicts.
pub fn build_transaction_items(
    preview: &PreviewBatch,
) -> Result<Vec<RenameTransactionItem>, CoreError> {
    let invalid: Vec<(PathBuf, _)> = preview
        .items
        .iter()
        .filter_map(|item| {
            if let crate::model::PreviewStatus::Invalid(ref issue) = item.status {
                Some((item.orig_path.clone(), issue.clone()))
            } else {
                None
            }
        })
        .collect();
    if !invalid.is_empty() {
        return Err(CoreError::ValidationFailed(invalid));
    }

    let conflicts: Vec<PathBuf> = preview
        .items
        .iter()
        .filter_map(|item| {
            if matches!(item.status, crate::model::PreviewStatus::InternalConflict) {
                Some(item.new_path.clone())
            } else {
                None
            }
        })
        .collect();
    if !conflicts.is_empty() {
        return Err(CoreError::InternalConflicts(conflicts));
    }

    Ok(preview
        .items
        .iter()
        .filter(|item| item.is_valid_actionable())
        .map(|item| RenameTransactionItem {
            id: item.id,
            source_path: item.orig_path.clone(),
            new_name: item.new_name.clone(),
        })
        .collect())
}

/// Generates a collision-free temporary or backup path in the same directory as `file_path`.
pub fn generate_unique_path(
    file_path: &Path,
    prefix: &str,
    tag: &str,
    reserved: &HashSet<(PathBuf, String)>,
    case_insensitive: bool,
) -> PathBuf {
    let dir = file_path.parent().unwrap_or_else(|| Path::new(""));
    let filename = file_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (_, ext) = split_stem_ext(&filename);

    let first_name = format!("{prefix}{tag}{ext}");
    let first_candidate = dir.join(&first_name);
    let first_key = conflict_key(dir, &first_name, case_insensitive);
    if !reserved.contains(&first_key) && !first_candidate.try_exists().unwrap_or(true) {
        return first_candidate;
    }

    let mut counter = 1u64;
    loop {
        let alt_name = format!("{prefix}{tag}_{counter}{ext}");
        let candidate = dir.join(&alt_name);
        let key = conflict_key(dir, &alt_name, case_insensitive);
        if !reserved.contains(&key) && !candidate.try_exists().unwrap_or(true) {
            return candidate;
        }
        counter += 1;
    }
}

struct Phase1Moved {
    id: u64,
    source_path: PathBuf,
    orig_name: String,
    new_name: String,
    temp_path: PathBuf,
}

struct MovedFinal {
    id: u64,
    source_path: PathBuf,
    temp_path: PathBuf,
    target_path: PathBuf,
    orig_name: String,
    new_name: String,
}

/// Executes an atomic two-phase rename transaction using the OS Recycle Bin for overwrites.
pub fn execute_rename<F, P>(
    items: &[RenameTransactionItem],
    conflict_handler: F,
    progress_callback: P,
) -> Result<RenameResult, CoreError>
where
    F: FnMut(ConflictContext) -> ConflictChoice,
    P: FnMut(ProgressUpdate),
{
    let sink = OsTrashSink;
    let opts = TransactionOptions::with_trash(&sink);
    execute_rename_with_options(items, opts, conflict_handler, progress_callback)
}

/// Executes an atomic two-phase rename transaction with explicit [`TransactionOptions`].
pub fn execute_rename_with_options<F, P>(
    items: &[RenameTransactionItem],
    options: TransactionOptions<'_>,
    mut conflict_handler: F,
    mut progress_callback: P,
) -> Result<RenameResult, CoreError>
where
    F: FnMut(ConflictContext) -> ConflictChoice,
    P: FnMut(ProgressUpdate),
{
    let case_insensitive = options.case_insensitive_conflicts;

    // Filter out pure no-ops (exact byte-for-byte identical filename).
    let actionable: Vec<&RenameTransactionItem> = items
        .iter()
        .filter(|item| item.source_path.file_name() != Some(OsStr::new(&item.new_name)))
        .collect();

    if actionable.is_empty() {
        progress_callback(ProgressUpdate {
            current: 1,
            total: 1,
            message: "沒有需要變更的檔案".to_string(),
        });
        return Ok(RenameResult::default());
    }

    // Pre-flight 1: validate every target filename before touching disk.
    let mut invalid = Vec::new();
    for item in &actionable {
        if let Err(issue) = validate_filename(&item.new_name) {
            invalid.push((item.source_path.clone(), issue));
        }
    }
    if !invalid.is_empty() {
        return Err(CoreError::ValidationFailed(invalid));
    }

    // Pre-flight 2: block internal batch collisions before touching disk.
    let mut target_counts: HashMap<(PathBuf, String), usize> =
        HashMap::with_capacity(actionable.len());
    let mut reserved_keys: HashSet<(PathBuf, String)> =
        HashSet::with_capacity(actionable.len() * 3);

    for item in &actionable {
        let dir = item.source_path.parent().unwrap_or_else(|| Path::new(""));
        let key = conflict_key(dir, &item.new_name, case_insensitive);
        *target_counts.entry(key.clone()).or_insert(0) += 1;
        reserved_keys.insert(key);
        if let Some(orig_name) = item.source_path.file_name() {
            reserved_keys.insert(conflict_key(
                dir,
                &orig_name.to_string_lossy(),
                case_insensitive,
            ));
        }
    }

    let internal_conflicts: Vec<PathBuf> = actionable
        .iter()
        .filter_map(|item| {
            let dir = item.source_path.parent().unwrap_or_else(|| Path::new(""));
            let key = conflict_key(dir, &item.new_name, case_insensitive);
            if target_counts.get(&key).copied().unwrap_or(0) > 1 {
                Some(dir.join(&item.new_name))
            } else {
                None
            }
        })
        .collect();
    if !internal_conflicts.is_empty() {
        return Err(CoreError::InternalConflicts(internal_conflicts));
    }

    let total_steps = actionable.len() * 2;
    let mut result = RenameResult::default();
    let mut phase1_moved: Vec<Phase1Moved> = Vec::with_capacity(actionable.len());

    // ── Phase 1: Move every source file to a unique temporary path ────────────
    for (idx, item) in actionable.iter().enumerate() {
        if is_cancelled(options.cancel) {
            let rb_errors = rollback_all(&phase1_moved, &[], &[], &HashSet::new());
            return finish_cancelled(result, !phase1_moved.is_empty(), rb_errors);
        }

        let orig_name = item
            .source_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        progress_callback(ProgressUpdate {
            current: idx,
            total: total_steps,
            message: format!("準備暫存：{orig_name}"),
        });

        match item.source_path.try_exists() {
            Ok(true) => {}
            Ok(false) => {
                let rb_errors = rollback_all(&phase1_moved, &[], &[], &HashSet::new());
                result.errors.push(RenameErrorRecord {
                    id: item.id,
                    source_path: item.source_path.clone(),
                    target_name: item.new_name.clone(),
                    reason: "原始檔案不存在".to_string(),
                });
                return finish_failed(
                    result,
                    !phase1_moved.is_empty(),
                    "原始檔案不存在",
                    rb_errors,
                );
            }
            Err(e) => {
                let rb_errors = rollback_all(&phase1_moved, &[], &[], &HashSet::new());
                let reason = format!("無法存取原始檔案：{e}");
                result.errors.push(RenameErrorRecord {
                    id: item.id,
                    source_path: item.source_path.clone(),
                    target_name: item.new_name.clone(),
                    reason: reason.clone(),
                });
                return finish_failed(result, !phase1_moved.is_empty(), &reason, rb_errors);
            }
        }

        let tag = format!("{}_{}", std::process::id(), idx);
        let temp_path = generate_unique_path(
            &item.source_path,
            "__rename_tmp_",
            &tag,
            &reserved_keys,
            case_insensitive,
        );
        if let (Some(dir), Some(tmp_name)) = (temp_path.parent(), temp_path.file_name()) {
            reserved_keys.insert(conflict_key(
                dir,
                &tmp_name.to_string_lossy(),
                case_insensitive,
            ));
        }

        if let Err(e) = fs::rename(&item.source_path, &temp_path) {
            let rb_errors = rollback_all(&phase1_moved, &[], &[], &HashSet::new());
            let reason = format!("暫存失敗：{e}");
            result.errors.push(RenameErrorRecord {
                id: item.id,
                source_path: item.source_path.clone(),
                target_name: item.new_name.clone(),
                reason: reason.clone(),
            });
            return finish_failed(result, !phase1_moved.is_empty(), &reason, rb_errors);
        }

        phase1_moved.push(Phase1Moved {
            id: item.id,
            source_path: item.source_path.clone(),
            orig_name,
            new_name: item.new_name.clone(),
            temp_path,
        });
    }

    // ── Phase 2: Move temp paths to final targets with safe backup overwrite ──
    let mut moved_final: Vec<MovedFinal> = Vec::with_capacity(phase1_moved.len());
    let mut overwritten_backups: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut skipped_indices: HashSet<usize> = HashSet::new();
    let mut sticky_choice: Option<ConflictChoice> = None;

    for (idx, entry) in phase1_moved.iter().enumerate() {
        if is_cancelled(options.cancel) {
            let rb_errors = rollback_all(
                &phase1_moved,
                &moved_final,
                &overwritten_backups,
                &skipped_indices,
            );
            return finish_cancelled(result, true, rb_errors);
        }

        let step = actionable.len() + idx;
        progress_callback(ProgressUpdate {
            current: step,
            total: total_steps,
            message: format!("正在重新命名：{}", entry.new_name),
        });

        let parent_dir = entry.source_path.parent().unwrap_or_else(|| Path::new(""));
        let target_path = parent_dir.join(&entry.new_name);

        let target_exists = match target_path.try_exists() {
            Ok(exists) => exists,
            Err(e) => {
                let reason = format!("無法檢查目標路徑：{e}");
                let rb_errors = rollback_all(
                    &phase1_moved,
                    &moved_final,
                    &overwritten_backups,
                    &skipped_indices,
                );
                result.errors.push(RenameErrorRecord {
                    id: entry.id,
                    source_path: entry.source_path.clone(),
                    target_name: entry.new_name.clone(),
                    reason: reason.clone(),
                });
                return finish_failed(result, true, &reason, rb_errors);
            }
        };

        if target_exists {
            let choice = match sticky_choice {
                Some(ConflictChoice::OverwriteAll) => ConflictChoice::Overwrite,
                Some(ConflictChoice::SkipAll) => ConflictChoice::Skip,
                _ => {
                    let decision = conflict_handler(ConflictContext {
                        id: entry.id,
                        source_path: entry.source_path.clone(),
                        target_path: target_path.clone(),
                        target_name: entry.new_name.clone(),
                    });
                    match decision {
                        ConflictChoice::OverwriteAll => {
                            sticky_choice = Some(ConflictChoice::OverwriteAll);
                            ConflictChoice::Overwrite
                        }
                        ConflictChoice::SkipAll => {
                            sticky_choice = Some(ConflictChoice::SkipAll);
                            ConflictChoice::Skip
                        }
                        other => other,
                    }
                }
            };

            match choice {
                ConflictChoice::Cancel => {
                    let rb_errors = rollback_all(
                        &phase1_moved,
                        &moved_final,
                        &overwritten_backups,
                        &skipped_indices,
                    );
                    return finish_cancelled(result, true, rb_errors);
                }
                ConflictChoice::Skip | ConflictChoice::SkipAll => {
                    if entry.source_path.try_exists().unwrap_or(true) {
                        let reason = "略過還原衝突：原路徑已被同批次其他項目佔用".to_string();
                        let rb_errors = rollback_all(
                            &phase1_moved,
                            &moved_final,
                            &overwritten_backups,
                            &skipped_indices,
                        );
                        result.errors.push(RenameErrorRecord {
                            id: entry.id,
                            source_path: entry.source_path.clone(),
                            target_name: entry.new_name.clone(),
                            reason: reason.clone(),
                        });
                        return finish_failed(result, true, &reason, rb_errors);
                    }
                    if let Err(e) = fs::rename(&entry.temp_path, &entry.source_path) {
                        let reason = format!("略過還原失敗：{e}");
                        let rb_errors = rollback_all(
                            &phase1_moved,
                            &moved_final,
                            &overwritten_backups,
                            &skipped_indices,
                        );
                        result.errors.push(RenameErrorRecord {
                            id: entry.id,
                            source_path: entry.source_path.clone(),
                            target_name: entry.new_name.clone(),
                            reason: reason.clone(),
                        });
                        return finish_failed(result, true, &reason, rb_errors);
                    }
                    skipped_indices.insert(idx);
                    result.skipped.push(SkippedRecord {
                        id: entry.id,
                        source_path: entry.source_path.clone(),
                        target_name: entry.new_name.clone(),
                    });
                    continue;
                }
                ConflictChoice::Overwrite | ConflictChoice::OverwriteAll => {
                    // Move existing target aside into a reversible backup path instead of deleting.
                    let tag = format!("bak_{}_{}", std::process::id(), idx);
                    let backup_path = generate_unique_path(
                        &target_path,
                        "__rename_bak_",
                        &tag,
                        &reserved_keys,
                        case_insensitive,
                    );
                    if let (Some(dir), Some(bak_name)) =
                        (backup_path.parent(), backup_path.file_name())
                    {
                        reserved_keys.insert(conflict_key(
                            dir,
                            &bak_name.to_string_lossy(),
                            case_insensitive,
                        ));
                    }
                    if let Err(e) = fs::rename(&target_path, &backup_path) {
                        let reason = format!("無法備份並覆蓋既有檔案：{e}");
                        let rb_errors = rollback_all(
                            &phase1_moved,
                            &moved_final,
                            &overwritten_backups,
                            &skipped_indices,
                        );
                        result.errors.push(RenameErrorRecord {
                            id: entry.id,
                            source_path: entry.source_path.clone(),
                            target_name: entry.new_name.clone(),
                            reason: reason.clone(),
                        });
                        return finish_failed(result, true, &reason, rb_errors);
                    }
                    overwritten_backups.push((target_path.clone(), backup_path));
                }
            }
        }

        if let Err(e) = fs::rename(&entry.temp_path, &target_path) {
            let reason = format!("重新命名失敗：{e}");
            let rb_errors = rollback_all(
                &phase1_moved,
                &moved_final,
                &overwritten_backups,
                &skipped_indices,
            );
            result.errors.push(RenameErrorRecord {
                id: entry.id,
                source_path: entry.source_path.clone(),
                target_name: entry.new_name.clone(),
                reason: reason.clone(),
            });
            return finish_failed(result, true, &reason, rb_errors);
        }

        result.successes.push(RenamedRecord {
            id: entry.id,
            orig_path: entry.source_path.clone(),
            new_path: target_path.clone(),
            orig_name: entry.orig_name.clone(),
            new_name: entry.new_name.clone(),
        });
        moved_final.push(MovedFinal {
            id: entry.id,
            source_path: entry.source_path.clone(),
            temp_path: entry.temp_path.clone(),
            target_path,
            orig_name: entry.orig_name.clone(),
            new_name: entry.new_name.clone(),
        });
    }

    // ── Commit cleanup: send overwritten backups safely to OS Recycle Bin ─────
    for (orig_target, backup_path) in overwritten_backups {
        if let Err(err) = options.trash_sink.trash_file(&backup_path) {
            result.warnings.push(format!(
                "已覆蓋「{}」，但將舊檔移入資源回收桶失敗（備份保留於 {}）：{}",
                orig_target.display(),
                backup_path.display(),
                err
            ));
        }
    }

    progress_callback(ProgressUpdate {
        current: total_steps,
        total: total_steps,
        message: "完成".to_string(),
    });

    Ok(result)
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn finish_cancelled(
    mut result: RenameResult,
    rolled_back: bool,
    rb_errors: Vec<String>,
) -> Result<RenameResult, CoreError> {
    if !rb_errors.is_empty() {
        return Err(CoreError::RollbackFailed {
            reason: "作業已取消".to_string(),
            rollback_errors: rb_errors,
        });
    }
    result.successes.clear();
    result.skipped.clear();
    result.cancelled = true;
    result.rolled_back = rolled_back;
    Ok(result)
}

fn finish_failed(
    mut result: RenameResult,
    rolled_back: bool,
    reason: &str,
    rb_errors: Vec<String>,
) -> Result<RenameResult, CoreError> {
    if !rb_errors.is_empty() {
        return Err(CoreError::RollbackFailed {
            reason: reason.to_string(),
            rollback_errors: rb_errors,
        });
    }
    result.successes.clear();
    result.skipped.clear();
    result.rolled_back = rolled_back;
    Ok(result)
}

fn rollback_all(
    phase1_moved: &[Phase1Moved],
    moved_final: &[MovedFinal],
    overwritten_backups: &[(PathBuf, PathBuf)],
    skipped_indices: &HashSet<usize>,
) -> Vec<String> {
    let mut rollback_errors = Vec::new();

    // 1. Move finalized targets back to their temporary paths.
    for moved in moved_final.iter().rev() {
        if moved.target_path.exists()
            && let Err(e) = fs::rename(&moved.target_path, &moved.temp_path)
        {
            rollback_errors.push(format!(
                "還原 {} -> {} 失敗：{e}",
                moved.target_path.display(),
                moved.temp_path.display()
            ));
        }
        let _ = (
            &moved.id,
            &moved.source_path,
            &moved.orig_name,
            &moved.new_name,
        );
    }

    // 2. Restore any overwritten existing files from their reversible backups.
    for (orig_target, backup_path) in overwritten_backups.iter().rev() {
        if backup_path.exists()
            && !orig_target.exists()
            && let Err(e) = fs::rename(backup_path, orig_target)
        {
            rollback_errors.push(format!(
                "還原被覆蓋檔案 {} -> {} 失敗：{e}",
                backup_path.display(),
                orig_target.display()
            ));
        }
    }

    // 3. Move remaining temporary files back to their original paths.
    for (idx, entry) in phase1_moved.iter().enumerate().rev() {
        if skipped_indices.contains(&idx) {
            continue;
        }
        if entry.temp_path.exists()
            && !entry.source_path.exists()
            && let Err(e) = fs::rename(&entry.temp_path, &entry.source_path)
        {
            rollback_errors.push(format!(
                "還原暫存 {} -> {} 失敗：{e}",
                entry.temp_path.display(),
                entry.source_path.display()
            ));
        }
    }

    rollback_errors
}
