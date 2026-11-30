use std::path::Path;

use renamer_core::{
    CaseMode, ClassicConfig, ExtensionMode, FileCollection, NumberPosition, PipelineStep,
    PreviewStatus, RenamePipeline, RenameRule, ValidationIssue, compute_classic_name,
    compute_pad_width, compute_previews, compute_previews_with_policy, split_stem_ext,
    validate_filename,
};

#[test]
fn pad_width_matches_classic_rules() {
    assert_eq!(compute_pad_width(1, 1, 1, true, 2), 2);
    assert_eq!(compute_pad_width(100, 1, 1, true, 2), 3);
    assert_eq!(compute_pad_width(10, 95, 1, true, 2), 3);
    assert_eq!(compute_pad_width(100, 1, 1, false, 0), 0);
    assert_eq!(compute_pad_width(0, 1, 1, true, 2), 2);
    assert_eq!(compute_pad_width(10, 1, 15, true, 2), 3); // 1 + 9*15 = 136 -> width 3
}

#[test]
fn split_stem_ext_matches_edge_cases() {
    assert_eq!(split_stem_ext("photo.jpg"), ("photo", ".jpg"));
    assert_eq!(split_stem_ext("archive.tar.gz"), ("archive.tar", ".gz"));
    assert_eq!(split_stem_ext(".gitignore"), (".gitignore", ""));
    assert_eq!(split_stem_ext("..hidden"), ("..hidden", ""));
    assert_eq!(split_stem_ext(".config.json"), (".config", ".json"));
    assert_eq!(split_stem_ext("Makefile"), ("Makefile", ""));
    assert_eq!(split_stem_ext("file."), ("file", "."));
}

#[test]
fn classic_naming_compatibility() {
    let p = Path::new("dir").join("photo.jpg");
    assert_eq!(
        compute_classic_name(&p, 0, 3, 0, "", 1, true, false, false, false).0,
        "01photo.jpg"
    );
    assert_eq!(
        compute_classic_name(&p, 0, 3, 0, "IMG_", 1, true, false, false, false).0,
        "IMG_01photo.jpg"
    );

    let img_p = Path::new("dir").join("IMG_photo.jpg");
    assert_eq!(
        compute_classic_name(&img_p, 1, 3, 4, "NEW_", 1, true, false, false, false).0,
        "NEW_02photo.jpg"
    );
    assert_eq!(
        compute_classic_name(&img_p, 0, 1, 4, "", 1, true, true, false, false).0,
        "01IMG_photo.jpg"
    );
    assert_eq!(
        compute_classic_name(&p, 0, 1, 0, "PREFIX_", 1, true, false, true, false).0,
        "01photo.jpg"
    );
    assert_eq!(
        compute_classic_name(&p, 0, 3, 0, "", 1, false, false, false, false).0,
        "1photo.jpg"
    );
    assert_eq!(
        compute_classic_name(&p, 2, 5, 0, "", 100, true, false, false, false).0,
        "102photo.jpg"
    );
    assert_eq!(
        compute_classic_name(&p, 0, 3, 0, "IMG_", 1, true, false, false, true).0,
        "IMG_01.jpg"
    );
    assert_eq!(
        compute_classic_name(&p, 0, 1, 3, "", 1, false, true, false, true).0,
        "1photo.jpg"
    );
}

#[test]
fn utf8_chinese_filenames_strip_and_insert_safely() {
    let mut col = FileCollection::new();
    col.add_paths_unchecked([Path::new("測試目錄/中文照片檔案.jpg").to_path_buf()]);

    let pipeline = RenamePipeline::from_rules(vec![
        RenameRule::StripPrefix {
            count: 2,
            strip_all: false,
        },
        RenameRule::StripSuffix { count: 2 },
        RenameRule::InsertAt {
            index: 1,
            text: "_旅行_".to_string(),
        },
    ]);

    let preview = compute_previews(col.entries(), &pipeline);
    assert_eq!(preview.items[0].new_name, "照_旅行_片.jpg");
    assert_eq!(preview.items[0].status, PreviewStatus::WillRename);
}

#[test]
fn prefix_preserves_trailing_whitespace() {
    let mut col = FileCollection::new();
    col.add_paths_unchecked([Path::new("dir/report.txt").to_path_buf()]);

    let cfg = ClassicConfig {
        prefix: "2026 ".to_string(),
        ..Default::default()
    };
    let preview = compute_previews(col.entries(), &cfg.to_pipeline());
    assert_eq!(preview.items[0].new_name, "2026 01report.txt");
}

