use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::sorting::natural_cmp;

const SYSTEM_JUNK_NAMES: &[&str] = &["thumbs.db", "desktop.ini", ".ds_store"];

/// Options controlling file and directory scanning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanOptions {
    pub recursive: bool,
    pub ignore_hidden: bool,
    pub ignore_system_junk: bool,
    /// Lowercase extensions without leading dot (e.g. `["jpg", "png"]`). Empty allows all files.
    pub extensions_filter: Vec<String>,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            recursive: true,
            ignore_hidden: true,
            ignore_system_junk: true,
            extensions_filter: Vec::new(),
        }
    }
}

/// Collects valid files from mixed file/directory inputs (e.g., drag-and-drop or directory picker).
///
/// Designed to be run on a background thread and supports early cancellation via `cancel`.
pub fn collect_paths(
    inputs: &[PathBuf],
    options: &ScanOptions,
    cancel: Option<&AtomicBool>,
) -> Vec<PathBuf> {
    let normalized_exts: Vec<String> = options
        .extensions_filter
        .iter()
        .map(|e| e.trim().trim_start_matches('.').to_lowercase())
        .filter(|e| !e.is_empty())
        .collect();

    let mut collected = Vec::new();

    for input in inputs {
        if is_cancelled(cancel) {
            break;
        }

        if input.is_file() {
            if should_include_file(input, options, &normalized_exts) {
                collected.push(input.clone());
            }
            continue;
        }

        if input.is_dir() {
            let max_depth = if options.recursive { usize::MAX } else { 1 };
            let walker = WalkDir::new(input)
                .min_depth(1)
                .max_depth(max_depth)
                .sort_by(|a, b| {
                    natural_cmp(
                        &a.file_name().to_string_lossy(),
                        &b.file_name().to_string_lossy(),
                    )
                })
                .into_iter()
                .filter_entry(|entry| {
                    if is_cancelled(cancel) {
                        return false;
                    }
                    let name = entry.file_name().to_string_lossy();
                    !(options.ignore_hidden && name.starts_with('.'))
                });

            for entry in walker.flatten() {
                if is_cancelled(cancel) {
                    break;
                }
                if entry.file_type().is_file()
                    && should_include_file(entry.path(), options, &normalized_exts)
                {
                    collected.push(entry.into_path());
                }
            }
        }
    }

    collected
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn should_include_file(
    path: &std::path::Path,
    options: &ScanOptions,
    normalized_exts: &[String],
) -> bool {
    let Some(name) = path.file_name().map(|n| n.to_string_lossy()) else {
        return false;
    };

    if options.ignore_hidden && name.starts_with('.') {
        return false;
    }

    if options.ignore_system_junk {
        let lower = name.to_lowercase();
        if SYSTEM_JUNK_NAMES.contains(&lower.as_str()) {
            return false;
        }
    }

    if !normalized_exts.is_empty() {
        let ext_lower = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !normalized_exts.iter().any(|allowed| allowed == &ext_lower) {
            return false;
        }
    }

    true
}
