use std::cell::RefCell;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use renamer_core::{
    ClassicConfig, ConflictChoice, CoreError, FileCollection, RenameTransactionItem,
    TransactionOptions, TrashSink, UndoHistory, build_transaction_items, compute_previews,
    execute_rename_with_options, generate_unique_path,
};
use tempfile::TempDir;

struct RecordingTrashSink {
    trashed: RefCell<Vec<PathBuf>>,
}

impl RecordingTrashSink {
    fn new() -> Self {
        Self {
            trashed: RefCell::new(Vec::new()),
        }
    }
}

impl TrashSink for RecordingTrashSink {
    fn trash_file(&self, path: &Path) -> Result<(), String> {
        self.trashed.borrow_mut().push(path.to_path_buf());
        fs::remove_file(path).map_err(|e| e.to_string())
    }
}

#[test]
fn swap_and_cycle_renames_succeed_without_overwriting() {
    let tmp = TempDir::new().unwrap();
    let a = tmp.path().join("a.txt");
    let b = tmp.path().join("b.txt");
    let c = tmp.path().join("c.txt");
    File::create(&a).unwrap().write_all(b"alpha").unwrap();
    File::create(&b).unwrap().write_all(b"beta").unwrap();
    File::create(&c).unwrap().write_all(b"gamma").unwrap();

    let items = vec![
        RenameTransactionItem {
            id: 1,
            source_path: a.clone(),
            new_name: "b.txt".to_string(),
        },
        RenameTransactionItem {
            id: 2,
            source_path: b.clone(),
            new_name: "c.txt".to_string(),
        },
        RenameTransactionItem {
            id: 3,
            source_path: c.clone(),
            new_name: "a.txt".to_string(),
        },
    ];

    let sink = RecordingTrashSink::new();
    let res = execute_rename_with_options(
        &items,
        TransactionOptions::with_trash(&sink),
        |_| ConflictChoice::Cancel,
        |_| {},
    )
    .unwrap();

    assert_eq!(res.successes.len(), 3);
    assert_eq!(fs::read_to_string(&b).unwrap(), "alpha");
    assert_eq!(fs::read_to_string(&c).unwrap(), "beta");
    assert_eq!(fs::read_to_string(&a).unwrap(), "gamma");
}

#[test]
fn preflight_blocks_internal_conflict_and_invalid_names_before_touching_disk() {
    let tmp = TempDir::new().unwrap();
    let f1 = tmp.path().join("one.txt");
    let f2 = tmp.path().join("two.txt");
    File::create(&f1).unwrap().write_all(b"1").unwrap();
    File::create(&f2).unwrap().write_all(b"2").unwrap();

    let sink = RecordingTrashSink::new();
    let conflict_items = vec![
        RenameTransactionItem {
            id: 1,
            source_path: f1.clone(),
            new_name: "dup.txt".to_string(),
        },
        RenameTransactionItem {
            id: 2,
            source_path: f2.clone(),
            new_name: "DUP.txt".to_string(),
        },
    ];

    let mut opts = TransactionOptions::with_trash(&sink);
    opts.case_insensitive_conflicts = true;
    let err =
        execute_rename_with_options(&conflict_items, opts, |_| ConflictChoice::Overwrite, |_| {})
            .unwrap_err();
    assert!(matches!(err, CoreError::InternalConflicts(_)));
    assert!(f1.exists() && f2.exists());

    // Invalid filename also rejected before disk mutation.
    let invalid_items = vec![RenameTransactionItem {
        id: 1,
        source_path: f1.clone(),
        new_name: "CON.txt".to_string(),
    }];
    let err2 = execute_rename_with_options(
        &invalid_items,
        TransactionOptions::with_trash(&sink),
        |_| ConflictChoice::Skip,
        |_| {},
    )
    .unwrap_err();
    assert!(matches!(err2, CoreError::ValidationFailed(_)));
    assert!(f1.exists());
}

#[test]
fn overwrite_then_cancel_restores_both_sources_and_overwritten_target() {
    let tmp = TempDir::new().unwrap();
    let src1 = tmp.path().join("src1.txt");
    let src2 = tmp.path().join("src2.txt");
    let existing1 = tmp.path().join("existing1.txt");
    let existing2 = tmp.path().join("existing2.txt");

    File::create(&src1).unwrap().write_all(b"src1_new").unwrap();
    File::create(&src2).unwrap().write_all(b"src2_new").unwrap();
    File::create(&existing1)
        .unwrap()
        .write_all(b"existing1_precious")
        .unwrap();
    File::create(&existing2)
        .unwrap()
        .write_all(b"existing2_precious")
        .unwrap();

    let items = vec![
        RenameTransactionItem {
            id: 1,
            source_path: src1.clone(),
            new_name: "existing1.txt".to_string(),
        },
        RenameTransactionItem {
            id: 2,
            source_path: src2.clone(),
            new_name: "existing2.txt".to_string(),
        },
    ];

    let sink = RecordingTrashSink::new();
    let res = execute_rename_with_options(
        &items,
        TransactionOptions::with_trash(&sink),
        |ctx| {
            if ctx.target_name == "existing1.txt" {
                ConflictChoice::Overwrite
            } else {
                ConflictChoice::Cancel
            }
        },
        |_| {},
    )
    .unwrap();

    assert!(res.cancelled);
    assert!(res.rolled_back);
    assert!(res.successes.is_empty());
    // Overwritten target was NEVER sent to trash because the batch rolled back!
    assert!(sink.trashed.borrow().is_empty());

    assert_eq!(fs::read_to_string(&src1).unwrap(), "src1_new");
    assert_eq!(fs::read_to_string(&src2).unwrap(), "src2_new");
    assert_eq!(
        fs::read_to_string(&existing1).unwrap(),
        "existing1_precious"
    );
    assert_eq!(
        fs::read_to_string(&existing2).unwrap(),
        "existing2_precious"
    );
}

