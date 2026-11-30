use std::collections::HashMap;
use std::path::Path;

use regex::{NoExpand, Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

use crate::model::{FileEntry, PreviewBatch, PreviewItem, PreviewStatus, PreviewSummary};
use crate::validation::{conflict_key, split_stem_ext, validate_filename};

/// Case conversion mode for filename stems.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaseMode {
    Lower,
    Upper,
    Title,
}

/// Extension transformation mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExtensionMode {
    Keep,
    Lower,
    Upper,
    /// Replace extension (with or without leading dot; empty removes extension).
    Replace(String),
}

/// Where generated numbering is placed relative to the current stem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NumberPosition {
    Prefix,
    Suffix,
}

/// Individual composable renaming transformation applied to a filename.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RenameRule {
    StripPrefix {
        count: usize,
        strip_all: bool,
    },
    StripSuffix {
        count: usize,
    },
    FindReplace {
        find: String,
        replace: String,
        use_regex: bool,
        case_sensitive: bool,
    },
    InsertAt {
        index: usize,
        text: String,
    },
    Numbering {
        start: u64,
        step: u64,
        auto_pad: bool,
        min_pad_width: usize,
        position: NumberPosition,
    },
    Affix {
        prefix: String,
        suffix: String,
    },
    CaseTransform {
        mode: CaseMode,
    },
    ExtensionTransform {
        mode: ExtensionMode,
    },
}

/// A toggleable step inside a [`RenamePipeline`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineStep {
    pub enabled: bool,
    pub rule: RenameRule,
}

impl PipelineStep {
    pub fn new(rule: RenameRule) -> Self {
        Self {
            enabled: true,
            rule,
        }
    }
}

/// Ordered sequence of renaming rules applied in sequence to each file.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenamePipeline {
    pub steps: Vec<PipelineStep>,
}

impl RenamePipeline {
    pub fn new(steps: Vec<PipelineStep>) -> Self {
        Self { steps }
    }

    pub fn from_rules(rules: Vec<RenameRule>) -> Self {
        Self {
            steps: rules.into_iter().map(PipelineStep::new).collect(),
        }
    }
}

/// Classic compact configuration matching the original single-screen GUI options.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassicConfig {
    pub strip: usize,
    pub strip_all: bool,
    pub prefix: String,
    pub start: u64,
    pub step: u64,
    pub auto_pad: bool,
    pub enable_numbering: bool,
}

impl Default for ClassicConfig {
    fn default() -> Self {
        Self {
            strip: 0,
            strip_all: false,
            prefix: String::new(),
            start: 1,
            step: 1,
            auto_pad: true,
            enable_numbering: true,
        }
    }
}

impl ClassicConfig {
    /// Converts classic options into an ordered [`RenamePipeline`]:
    /// `StripPrefix` -> `Numbering(Prefix)` -> `Affix(prefix)`.
    pub fn to_pipeline(&self) -> RenamePipeline {
        let mut steps = Vec::new();
        if self.strip_all || self.strip > 0 {
            steps.push(PipelineStep::new(RenameRule::StripPrefix {
                count: self.strip,
                strip_all: self.strip_all,
            }));
        }
        if self.enable_numbering {
            steps.push(PipelineStep::new(RenameRule::Numbering {
                start: self.start,
                step: self.step,
                auto_pad: self.auto_pad,
                min_pad_width: if self.auto_pad { 2 } else { 0 },
                position: NumberPosition::Prefix,
            }));
        }
        if !self.prefix.is_empty() {
            steps.push(PipelineStep::new(RenameRule::Affix {
                prefix: self.prefix.clone(),
                suffix: String::new(),
            }));
        }
        RenamePipeline::new(steps)
    }
}

/// Computes zero-padding width for a sequence of numbers.
pub fn compute_pad_width(
    total_count: usize,
    start: u64,
    step: u64,
    auto_pad: bool,
    min_pad_width: usize,
) -> usize {
    if !auto_pad {
        return min_pad_width;
    }
    if total_count == 0 {
        return min_pad_width.max(2);
    }
    let max_num = start.saturating_add(((total_count - 1) as u64).saturating_mul(step));
    let raw_width = max_num.to_string().len();
    raw_width.max(min_pad_width).max(2)
}

/// Formats a sequence number using zero-padding if `pad_width > 0`.
pub fn format_sequence_number(
    index: usize,
    total_count: usize,
    start: u64,
    step: u64,
    auto_pad: bool,
    min_pad_width: usize,
) -> String {
    let val = start.saturating_add((index as u64).saturating_mul(step));
    let width = compute_pad_width(total_count, start, step, auto_pad, min_pad_width);
    if width > 0 {
        format!("{val:0width$}")
    } else {
        val.to_string()
    }
}

