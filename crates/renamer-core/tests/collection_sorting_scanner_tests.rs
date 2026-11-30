use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::thread;
use std::time::Duration;

use renamer_core::{
    FileCollection, RenamedRecord, ScanOptions, SortCriterion, collect_paths, natural_cmp,
};
use tempfile::TempDir;

#[test]
fn natural_cmp_orders_numbers_and_huge_digits_correctly() {
    let mut names = vec!["file10.txt", "file2.txt", "file1.txt", "file20.txt"];
    names.sort_by(|a, b| natural_cmp(a, b));
    assert_eq!(
        names,
        vec!["file1.txt", "file2.txt", "file10.txt", "file20.txt"]
    );

    // Arbitrarily large integers beyond u64::MAX must not overflow or panic.
    let huge_a = "img_999999999999999999999999999999.jpg";
    let huge_b = "img_1000000000000000000000000000000.jpg";
    assert_eq!(natural_cmp(huge_a, huge_b), Ordering::Less);
}

#[test]
fn file_collection_dedup_move_remove_and_apply_results() {
    let tmp = TempDir::new().unwrap();
    let f1 = tmp.path().join("a.txt");
    let f2 = tmp.path().join("b.txt");
    let f3 = tmp.path().join("c.txt");
    let subdir = tmp.path().join("folder");
    fs::create_dir(&subdir).unwrap();
    File::create(&f1).unwrap();
    File::create(&f2).unwrap();
    File::create(&f3).unwrap();

    let mut col = FileCollection::new();
    // Adding directory directly is ignored by add_paths; duplicate file is deduplicated.
    let added = col.add_paths([f1.clone(), subdir, f1.clone(), f2.clone(), f3.clone()]);
    assert_eq!(added, 3);
    assert_eq!(col.len(), 3);

    // Move item 2 -> 0: [c, a, b]
    assert!(col.move_item(2, 0));
    let names: Vec<_> = col.entries().iter().map(|e| e.orig_name.as_str()).collect();
    assert_eq!(names, vec!["c.txt", "a.txt", "b.txt"]);

    let id_a = col.entries()[1].id;
    col.apply_rename_results(&[RenamedRecord {
        id: id_a,
        orig_path: f1.clone(),
        new_path: tmp.path().join("renamed_a.txt"),
        orig_name: "a.txt".to_string(),
        new_name: "renamed_a.txt".to_string(),
    }]);
    assert_eq!(col.entries()[1].orig_name, "renamed_a.txt");

    let id_c = col.entries()[0].id;
    assert_eq!(col.remove_by_ids(&[id_c]), 1);
    assert_eq!(col.len(), 2);
}

#[test]
fn sorting_by_extension_size_and_mtime() {
    let tmp = TempDir::new().unwrap();
    let p_small = tmp.path().join("b.txt");
    let p_large = tmp.path().join("a.jpg");
    let p_mid = tmp.path().join("c.png");

    File::create(&p_small).unwrap().write_all(b"1").unwrap();
    thread::sleep(Duration::from_millis(15));
    File::create(&p_mid).unwrap().write_all(b"12345").unwrap();
    thread::sleep(Duration::from_millis(15));
    File::create(&p_large)
        .unwrap()
        .write_all(b"1234567890")
        .unwrap();

    let mut col = FileCollection::new();
    col.add_paths([p_small, p_large, p_mid]);

    col.sort(SortCriterion::ExtensionAsc);
    let exts: Vec<_> = col.entries().iter().map(|e| e.orig_name.as_str()).collect();
    assert_eq!(exts, vec!["a.jpg", "c.png", "b.txt"]);

    col.sort(SortCriterion::SizeAsc);
    let by_size: Vec<_> = col.entries().iter().map(|e| e.orig_name.as_str()).collect();
    assert_eq!(by_size, vec!["b.txt", "c.png", "a.jpg"]);

    col.sort(SortCriterion::ModifiedDesc);
    let by_mtime: Vec<_> = col.entries().iter().map(|e| e.orig_name.as_str()).collect();
    assert_eq!(by_mtime, vec!["a.jpg", "c.png", "b.txt"]);
}

#[test]
fn scanner_filters_hidden_system_junk_extensions_and_respects_cancel() {
    let tmp = TempDir::new().unwrap();
    let sub = tmp.path().join("sub");
    let hidden_dir = tmp.path().join(".git");
    fs::create_dir_all(&sub).unwrap();
    fs::create_dir_all(&hidden_dir).unwrap();

    File::create(tmp.path().join("photo1.jpg")).unwrap();
    File::create(tmp.path().join("photo2.PNG")).unwrap();
    File::create(tmp.path().join("notes.txt")).unwrap();
    File::create(tmp.path().join("Thumbs.db")).unwrap();
    File::create(tmp.path().join("desktop.ini")).unwrap();
    File::create(tmp.path().join(".DS_Store")).unwrap();
    File::create(sub.join("nested.jpg")).unwrap();
    File::create(hidden_dir.join("config")).unwrap();

    // Non-recursive, all files
    let non_rec = collect_paths(
        &[tmp.path().to_path_buf()],
        &ScanOptions {
            recursive: false,
            ..Default::default()
        },
        None,
    );
    let non_rec_names: Vec<_> = non_rec
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(non_rec_names, vec!["notes.txt", "photo1.jpg", "photo2.PNG"]);

    // Recursive with extension filter
    let filtered = collect_paths(
        &[tmp.path().to_path_buf()],
        &ScanOptions {
            recursive: true,
            extensions_filter: vec!["jpg".to_string(), ".png".to_string()],
            ..Default::default()
        },
        None,
    );
    let filtered_names: Vec<_> = filtered
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        filtered_names,
        vec!["photo1.jpg", "photo2.PNG", "nested.jpg"]
    );

    // Cancelled before starting returns empty
    let cancel = AtomicBool::new(true);
    cancel.store(true, AtomicOrdering::Relaxed);
    let cancelled = collect_paths(
        &[tmp.path().to_path_buf()],
        &ScanOptions::default(),
        Some(&cancel),
    );
    assert!(cancelled.is_empty());
}