#[test]
fn disabled_items_and_overrides_are_independent() {
    let mut col = FileCollection::new();
    col.add_paths_unchecked([
        Path::new("dir/a.txt").to_path_buf(),
        Path::new("dir/b.txt").to_path_buf(),
        Path::new("dir/c.txt").to_path_buf(),
    ]);

    let id_a = col.entries()[0].id;
    let id_b = col.entries()[1].id;
    let id_c = col.entries()[2].id;

    // Disable item A completely (must keep original name and not consume sequence number 01).
    col.set_enabled(&[id_a], false);
    // Keep item B enabled, but skip prefix only.
    col.set_skip_prefix(&[id_b], true);
    // Keep item C enabled, skip strip only.
    col.set_skip_strip(&[id_c], true);

    let cfg = ClassicConfig {
        strip: 0,
        prefix: "PRE_".to_string(),
        start: 1,
        auto_pad: true,
        ..Default::default()
    };

    let preview = compute_previews(col.entries(), &cfg.to_pipeline());
    assert_eq!(preview.items[0].new_name, "a.txt");
    assert_eq!(preview.items[0].status, PreviewStatus::Disabled);

    assert_eq!(preview.items[1].new_name, "01b.txt");
    assert_eq!(preview.items[1].status, PreviewStatus::WillRename);

    assert_eq!(preview.items[2].new_name, "PRE_02c.txt");
    assert_eq!(preview.items[2].status, PreviewStatus::WillRename);

    assert_eq!(preview.summary.disabled_count, 1);
    assert_eq!(preview.summary.will_rename_count, 2);
}

#[test]
fn enabled_item_colliding_with_disabled_item_is_flagged() {
    let mut col = FileCollection::new();
    col.add_paths_unchecked([
        Path::new("dir/01target.txt").to_path_buf(),
        Path::new("dir/target.txt").to_path_buf(),
    ]);
    let id_first = col.entries()[0].id;
    col.set_enabled(&[id_first], false);

    let cfg = ClassicConfig::default();
    let preview = compute_previews(col.entries(), &cfg.to_pipeline());

    assert_eq!(preview.items[0].status, PreviewStatus::Disabled);
    assert_eq!(preview.items[1].new_name, "01target.txt");
    assert_eq!(preview.items[1].status, PreviewStatus::InternalConflict);
    assert_eq!(preview.summary.conflict_count, 1);
}

#[test]
fn case_insensitive_conflict_detection_simulates_windows() {
    let mut dedup_col = FileCollection::with_case_sensitivity(true);
    let added = dedup_col.add_paths_unchecked([
        Path::new("dir/photo.jpg").to_path_buf(),
        Path::new("dir/PHOTO.jpg").to_path_buf(),
    ]);
    assert_eq!(added, 1);

    let mut col = FileCollection::with_case_sensitivity(true);
    col.add_paths_unchecked([
        Path::new("dir/photo_a.jpg").to_path_buf(),
        Path::new("dir/photo_b.jpg").to_path_buf(),
    ]);
    let id1 = col.entries()[0].id;
    let id2 = col.entries()[1].id;
    col.set_custom_name(id1, Some("SameName.jpg".to_string()));
    col.set_custom_name(id2, Some("samename.JPG".to_string()));

    let preview = compute_previews_with_policy(col.entries(), &RenamePipeline::default(), true);
    assert_eq!(preview.items[0].status, PreviewStatus::InternalConflict);
    assert_eq!(preview.items[1].status, PreviewStatus::InternalConflict);
    assert_eq!(preview.summary.conflict_count, 2);
}

#[test]
fn find_replace_literal_regex_case_and_extension_pipeline() {
    let mut col = FileCollection::new();
    col.add_paths_unchecked([Path::new("dir/IMG_2026_hello world.JPEG").to_path_buf()]);

    let pipeline = RenamePipeline::from_rules(vec![
        RenameRule::FindReplace {
            find: r"IMG_(\d{4})_".to_string(),
            replace: "$1-".to_string(),
            use_regex: true,
            case_sensitive: true,
        },
        // Literal case-insensitive replace containing `$` must NOT expand capture groups.
        RenameRule::FindReplace {
            find: "HELLO".to_string(),
            replace: "$100".to_string(),
            use_regex: false,
            case_sensitive: false,
        },
        RenameRule::CaseTransform {
            mode: CaseMode::Title,
        },
        RenameRule::Numbering {
            start: 5,
            step: 5,
            auto_pad: true,
            min_pad_width: 2,
            position: NumberPosition::Suffix,
        },
        RenameRule::Affix {
            prefix: String::new(),
            suffix: "_ok".to_string(),
        },
        RenameRule::ExtensionTransform {
            mode: ExtensionMode::Replace("jpg".to_string()),
        },
    ]);

    let preview = compute_previews(col.entries(), &pipeline);
    assert!(preview.rule_errors.is_empty());
    assert_eq!(preview.items[0].new_name, "2026-$100 World05_ok.jpg");
}

