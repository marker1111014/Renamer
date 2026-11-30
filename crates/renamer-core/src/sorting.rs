use std::cmp::Ordering;
use std::fs;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::model::FileEntry;
use crate::validation::split_stem_ext;

/// Supported sort criteria for the file list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortCriterion {
    NameAsc,
    NameDesc,
    ModifiedAsc,
    ModifiedDesc,
    SizeAsc,
    SizeDesc,
    ExtensionAsc,
    ExtensionDesc,
    PathAsc,
    PathDesc,
}

/// Compares two strings using natural numeric ordering (e.g. `"file2"` < `"file10"`).
///
/// Handles arbitrarily long digit sequences without integer overflow by stripping
/// leading zeros and comparing digit run length before lexicographical comparison.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ai = a.char_indices().peekable();
    let mut bi = b.char_indices().peekable();

    while let (Some(&(a_pos, ac)), Some(&(b_pos, bc))) = (ai.peek(), bi.peek()) {
        if ac.is_ascii_digit() && bc.is_ascii_digit() {
            let a_end = consume_digits(a_pos, &mut ai);
            let b_end = consume_digits(b_pos, &mut bi);
            let a_digits = &a[a_pos..a_end];
            let b_digits = &b[b_pos..b_end];

            let a_trimmed = a_digits.trim_start_matches('0');
            let b_trimmed = b_digits.trim_start_matches('0');

            // Shorter significant digit run is numerically smaller.
            let ord = a_trimmed
                .len()
                .cmp(&b_trimmed.len())
                .then_with(|| a_trimmed.cmp(b_trimmed))
                // If numerically equal (e.g. "01" vs "1"), more leading zeros orders deterministically.
                .then_with(|| a_digits.len().cmp(&b_digits.len()));

            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            let ac_lower = ac.to_lowercase();
            let bc_lower = bc.to_lowercase();
            let ord = ac_lower.cmp(bc_lower);
            if ord != Ordering::Equal {
                return ord;
            }
            ai.next();
            bi.next();
        }
    }

    ai.peek()
        .is_some()
        .cmp(&bi.peek().is_some())
        .then_with(|| a.cmp(b))
}

fn consume_digits<'a>(
    start: usize,
    iter: &mut std::iter::Peekable<std::str::CharIndices<'a>>,
) -> usize {
    let mut end = start;
    while let Some(&(pos, ch)) = iter.peek() {
        if ch.is_ascii_digit() {
            end = pos + ch.len_utf8();
            iter.next();
        } else {
            break;
        }
    }
    end
}

/// Sorts a slice of [`FileEntry`] values according to `criterion`.
///
/// Metadata-based criteria (`Modified*`, `Size*`) cache file stats once per entry before sorting.
pub fn sort_entries(entries: &mut [FileEntry], criterion: SortCriterion) {
    if entries.len() <= 1 {
        return;
    }

    match criterion {
        SortCriterion::NameAsc => {
            entries.sort_by(|a, b| natural_cmp(&a.orig_name, &b.orig_name));
        }
        SortCriterion::NameDesc => {
            entries.sort_by(|a, b| natural_cmp(&b.orig_name, &a.orig_name));
        }
        SortCriterion::ExtensionAsc => {
            entries.sort_by(|a, b| {
                let ext_a = split_stem_ext(&a.orig_name).1.to_lowercase();
                let ext_b = split_stem_ext(&b.orig_name).1.to_lowercase();
                ext_a
                    .cmp(&ext_b)
                    .then_with(|| natural_cmp(&a.orig_name, &b.orig_name))
            });
        }
        SortCriterion::ExtensionDesc => {
            entries.sort_by(|a, b| {
                let ext_a = split_stem_ext(&a.orig_name).1.to_lowercase();
                let ext_b = split_stem_ext(&b.orig_name).1.to_lowercase();
                ext_b
                    .cmp(&ext_a)
                    .then_with(|| natural_cmp(&b.orig_name, &a.orig_name))
            });
        }
        SortCriterion::PathAsc => {
            entries
                .sort_by(|a, b| natural_cmp(&a.path.to_string_lossy(), &b.path.to_string_lossy()));
        }
        SortCriterion::PathDesc => {
            entries
                .sort_by(|a, b| natural_cmp(&b.path.to_string_lossy(), &a.path.to_string_lossy()));
        }
        SortCriterion::ModifiedAsc | SortCriterion::ModifiedDesc => {
            let desc = criterion == SortCriterion::ModifiedDesc;
            let mut keyed: Vec<(SystemTime, usize, FileEntry)> = entries
                .iter()
                .enumerate()
                .map(|(idx, e)| {
                    let mtime = fs::metadata(&e.path)
                        .and_then(|m| m.modified())
                        .unwrap_or(SystemTime::UNIX_EPOCH);
                    (mtime, idx, e.clone())
                })
                .collect();

            keyed.sort_by(|a, b| {
                let ord = if desc { b.0.cmp(&a.0) } else { a.0.cmp(&b.0) };
                ord.then_with(|| natural_cmp(&a.2.orig_name, &b.2.orig_name))
                    .then_with(|| a.1.cmp(&b.1))
            });

            for (slot, (_, _, item)) in entries.iter_mut().zip(keyed) {
                *slot = item;
            }
        }
        SortCriterion::SizeAsc | SortCriterion::SizeDesc => {
            let desc = criterion == SortCriterion::SizeDesc;
            let mut keyed: Vec<(u64, usize, FileEntry)> = entries
                .iter()
                .enumerate()
                .map(|(idx, e)| {
                    let size = fs::metadata(&e.path).map(|m| m.len()).unwrap_or(0);
                    (size, idx, e.clone())
                })
                .collect();

            keyed.sort_by(|a, b| {
                let ord = if desc { b.0.cmp(&a.0) } else { a.0.cmp(&b.0) };
                ord.then_with(|| natural_cmp(&a.2.orig_name, &b.2.orig_name))
                    .then_with(|| a.1.cmp(&b.1))
            });

            for (slot, (_, _, item)) in entries.iter_mut().zip(keyed) {
                *slot = item;
            }
        }
    }
}
