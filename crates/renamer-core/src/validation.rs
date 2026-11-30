use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Windows forbidden filename characters (excluding ASCII control chars handled separately).
const WINDOWS_FORBIDDEN_CHARS: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// Windows reserved DOS device names (case-insensitive, even when followed by an extension).
const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Maximum filename length in UTF-16 code units on Windows NTFS.
pub const MAX_FILENAME_UTF16_LEN: usize = 255;

/// Reason why a computed target filename is invalid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValidationIssue {
    EmptyName,
    DotOnlyName,
    ForbiddenChar(char),
    TrailingSpaceOrDot,
    ReservedDeviceName(String),
    NameTooLong { len: usize, max: usize },
}

impl fmt::Display for ValidationIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName => write!(f, "檔名不可為空"),
            Self::DotOnlyName => write!(f, "檔名不可為 . 或 .."),
            Self::ForbiddenChar(ch) => {
                if ch.is_control() {
                    write!(f, "包含不可見控制字元 (U+{:04X})", *ch as u32)
                } else {
                    write!(f, "包含系統禁止字元 '{ch}'")
                }
            }
            Self::TrailingSpaceOrDot => write!(f, "Windows 檔名結尾不可為空白或句點"),
            Self::ReservedDeviceName(name) => write!(f, "不可使用系統保留名稱 '{name}'"),
            Self::NameTooLong { len, max } => {
                write!(f, "檔名過長（{len} UTF-16 字元，上限 {max}）")
            }
        }
    }
}

/// Validates a single filename (not a full path) against Windows & cross-platform filesystem rules.
pub fn validate_filename(name: &str) -> Result<(), ValidationIssue> {
    if name.is_empty() {
        return Err(ValidationIssue::EmptyName);
    }
    if name == "." || name == ".." {
        return Err(ValidationIssue::DotOnlyName);
    }

    for ch in name.chars() {
        if (ch as u32) < 0x20 || WINDOWS_FORBIDDEN_CHARS.contains(&ch) {
            return Err(ValidationIssue::ForbiddenChar(ch));
        }
    }

    if name.ends_with(' ') || name.ends_with('.') {
        return Err(ValidationIssue::TrailingSpaceOrDot);
    }

    let utf16_len = name.encode_utf16().count();
    if utf16_len > MAX_FILENAME_UTF16_LEN {
        return Err(ValidationIssue::NameTooLong {
            len: utf16_len,
            max: MAX_FILENAME_UTF16_LEN,
        });
    }

    let base_before_dot = name.split('.').next().unwrap_or(name);
    let upper = base_before_dot.to_ascii_uppercase();
    if WINDOWS_RESERVED_NAMES.contains(&upper.as_str()) {
        return Err(ValidationIssue::ReservedDeviceName(
            base_before_dot.to_string(),
        ));
    }

    Ok(())
}

/// Splits a filename into `(stem, extension_with_dot)` matching Python's `os.path.splitext` semantics.
///
/// Examples:
/// - `"photo.jpg"` -> `("photo", ".jpg")`
/// - `"archive.tar.gz"` -> `("archive.tar", ".gz")`
/// - `".gitignore"` -> `(".gitignore", "")`
/// - `"Makefile"` -> `("Makefile", "")`
pub fn split_stem_ext(filename: &str) -> (&str, &str) {
    if let Some(dot_idx) = filename.rfind('.') {
        let before = &filename[..dot_idx];
        if before.chars().any(|c| c != '.') {
            return (&filename[..dot_idx], &filename[dot_idx..]);
        }
    }
    (filename, "")
}

/// Produces a normalized conflict key for a directory + filename pair.
pub fn conflict_key(
    parent_dir: &Path,
    filename: &str,
    case_insensitive: bool,
) -> (PathBuf, String) {
    if case_insensitive {
        let norm_dir = PathBuf::from(parent_dir.to_string_lossy().to_lowercase());
        let norm_name = filename.to_lowercase();
        (norm_dir, norm_name)
    } else {
        (parent_dir.to_path_buf(), filename.to_string())
    }
}

/// Produces a normalized path key for deduplication in the file list.
pub fn path_dedup_key(path: &Path, case_insensitive: bool) -> String {
    let s = path.to_string_lossy();
    if case_insensitive {
        s.to_lowercase()
    } else {
        s.into_owned()
    }
}
