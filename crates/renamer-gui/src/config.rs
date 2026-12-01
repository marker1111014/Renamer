use std::fs;
use std::path::PathBuf;

use renamer_core::{
    CaseMode, ClassicConfig, ExtensionMode, NumberPosition, PipelineStep, RenamePipeline,
    RenameRule, ScanOptions,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RuleMode {
    #[default]
    Classic,
    Pipeline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineFormState {
    pub strip_enabled: bool,
    pub strip_prefix: usize,
    pub strip_suffix: usize,
    pub strip_all: bool,

    pub find_replace_enabled: bool,
    pub find_text: String,
    pub replace_text: String,
    pub use_regex: bool,
    pub case_sensitive: bool,

    pub numbering_enabled: bool,
    pub start: u64,
    pub step: u64,
    pub auto_pad: bool,
    pub num_at_suffix: bool,

    pub affix_enabled: bool,
    pub prefix: String,
    pub suffix: String,

    pub case_mode: usize,
    pub ext_mode: usize,
    pub ext_replace: String,
}

impl Default for PipelineFormState {
    fn default() -> Self {
        Self {
            strip_enabled: false,
            strip_prefix: 0,
            strip_suffix: 0,
            strip_all: false,
            find_replace_enabled: false,
            find_text: String::new(),
            replace_text: String::new(),
            use_regex: false,
            case_sensitive: true,
            numbering_enabled: true,
            start: 1,
            step: 1,
            auto_pad: true,
            num_at_suffix: false,
            affix_enabled: false,
            prefix: String::new(),
            suffix: String::new(),
            case_mode: 0,
            ext_mode: 0,
            ext_replace: String::new(),
        }
    }
}

impl PipelineFormState {
    pub fn to_pipeline(&self) -> RenamePipeline {
        let mut steps = Vec::new();

        if self.strip_enabled {
            if self.strip_all || self.strip_prefix > 0 {
                steps.push(PipelineStep::new(RenameRule::StripPrefix {
                    count: self.strip_prefix,
                    strip_all: self.strip_all,
                }));
            }
            if !self.strip_all && self.strip_suffix > 0 {
                steps.push(PipelineStep::new(RenameRule::StripSuffix {
                    count: self.strip_suffix,
                }));
            }
        }

        if self.find_replace_enabled && !self.find_text.is_empty() {
            steps.push(PipelineStep::new(RenameRule::FindReplace {
                find: self.find_text.clone(),
                replace: self.replace_text.clone(),
                use_regex: self.use_regex,
                case_sensitive: self.case_sensitive,
            }));
        }

        match self.case_mode {
            1 => steps.push(PipelineStep::new(RenameRule::CaseTransform {
                mode: CaseMode::Lower,
            })),
            2 => steps.push(PipelineStep::new(RenameRule::CaseTransform {
                mode: CaseMode::Upper,
            })),
            3 => steps.push(PipelineStep::new(RenameRule::CaseTransform {
                mode: CaseMode::Title,
            })),
            _ => {}
        }

        if self.numbering_enabled {
            let pos = if self.num_at_suffix {
                NumberPosition::Suffix
            } else {
                NumberPosition::Prefix
            };
            steps.push(PipelineStep::new(RenameRule::Numbering {
                start: self.start,
                step: self.step.max(1),
                auto_pad: self.auto_pad,
                min_pad_width: if self.auto_pad { 2 } else { 0 },
                position: pos,
            }));
        }

        if self.affix_enabled && (!self.prefix.is_empty() || !self.suffix.is_empty()) {
            steps.push(PipelineStep::new(RenameRule::Affix {
                prefix: self.prefix.clone(),
                suffix: self.suffix.clone(),
            }));
        }

        match self.ext_mode {
            1 => steps.push(PipelineStep::new(RenameRule::ExtensionTransform {
                mode: ExtensionMode::Lower,
            })),
            2 => steps.push(PipelineStep::new(RenameRule::ExtensionTransform {
                mode: ExtensionMode::Upper,
            })),
            3 => steps.push(PipelineStep::new(RenameRule::ExtensionTransform {
                mode: ExtensionMode::Replace(self.ext_replace.clone()),
            })),
            _ => {}
        }

        RenamePipeline::new(steps)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedPreset {
    pub name: String,
    pub mode: RuleMode,
    pub classic: ClassicConfig,
    pub pipeline: PipelineFormState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub window_width: f32,
    pub window_height: f32,
    pub mode: RuleMode,
    pub classic: ClassicConfig,
    pub pipeline: PipelineFormState,
    pub recursive_scan: bool,
    pub extensions_filter: String,
    pub presets: Vec<SavedPreset>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            window_width: 960.0,
            window_height: 720.0,
            mode: RuleMode::Classic,
            classic: ClassicConfig::default(),
            pipeline: PipelineFormState::default(),
            recursive_scan: true,
            extensions_filter: String::new(),
            presets: Vec::new(),
        }
    }
}

impl AppSettings {
    pub fn active_pipeline(&self) -> RenamePipeline {
        match self.mode {
            RuleMode::Classic => self.classic.to_pipeline(),
            RuleMode::Pipeline => self.pipeline.to_pipeline(),
        }
    }

    pub fn scan_options(&self) -> ScanOptions {
        let extensions_filter = self
            .extensions_filter
            .split([' ', ',', ';'])
            .map(|s| s.trim().trim_start_matches('.').to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();

        ScanOptions {
            recursive: self.recursive_scan,
            ignore_hidden: true,
            ignore_system_junk: true,
            extensions_filter,
        }
    }
}

pub fn config_file_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .map(|dir| PathBuf::from(dir).join("Renamer").join("settings.json"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|dir| dir.join("renamer").join("settings.json"))
    }
}

pub fn load_settings_from_path(path: &std::path::Path) -> AppSettings {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save_settings_to_path(
    path: &std::path::Path,
    settings: &AppSettings,
) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(settings).map_err(std::io::Error::other)?;
    fs::write(path, json)
}

pub fn load_settings() -> AppSettings {
    config_file_path()
        .map(|p| load_settings_from_path(&p))
        .unwrap_or_default()
}

pub fn save_settings(settings: &AppSettings) {
    if let Some(path) = config_file_path() {
        let _ = save_settings_to_path(&path, settings);
    }
}
