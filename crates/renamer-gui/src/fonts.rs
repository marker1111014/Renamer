use slint::fontique_012::fontique::{
    Collection, CollectionOptions, FallbackKey, FamilyId, GenericFamily, Language, Script,
};

const LATIN_UI_CANDIDATES: &[&str] = &[
    "Segoe UI",
    "Inter",
    "Noto Sans",
    "Ubuntu",
    "Cantarell",
    "Roboto",
    "Liberation Sans",
    "DejaVu Sans",
    "Arial",
];

const TC_PRIMARY_CANDIDATES: &[&str] = &[
    "Microsoft JhengHei UI",
    "微軟正黑體 UI",
    "Microsoft JhengHei",
    "微軟正黑體",
    "Noto Sans CJK TC",
    "Noto Sans TC",
    "Source Han Sans TC",
    "Source Han Sans TW",
    "思源黑體 TW",
    "PingFang TC",
    "Noto Sans CJK HK",
    "Noto Sans HK",
    "Source Han Sans HK",
    "Taipei Sans TC Beta",
    "GenSenRounded TW",
    "GenYoGothic TW",
    "JF Open Huninn",
    "WenQuanYi Micro Hei",
    "文泉驛微米黑",
    "WenQuanYi Zen Hei",
    "文泉驛正黑",
    "文泉驿正黑",
    "AR PL UMing TW",
];

const CJK_SECONDARY_CANDIDATES: &[&str] = &[
    "Microsoft YaHei UI",
    "微軟雅黑 UI",
    "Microsoft YaHei",
    "微软雅黑",
    "Noto Sans CJK SC",
    "Noto Sans SC",
    "Source Han Sans SC",
    "PingFang SC",
    "PMingLiU",
    "新細明體",
    "PMingLiU-ExtB",
    "MingLiU",
    "細明體",
    "MingLiU-ExtB",
    "DFKai-SB",
    "標楷體",
    "SimSun",
    "宋体",
    "NSimSun",
    "新宋体",
    "SimSun-ExtB",
    "Noto Serif CJK TC",
    "Noto Serif TC",
    "Noto Serif CJK SC",
    "AR PL UKai TW",
];

const MONO_CANDIDATES: &[&str] = &[
    "Cascadia Mono",
    "JetBrains Mono",
    "Consolas",
    "Noto Sans Mono CJK TC",
    "Noto Sans Mono CJK SC",
    "DejaVu Sans Mono",
    "Liberation Mono",
];

fn push_unique(dest: &mut Vec<FamilyId>, id: FamilyId) {
    if !dest.contains(&id) {
        dest.push(id);
    }
}

fn collect_named(collection: &mut Collection, names: &[&str], dest: &mut Vec<FamilyId>) {
    for &name in names {
        if let Some(id) = collection.family_id(name) {
            push_unique(dest, id);
        }
    }
}

fn classify_extra_cjk_tier(name_lower: &str) -> Option<u8> {
    if name_lower.contains("emoji") || name_lower.contains("sample") {
        return None;
    }
    if name_lower.contains("jhenghei")
        || name_lower.contains("正黑")
        || name_lower.contains("細明")
        || name_lower.contains("標楷")
        || name_lower.contains("cjk tc")
        || name_lower.contains("sans tc")
        || name_lower.contains("sans tw")
        || name_lower.contains("serif tc")
        || name_lower.contains("cjk hk")
        || name_lower.contains("sans hk")
        || name_lower.contains("hant")
    {
        return Some(0);
    }
    if name_lower.contains("yahei")
        || name_lower.contains("雅黑")
        || name_lower.contains("cjk sc")
        || name_lower.contains("sans sc")
        || name_lower.contains("wenquanyi")
        || name_lower.contains("uming")
        || name_lower.contains("ukai")
        || name_lower.contains("simsun")
        || name_lower.contains("mingliu")
        || name_lower.contains("han sans")
        || name_lower.contains("han serif")
        || name_lower.contains("cjk")
    {
        return Some(1);
    }
    if name_lower.contains("unifont") {
        return Some(2);
    }
    None
}