#[test]
fn overwrite_all_sends_backups_to_trash_only_after_commit() {
    let tmp = TempDir::new().unwrap();
    let src1 = tmp.path().join("a.txt");
    let src2 = tmp.path().join("b.txt");
    let ex1 = tmp.path().join("out1.txt");
    let ex2 = tmp.path().join("out2.txt");

    File::create(&src1).unwrap().write_all(b"new1").unwrap();
    File::create(&src2).unwrap().write_all(b"new2").unwrap();
    File::create(&ex1).unwrap().write_all(b"old1").unwrap();
    File::create(&ex2).unwrap().write_all(b"old2").unwrap();

    let items = vec![
        RenameTransactionItem {
            id: 1,
            source_path: src1.clone(),
            new_name: "out1.txt".to_string(),
        },
        RenameTransactionItem {
            id: 2,
            source_path: src2.clone(),
            new_name: "out2.txt".to_string(),
        },
    ];

    let sink = RecordingTrashSink::new();
    let mut prompt_count = 0;
    let res = execute_rename_with_options(
        &items,
        TransactionOptions::with_trash(&sink),
        |_| {
            prompt_count += 1;
            ConflictChoice::OverwriteAll
        },
        |_| {},
    )
    .unwrap();

    assert_eq!(prompt_count, 1);
    assert_eq!(res.successes.len(), 2);
    assert_eq!(sink.trashed.borrow().len(), 2);
    assert_eq!(fs::read_to_string(&ex1).unwrap(), "new1");
    assert_eq!(fs::read_to_string(&ex2).unwrap(), "new2");
    assert!(!src1.exists() && !src2.exists());
}

#[test]
fn skip_all_restores_sources_without_creating_temp_or_prefix_files() {
    let tmp = TempDir::new().unwrap();
    let src1 = tmp.path().join("a.txt");
    let src2 = tmp.path().join("b.txt");
    let ex1 = tmp.path().join("out1.txt");
    let ex2 = tmp.path().join("out2.txt");

    File::create(&src1).unwrap().write_all(b"orig_a").unwrap();
    File::create(&src2).unwrap().write_all(b"orig_b").unwrap();
    File::create(&ex1).unwrap().write_all(b"keep_1").unwrap();
    File::create(&ex2).unwrap().write_all(b"keep_2").unwrap();

    let items = vec![
        RenameTransactionItem {
            id: 1,
            source_path: src1.clone(),
            new_name: "out1.txt".to_string(),
        },
        RenameTransactionItem {
            id: 2,
            source_path: src2.clone(),
            new_name: "out2.txt".to_string(),
        },
    ];

    let sink = RecordingTrashSink::new();
    let mut prompt_count = 0;
    let res = execute_rename_with_options(
        &items,
        TransactionOptions::with_trash(&sink),
        |_| {
            prompt_count += 1;
            ConflictChoice::SkipAll
        },
        |_| {},
    )
    .unwrap();

    assert_eq!(prompt_count, 1);
    assert_eq!(res.skipped.len(), 2);
    assert!(res.successes.is_empty());
    assert_eq!(fs::read_to_string(&src1).unwrap(), "orig_a");
    assert_eq!(fs::read_to_string(&src2).unwrap(), "orig_b");
    assert_eq!(fs::read_to_string(&ex1).unwrap(), "keep_1");
    assert_eq!(fs::read_to_string(&ex2).unwrap(), "keep_2");
}

#[test]
fn phase1_missing_file_rolls_back_earlier_moved_files() {
    let tmp = TempDir::new().unwrap();
    let src1 = tmp.path().join("exists.txt");
    let missing = tmp.path().join("does_not_exist.txt");
    File::create(&src1).unwrap().write_all(b"safe").unwrap();

    let items = vec![
        RenameTransactionItem {
            id: 1,
            source_path: src1.clone(),
            new_name: "renamed.txt".to_string(),
        },
        RenameTransactionItem {
            id: 2,
            source_path: missing,
            new_name: "renamed2.txt".to_string(),
        },
    ];

    let sink = RecordingTrashSink::new();
    let res = execute_rename_with_options(
        &items,
        TransactionOptions::with_trash(&sink),
        |_| ConflictChoice::Cancel,
        |_| {},
    )
    .unwrap();

    assert_eq!(res.errors.len(), 1);
    assert!(res.rolled_back);
    assert!(res.successes.is_empty());
    assert_eq!(fs::read_to_string(&src1).unwrap(), "safe");
    assert!(!tmp.path().join("renamed.txt").exists());
}