#[test]
fn invalid_regex_reports_rule_error_without_panicking() {
    let mut col = FileCollection::new();
    col.add_paths_unchecked([Path::new("dir/test.txt").to_path_buf()]);

    let pipeline = RenamePipeline::new(vec![PipelineStep::new(RenameRule::FindReplace {
        find: "[unclosed".to_string(),
        replace: "x".to_string(),
        use_regex: true,
        case_sensitive: true,
    })]);

    let preview = compute_previews(col.entries(), &pipeline);
    assert_eq!(preview.rule_errors.len(), 1);
    assert_eq!(preview.items[0].new_name, "test.txt");
    assert_eq!(preview.items[0].status, PreviewStatus::Unchanged);
}

#[test]
fn windows_filename_validation_catches_all_invalid_forms() {
    assert_eq!(validate_filename(""), Err(ValidationIssue::EmptyName));
    assert_eq!(validate_filename("."), Err(ValidationIssue::DotOnlyName));
    assert_eq!(validate_filename(".."), Err(ValidationIssue::DotOnlyName));
    assert_eq!(
        validate_filename("bad:name.txt"),
        Err(ValidationIssue::ForbiddenChar(':'))
    );
    assert_eq!(
        validate_filename("a/b.txt"),
        Err(ValidationIssue::ForbiddenChar('/'))
    );
    assert_eq!(
        validate_filename("trailing "),
        Err(ValidationIssue::TrailingSpaceOrDot)
    );
    assert_eq!(
        validate_filename("trailing."),
        Err(ValidationIssue::TrailingSpaceOrDot)
    );
    assert_eq!(
        validate_filename("con.txt"),
        Err(ValidationIssue::ReservedDeviceName("con".to_string()))
    );
    assert_eq!(
        validate_filename("NUL"),
        Err(ValidationIssue::ReservedDeviceName("NUL".to_string()))
    );

    let too_long = "a".repeat(256);
    assert!(matches!(
        validate_filename(&too_long),
        Err(ValidationIssue::NameTooLong { len: 256, max: 255 })
    ));
    assert!(validate_filename("合法的中文檔案_01.jpg").is_ok());
}

#[test]
fn case_and_extension_transforms_cover_all_modes() {
    let mut col = FileCollection::new();
    col.add_paths_unchecked([
        Path::new("dir/MyPhoto.JPG").to_path_buf(),
        Path::new("dir/archive.tar.gz").to_path_buf(),
    ]);

    let lower = RenamePipeline::from_rules(vec![
        RenameRule::CaseTransform {
            mode: CaseMode::Lower,
        },
        RenameRule::ExtensionTransform {
            mode: ExtensionMode::Lower,
        },
    ]);
    let p_lower = compute_previews(col.entries(), &lower);
    assert_eq!(p_lower.items[0].new_name, "myphoto.jpg");
    assert_eq!(p_lower.items[1].new_name, "archive.tar.gz");
    assert_eq!(p_lower.items[1].status, PreviewStatus::Unchanged);

    let upper_and_strip_ext = RenamePipeline::from_rules(vec![
        RenameRule::CaseTransform {
            mode: CaseMode::Upper,
        },
        RenameRule::ExtensionTransform {
            mode: ExtensionMode::Replace(String::new()),
        },
    ]);
    let p_upper = compute_previews(col.entries(), &upper_and_strip_ext);
    assert_eq!(p_upper.items[0].new_name, "MYPHOTO");
    assert_eq!(p_upper.items[1].new_name, "ARCHIVE.TAR");

    let noop = ClassicConfig {
        enable_numbering: false,
        ..Default::default()
    };
    let p_noop = compute_previews(col.entries(), &noop.to_pipeline());
    assert_eq!(p_noop.summary.unchanged_count, 2);
    assert_eq!(p_noop.summary.will_rename_count, 0);
}