/// Compatibility helper mirroring the original `compute_new_name` function for a single file.
#[allow(clippy::too_many_arguments)]
pub fn compute_classic_name(
    file_path: &Path,
    index: usize,
    total_count: usize,
    strip: usize,
    prefix: &str,
    start: u64,
    auto_pad: bool,
    skip_strip: bool,
    skip_prefix: bool,
    strip_all: bool,
) -> (String, std::path::PathBuf) {
    let orig_name = file_path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (stem, ext) = split_stem_ext(&orig_name);

    let remaining = if skip_strip {
        stem.to_string()
    } else if strip_all {
        String::new()
    } else {
        stem.chars().skip(strip).collect()
    };

    let num = format_sequence_number(
        index,
        total_count,
        start,
        1,
        auto_pad,
        if auto_pad { 2 } else { 0 },
    );
    let actual_prefix = if skip_prefix { "" } else { prefix };
    let new_name = format!("{actual_prefix}{num}{remaining}{ext}");
    let new_path = file_path
        .parent()
        .map(|p| p.join(&new_name))
        .unwrap_or_else(|| std::path::PathBuf::from(&new_name));

    (new_name, new_path)
}

enum CompiledStep<'a> {
    Rule(&'a RenameRule),
    LiteralCaseInsensitive { regex: Regex, replace: &'a str },
    CompiledRegex { regex: Regex, replace: &'a str },
}

/// Computes live preview items, validation issues, and internal batch conflicts
/// using the current OS conflict sensitivity (`cfg!(windows)`).
pub fn compute_previews(entries: &[FileEntry], pipeline: &RenamePipeline) -> PreviewBatch {
    compute_previews_with_policy(entries, pipeline, cfg!(windows))
}

/// Computes live preview items with explicit path case-sensitivity (for cross-platform testing).
pub fn compute_previews_with_policy(
    entries: &[FileEntry],
    pipeline: &RenamePipeline,
    case_insensitive: bool,
) -> PreviewBatch {
    let mut rule_errors = Vec::new();
    let mut compiled_steps = Vec::new();

    for step in &pipeline.steps {
        if !step.enabled {
            continue;
        }
        match &step.rule {
            RenameRule::FindReplace {
                find,
                replace,
                use_regex,
                case_sensitive,
            } => {
                if find.is_empty() {
                    continue;
                }
                if *use_regex {
                    match RegexBuilder::new(find)
                        .case_insensitive(!*case_sensitive)
                        .build()
                    {
                        Ok(regex) => compiled_steps.push(CompiledStep::CompiledRegex {
                            regex,
                            replace: replace.as_str(),
                        }),
                        Err(e) => rule_errors.push(format!("正規表達式 \"{find}\" 無效：{e}")),
                    }
                } else if !*case_sensitive {
                    match RegexBuilder::new(&regex::escape(find))
                        .case_insensitive(true)
                        .build()
                    {
                        Ok(regex) => compiled_steps.push(CompiledStep::LiteralCaseInsensitive {
                            regex,
                            replace: replace.as_str(),
                        }),
                        Err(e) => rule_errors.push(format!("搜尋字串建置失敗：{e}")),
                    }
                } else {
                    compiled_steps.push(CompiledStep::Rule(&step.rule));
                }
            }
            other => compiled_steps.push(CompiledStep::Rule(other)),
        }
    }

    let numbering_total = entries
        .iter()
        .filter(|e| e.enabled && !e.overrides.skip_numbering && e.overrides.custom_name.is_none())
        .count();

    let mut num_index = 0usize;
    let mut computed = Vec::with_capacity(entries.len());
    let mut target_counts: HashMap<(std::path::PathBuf, String), usize> =
        HashMap::with_capacity(entries.len());

    for entry in entries {
        let new_name = if !entry.enabled {
            entry.orig_name.clone()
        } else if let Some(custom) = &entry.overrides.custom_name {
            custom.clone()
        } else {
            let participates_in_numbering = !entry.overrides.skip_numbering;
            let current_num_idx = num_index;
            if participates_in_numbering {
                num_index += 1;
            }
            apply_compiled_steps(
                &entry.orig_name,
                &compiled_steps,
                entry,
                current_num_idx,
                numbering_total,
            )
        };

        let validation = if entry.enabled {
            validate_filename(&new_name)
        } else {
            Ok(())
        };

        if validation.is_ok() {
            let key = conflict_key(&entry.parent_dir, &new_name, case_insensitive);
            *target_counts.entry(key).or_insert(0) += 1;
        }

        computed.push((entry, new_name, validation));
    }

    let mut items = Vec::with_capacity(entries.len());
    let mut summary = PreviewSummary {
        total_count: entries.len(),
        ..Default::default()
    };

    for (entry, new_name, validation) in computed {
        if entry.enabled {
            summary.enabled_count += 1;
        } else {
            summary.disabled_count += 1;
        }

        let status = if !entry.enabled {
            PreviewStatus::Disabled
        } else if let Err(issue) = validation {
            summary.invalid_count += 1;
            PreviewStatus::Invalid(issue)
        } else {
            let key = conflict_key(&entry.parent_dir, &new_name, case_insensitive);
            if target_counts.get(&key).copied().unwrap_or(0) > 1 {
                summary.conflict_count += 1;
                PreviewStatus::InternalConflict
            } else if new_name != entry.orig_name {
                summary.will_rename_count += 1;
                PreviewStatus::WillRename
            } else {
                summary.unchanged_count += 1;
                PreviewStatus::Unchanged
            }
        };

        let new_path = entry.parent_dir.join(&new_name);
        items.push(PreviewItem {
            id: entry.id,
            orig_path: entry.path.clone(),
            orig_name: entry.orig_name.clone(),
            parent_display: entry.parent_dir.to_string_lossy().into_owned(),
            new_name,
            new_path,
            enabled: entry.enabled,
            overrides: entry.overrides.clone(),
            status,
        });
    }

    PreviewBatch {
        items,
        summary,
        rule_errors,
    }
}

fn apply_compiled_steps(
    orig_name: &str,
    steps: &[CompiledStep<'_>],
    entry: &FileEntry,
    num_index: usize,
    numbering_total: usize,
) -> String {
    let (raw_stem, raw_ext) = split_stem_ext(orig_name);
    let mut stem = raw_stem.to_string();
    let mut ext = raw_ext.to_string();

    for step in steps {
        match step {
            CompiledStep::CompiledRegex { regex, replace } => {
                stem = regex.replace_all(&stem, *replace).into_owned();
            }
            CompiledStep::LiteralCaseInsensitive { regex, replace } => {
                stem = regex.replace_all(&stem, NoExpand(replace)).into_owned();
            }
            CompiledStep::Rule(rule) => match rule {
                RenameRule::StripPrefix { count, strip_all } => {
                    if entry.overrides.skip_strip {
                        continue;
                    }
                    if *strip_all {
                        stem.clear();
                    } else if *count > 0 {
                        stem = stem.chars().skip(*count).collect();
                    }
                }
                RenameRule::StripSuffix { count } => {
                    if entry.overrides.skip_strip || *count == 0 {
                        continue;
                    }
                    let char_len = stem.chars().count();
                    let keep = char_len.saturating_sub(*count);
                    stem = stem.chars().take(keep).collect();
                }
                RenameRule::FindReplace {
                    find,
                    replace,
                    use_regex: false,
                    case_sensitive: true,
                } => {
                    if !find.is_empty() {
                        stem = stem.replace(find, replace);
                    }
                }
                RenameRule::FindReplace { .. } => {}
                RenameRule::InsertAt { index, text } => {
                    if !text.is_empty() {
                        let byte_idx = stem
                            .char_indices()
                            .nth(*index)
                            .map(|(i, _)| i)
                            .unwrap_or(stem.len());
                        let mut updated = String::with_capacity(stem.len() + text.len());
                        updated.push_str(&stem[..byte_idx]);
                        updated.push_str(text);
                        updated.push_str(&stem[byte_idx..]);
                        stem = updated;
                    }
                }
                RenameRule::Numbering {
                    start,
                    step,
                    auto_pad,
                    min_pad_width,
                    position,
                } => {
                    if entry.overrides.skip_numbering {
                        continue;
                    }
                    let formatted = format_sequence_number(
                        num_index,
                        numbering_total,
                        *start,
                        *step,
                        *auto_pad,
                        *min_pad_width,
                    );
                    match position {
                        NumberPosition::Prefix => {
                            stem = format!("{formatted}{stem}");
                        }
                        NumberPosition::Suffix => {
                            stem.push_str(&formatted);
                        }
                    }
                }
                RenameRule::Affix { prefix, suffix } => {
                    let actual_prefix = if entry.overrides.skip_prefix {
                        ""
                    } else {
                        prefix.as_str()
                    };
                    if !actual_prefix.is_empty() || !suffix.is_empty() {
                        stem = format!("{actual_prefix}{stem}{suffix}");
                    }
                }
                RenameRule::CaseTransform { mode } => {
                    stem = transform_case(&stem, *mode);
                }
                RenameRule::ExtensionTransform { mode } => {
                    ext = transform_extension(&ext, mode);
                }
            },
        }
    }

    format!("{stem}{ext}")
}

fn transform_case(input: &str, mode: CaseMode) -> String {
    match mode {
        CaseMode::Lower => input.to_lowercase(),
        CaseMode::Upper => input.to_uppercase(),
        CaseMode::Title => {
            let mut out = String::with_capacity(input.len());
            let mut cap_next = true;
            for ch in input.chars() {
                if !ch.is_alphanumeric() {
                    cap_next = true;
                    out.push(ch);
                } else if cap_next {
                    for uc in ch.to_uppercase() {
                        out.push(uc);
                    }
                    cap_next = false;
                } else {
                    for lc in ch.to_lowercase() {
                        out.push(lc);
                    }
                }
            }
            out
        }
    }
}

fn transform_extension(ext: &str, mode: &ExtensionMode) -> String {
    match mode {
        ExtensionMode::Keep => ext.to_string(),
        ExtensionMode::Lower => ext.to_lowercase(),
        ExtensionMode::Upper => ext.to_uppercase(),
        ExtensionMode::Replace(new_ext) => {
            let trimmed = new_ext.trim_start_matches('.');
            if trimmed.is_empty() {
                String::new()
            } else {
                format!(".{trimmed}")
            }
        }
    }
}