#[test]
fn cancellation_flag_rolls_back_cleanly() {
    let tmp = TempDir::new().unwrap();
    let src1 = tmp.path().join("a.txt");
    let src2 = tmp.path().join("b.txt");
    File::create(&src1)
        .unwrap()
        .write_all(b"content_a")
        .unwrap();
    File::create(&src2)
        .unwrap()
        .write_all(b"content_b")
        .unwrap();

    let items = vec![
        RenameTransactionItem {
            id: 1,
            source_path: src1.clone(),
            new_name: "x.txt".to_string(),
        },
        RenameTransactionItem {
            id: 2,
            source_path: src2.clone(),
            new_name: "y.txt".to_string(),
        },
    ];

    let cancel = AtomicBool::new(false);
    let sink = RecordingTrashSink::new();
    let mut progress_msgs = Vec::new();

    let res = execute_rename_with_options(
        &items,
        TransactionOptions {
            case_insensitive_conflicts: cfg!(windows),
            cancel: Some(&cancel),
            trash_sink: &sink,
        },
        |_| ConflictChoice::Cancel,
        |p| {
            if p.current == 2 {
                // Trigger cancel right as Phase 2 starts.
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            progress_msgs.push(p);
        },
    )
    .unwrap();

    assert!(res.cancelled);
    assert!(res.rolled_back);
    assert_eq!(fs::read_to_string(&src1).unwrap(), "content_a");
    assert_eq!(fs::read_to_string(&src2).unwrap(), "content_b");
    assert!(!tmp.path().join("x.txt").exists());
}

#[test]
fn undo_history_commits_pop_only_after_success() {
    let tmp = TempDir::new().unwrap();
    let f1 = tmp.path().join("doc1.txt");
    let f2 = tmp.path().join("doc2.txt");
    File::create(&f1).unwrap().write_all(b"d1").unwrap();
    File::create(&f2).unwrap().write_all(b"d2").unwrap();

    let mut col = FileCollection::new();
    col.add_paths([f1.clone(), f2.clone()]);
    let cfg = ClassicConfig {
        prefix: "NEW_".to_string(),
        ..Default::default()
    };
    let preview = compute_previews(col.entries(), &cfg.to_pipeline());
    let tx_items = build_transaction_items(&preview).unwrap();

    let sink = RecordingTrashSink::new();
    let res = execute_rename_with_options(
        &tx_items,
        TransactionOptions::with_trash(&sink),
        |_| ConflictChoice::Cancel,
        |_| {},
    )
    .unwrap();
    assert_eq!(res.successes.len(), 2);
    col.apply_rename_results(&res.successes);

    let mut undo_history = UndoHistory::new();
    undo_history.push(res.successes);
    assert!(undo_history.can_undo());

    // Simulate a conflict on Undo where user cancels -> undo batch must NOT be lost!
    let new_f1 = tmp.path().join("NEW_01doc1.txt");
    let new_f2 = tmp.path().join("NEW_02doc2.txt");
    assert!(new_f1.exists() && new_f2.exists());
    File::create(&f1).unwrap().write_all(b"blocker").unwrap();

    let undo_items = undo_history.peek().unwrap().build_undo_items();
    let undo_cancel = execute_rename_with_options(
        &undo_items,
        TransactionOptions::with_trash(&sink),
        |_| ConflictChoice::Cancel,
        |_| {},
    )
    .unwrap();
    assert!(undo_cancel.cancelled);
    assert_eq!(undo_history.len(), 1); // Still intact!

    // Remove blocker and execute real Undo + commit_pop.
    fs::remove_file(&f1).unwrap();
    let undo_ok = execute_rename_with_options(
        &undo_items,
        TransactionOptions::with_trash(&sink),
        |_| ConflictChoice::Cancel,
        |_| {},
    )
    .unwrap();
    assert_eq!(undo_ok.successes.len(), 2);
    undo_history.commit_pop();
    assert!(!undo_history.can_undo());

    assert_eq!(fs::read_to_string(&f1).unwrap(), "d1");
    assert_eq!(fs::read_to_string(&f2).unwrap(), "d2");
}

#[test]
fn generate_unique_path_avoids_disk_and_reserved_collisions() {
    let tmp = TempDir::new().unwrap();
    let existing_tmp = tmp.path().join("__rename_tmp_0.txt");
    File::create(&existing_tmp).unwrap();

    let mut reserved = HashSet::new();
    reserved.insert((tmp.path().to_path_buf(), "__rename_tmp_0_1.txt".to_string()));

    let src = tmp.path().join("photo.txt");
    let unique = generate_unique_path(&src, "__rename_tmp_", "0", &reserved, false);
    assert_eq!(unique, tmp.path().join("__rename_tmp_0_2.txt"));
}
