#![warn(clippy::all)]

pub mod error;
pub mod model;
pub mod rules;
pub mod scanner;
pub mod sorting;
pub mod transaction;
pub mod validation;

pub use error::CoreError;
pub use model::{
    FileCollection, FileEntry, ItemOverrides, PreviewBatch, PreviewItem, PreviewStatus,
    PreviewSummary, RenamedRecord,
};
pub use rules::{
    CaseMode, ClassicConfig, ExtensionMode, NumberPosition, PipelineStep, RenamePipeline,
    RenameRule, compute_classic_name, compute_pad_width, compute_previews,
    compute_previews_with_policy, format_sequence_number,
};
pub use scanner::{ScanOptions, collect_paths};
pub use sorting::{SortCriterion, natural_cmp, sort_entries};
pub use transaction::{
    ConflictChoice, ConflictContext, OsTrashSink, ProgressUpdate, RenameErrorRecord, RenameResult,
    RenameTransactionItem, SkippedRecord, TransactionOptions, TrashSink, UndoBatch, UndoHistory,
    build_transaction_items, execute_rename, execute_rename_with_options, generate_unique_path,
};
pub use validation::{
    MAX_FILENAME_UTF16_LEN, ValidationIssue, conflict_key, path_dedup_key, split_stem_ext,
    validate_filename,
};
