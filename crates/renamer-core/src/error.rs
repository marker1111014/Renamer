use std::fmt;
use std::path::PathBuf;

use crate::validation::ValidationIssue;

/// Errors returned by `renamer-core` operations.
#[derive(Debug)]
pub enum CoreError {
    /// A user-supplied regular expression failed to compile.
    InvalidRegex(String),
    /// One or more target filenames failed validation rules.
    ValidationFailed(Vec<(PathBuf, ValidationIssue)>),
    /// Two or more files in the same batch resolve to the same target path.
    InternalConflicts(Vec<PathBuf>),
    /// A source file disappeared before Phase 1 started.
    SourceMissing(PathBuf),
    /// Underlying filesystem I/O error.
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// Transaction was cancelled by the user or an external signal and rolled back.
    Cancelled,
    /// Transaction failed and rollback also encountered errors.
    RollbackFailed {
        reason: String,
        rollback_errors: Vec<String>,
    },
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRegex(msg) => write!(f, "正規表達式語法錯誤：{msg}"),
            Self::ValidationFailed(items) => {
                write!(f, "有 {} 個目標檔名不合法", items.len())
            }
            Self::InternalConflicts(paths) => {
                write!(f, "偵測到 {} 個批次內部重複目標檔名", paths.len())
            }
            Self::SourceMissing(path) => {
                write!(f, "原始檔案不存在：{}", path.display())
            }
            Self::Io { path, source } => {
                write!(f, "檔案操作失敗（{}）：{source}", path.display())
            }
            Self::Cancelled => write!(f, "作業已取消並安全還原"),
            Self::RollbackFailed {
                reason,
                rollback_errors,
            } => {
                write!(
                    f,
                    "操作失敗（{reason}），且部分還原發生錯誤：{}",
                    rollback_errors.join("; ")
                )
            }
        }
    }
}

impl std::error::Error for CoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