/// Builds a fontique `Collection` with Traditional-Chinese-first CJK ordering
/// across Windows (`Microsoft JhengHei UI` etc.) and Linux (`Noto Sans CJK TC` etc.).
pub fn build_cjk_prioritized_collection() -> Collection {
    let mut collection = Collection::new(CollectionOptions {
        shared: true,
        system_fonts: true,
    });

    let mut latin_ui = Vec::new();
    collect_named(&mut collection, LATIN_UI_CANDIDATES, &mut latin_ui);

    let mut cjk_stack = Vec::new();
    collect_named(&mut collection, TC_PRIMARY_CANDIDATES, &mut cjk_stack);
    collect_named(&mut collection, CJK_SECONDARY_CANDIDATES, &mut cjk_stack);

    // Discover any remaining CJK font families installed on the machine.
    let all_names: Vec<String> = collection.family_names().map(str::to_owned).collect();
    let mut tier0 = Vec::new();
    let mut tier1 = Vec::new();
    let mut tier2 = Vec::new();
    for name in &all_names {
        let lower = name.to_ascii_lowercase();
        if let Some(tier) = classify_extra_cjk_tier(&lower)
            && let Some(id) = collection.family_id(name)
        {
            match tier {
                0 => tier0.push(id),
                1 => tier1.push(id),
                _ => tier2.push(id),
            }
        }
    }
    for id in tier0.into_iter().chain(tier1).chain(tier2) {
        push_unique(&mut cjk_stack, id);
    }

    // Snapshot existing system defaults BEFORE overriding generic families & fallbacks.
    let existing_sys_ui: Vec<FamilyId> = collection
        .generic_families(GenericFamily::SystemUi)
        .collect();
    let existing_ui_sans: Vec<FamilyId> = collection
        .generic_families(GenericFamily::UiSansSerif)
        .collect();
    let existing_sans: Vec<FamilyId> = collection
        .generic_families(GenericFamily::SansSerif)
        .collect();
    let existing_mono: Vec<FamilyId> = collection
        .generic_families(GenericFamily::Monospace)
        .collect();

    let hani_script = Script::from_bytes(*b"Hani");
    let existing_hani: Vec<FamilyId> = collection
        .fallback_families(FallbackKey::new(hani_script, None))
        .collect();
    let zh_hant_lang = Language::parse("zh-Hant").ok();
    let existing_hant: Vec<FamilyId> = zh_hant_lang
        .as_ref()
        .map(|lang| {
            collection
                .fallback_families(FallbackKey::new(hani_script, Some(lang)))
                .collect()
        })
        .unwrap_or_default();

    for id in existing_hant.into_iter().chain(existing_hani) {
        push_unique(&mut cjk_stack, id);
    }

    // Proportional UI stack: crisp Latin UI first -> Traditional Chinese -> other CJK -> system default.
    let mut ui_stack = Vec::with_capacity(latin_ui.len() + cjk_stack.len() + 4);
    for id in latin_ui {
        push_unique(&mut ui_stack, id);
    }
    for &id in &cjk_stack {
        push_unique(&mut ui_stack, id);
    }
    for id in existing_sys_ui
        .into_iter()
        .chain(existing_ui_sans)
        .chain(existing_sans)
    {
        push_unique(&mut ui_stack, id);
    }

    if !ui_stack.is_empty() {
        collection.set_generic_families(GenericFamily::SystemUi, ui_stack.iter().copied());
        collection.set_generic_families(GenericFamily::UiSansSerif, ui_stack.iter().copied());
        collection.set_generic_families(GenericFamily::SansSerif, ui_stack.iter().copied());
    }

    let mut mono_stack = Vec::new();
    collect_named(&mut collection, MONO_CANDIDATES, &mut mono_stack);
    for &id in &cjk_stack {
        push_unique(&mut mono_stack, id);
    }
    for id in existing_mono {
        push_unique(&mut mono_stack, id);
    }
    if !mono_stack.is_empty() {
        collection.set_generic_families(GenericFamily::Monospace, mono_stack.iter().copied());
    }

    // Override Han/Hant/Hans/Bopomofo fallbacks so DirectWrite/Fontconfig never lock onto a
    // Japanese-only font for shared Han samples like "今" when no explicit locale is set.
    if !cjk_stack.is_empty() {
        let scripts = [
            Script::from_bytes(*b"Hani"),
            Script::from_bytes(*b"Hant"),
            Script::from_bytes(*b"Hans"),
            Script::from_bytes(*b"Bopo"),
        ];
        let langs = [
            Language::parse("zh-Hant").ok(),
            Language::parse("zh-TW").ok(),
            Language::parse("zh-HK").ok(),
            Language::parse("zh").ok(),
        ];
        for script in scripts {
            for lang in langs.iter().flatten() {
                collection.set_fallbacks(
                    FallbackKey::new(script, Some(lang)),
                    cjk_stack.iter().copied(),
                );
            }
            collection.set_fallbacks(FallbackKey::new(script, None), cjk_stack.iter().copied());
        }
    }

    collection
}

/// Installs the Traditional-Chinese-prioritized shared font collection before Slint initializes.
pub fn configure_app_fonts() {
    let collection = build_cjk_prioritized_collection();
    let _ = slint::fontique_012::set_shared_collection(collection);
}
