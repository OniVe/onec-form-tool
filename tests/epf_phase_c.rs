//! Фаза C метаданных EPF/ERF: богатые реквизиты/ТЧ, макеты, DCS/MXL,
//! кросс-платформенные отличия и негативные проверки.

use onec_form_tool::brace::{self, Node};
use onec_form_tool::bundle::{CompiledBundle, ProfileSelector};
use onec_form_tool::container::{self, Entry};
use onec_form_tool::epf;
use onec_form_tool::mxl;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const BOM: [u8; 3] = [0xef, 0xbb, 0xbf];

fn root_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture(name: &str) -> PathBuf {
    root_dir().join("tests").join("fixtures").join(name)
}

fn bundle_8320() -> CompiledBundle {
    CompiledBundle::load_file(fixture("platform-8.3.20.v8fb")).unwrap()
}

fn bundle_combined() -> CompiledBundle {
    CompiledBundle::load_file(fixture("platform-range-8.3.20-8.5.v8fb")).unwrap()
}

fn parse_brace(data: &[u8]) -> Node {
    brace::parse(std::str::from_utf8(data).unwrap()).unwrap()
}

fn build_8320(stem: &str) -> Vec<u8> {
    let bundle = bundle_8320();
    epf::build_epf_bytes_with_config(
        &fixture(&format!("{stem}.xml")),
        Some(&fixture("cf_ref")),
        &bundle,
    )
    .unwrap_or_else(|e| panic!("{stem}: {e}"))
}

fn build_on(platform: &str, stem: &str) -> Vec<u8> {
    let bundle = bundle_combined();
    let profile = bundle
        .resolve(&ProfileSelector::new().platform(platform))
        .unwrap();
    epf::build_epf_bytes_with_config(
        &fixture(&format!("{stem}.xml")),
        Some(&fixture("cf_ref")),
        profile,
    )
    .unwrap_or_else(|e| panic!("{stem} на {platform}: {e}"))
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn is_dcs_envelope(data: &[u8]) -> bool {
    data.len() >= 24 && data[0..4] == [0, 0, 0, 0] && data[4..8] == [1, 0, 0, 0]
}

fn assert_phasec_equivalent(stem: &str, ours: &[Entry], golden: &[Entry]) {
    assert_eq!(
        ours.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        golden.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        "{stem}: имена записей"
    );
    let our_map: HashMap<_, _> = ours.iter().map(|e| (e.name.as_str(), &e.data)).collect();
    for g in golden {
        let o = our_map[g.name.as_str()];
        if g.name == "versions" {
            let gn = parse_brace(&g.data);
            let on = parse_brace(o);
            let gl = gn.as_list().unwrap();
            let ol = on.as_list().unwrap();
            assert_eq!(gl.len(), ol.len(), "{stem}: versions len");
            for (a, b) in gl.iter().zip(ol) {
                if matches!(a, Node::Str(_)) {
                    assert_eq!(a, b, "{stem}: versions: строковые имена");
                }
            }
        } else if g.data.starts_with(&[0xff, 0xff, 0xff, 0x7f]) {
            let gi = container::read_raw_container(&g.data).unwrap();
            let oi = container::read_raw_container(o).unwrap();
            assert_eq!(
                gi.len(),
                oi.len(),
                "{stem}: {}: вложенный контейнер",
                g.name
            );
            for (a, b) in gi.iter().zip(oi.iter()) {
                assert_eq!(a.name, b.name, "{stem}: {}", g.name);
                assert_eq!(a.data, b.data, "{stem}: {}", g.name);
            }
        } else if g.data.starts_with(b"MOXCEL\0") {
            assert_eq!(o.as_slice(), g.data.as_slice(), "{stem}: MXL {}", g.name);
        } else if is_dcs_envelope(&g.data) && o.starts_with(&BOM) && o.get(3) == Some(&b'<') {
            // DCS: инструмент пишет исходный XML с BOM (принят платформой,
            // см. docs/provenance.md); golden платформы — 3-частный конверт.
            assert!(
                contains_bytes(o, b"<DataCompositionSchema"),
                "{stem}: DCS XML в .0"
            );
            assert!(
                contains_bytes(&g.data, b"SchemaFile")
                    && contains_bytes(&g.data, b"dataCompositionSchema"),
                "{stem}: DCS-конверт golden"
            );
        } else if g.data.starts_with(&BOM) && g.data.get(3) == Some(&b'{') {
            assert_eq!(
                parse_brace(&g.data),
                parse_brace(o),
                "{stem}: brace-запись {}",
                g.name
            );
        } else {
            assert_eq!(o.as_slice(), g.data.as_slice(), "{stem}: {}", g.name);
        }
    }
}

const PHASEC_8320_FIXTURES: &[(&str, &str)] = &[
    ("p_a_rich_safe", "epf"),
    ("p_a_str_fixed", "epf"),
    ("p_a_str_len0", "epf"),
    ("p_a_date_time", "epf"),
    ("p_erf_rich_safe", "erf"),
    ("p_ts_props", "epf"),
    ("p_ts_two", "epf"),
    ("p_ts_noattrs", "epf"),
    ("p_ts_ref_cfg", "epf"),
    ("p_tpl_html", "epf"),
    ("p_tpl_addin_synth", "epf"),
    ("p_tpl_appearance", "epf"),
    ("p_tpl_dcs_props", "erf"),
    ("p_tpl_mxl_props", "epf"),
    ("x_epf_rich", "epf"),
    ("x_form_ordinary", "epf"),
    ("p_ref_cat_cfg", "epf"),
    ("p_ref_choicefolders_cfg", "epf"),
    ("p_ref_choiceform_cat_cfg", "epf"),
    ("p_ref_choiceform_own_cfg", "epf"),
    ("p_ref_choiceparams_cfg", "epf"),
    ("p_ref_composite_all_cfg", "epf"),
    ("p_ref_composite_cfg", "epf"),
    ("p_ref_doc_cfg", "epf"),
    ("p_ref_enum_cfg", "epf"),
];

#[test]
fn phasec_builds_equivalent_to_golden_8320() {
    for (stem, ext) in PHASEC_8320_FIXTURES {
        let built = build_8320(stem);
        let ours = container::read_container(&built).unwrap();
        let golden = container::read_epf(&fixture(&format!("{stem}.{ext}"))).unwrap();
        assert_phasec_equivalent(stem, &ours, &golden);
    }
}

const PHASEC_CROSS_FIXTURES: &[(&str, &str)] = &[
    ("p_a_rich_safe", "epf"),
    ("p_erf_rich_safe", "erf"),
    ("p_ts_props", "epf"),
    ("p_tpl_html", "epf"),
    ("p_tpl_dcs_props", "erf"),
    ("p_tpl_mxl_props", "epf"),
    ("x_epf_rich", "epf"),
    ("x_form_ordinary", "epf"),
];

#[test]
fn phasec_builds_equivalent_to_golden_8327_and_851() {
    for (platform, suffix) in [("8.3.27", "8327"), ("8.5.1", "851")] {
        for (stem, ext) in PHASEC_CROSS_FIXTURES {
            let built = build_on(platform, stem);
            let ours = container::read_container(&built).unwrap();
            let golden = container::read_epf(&fixture(&format!("{stem}_{suffix}.{ext}"))).unwrap();
            assert_phasec_equivalent(&format!("{stem}@{platform}"), &ours, &golden);
        }
    }
}

#[test]
fn phasec_builds_on_8323_match_8327_metadata_and_payloads_except_version() {
    // 8.3.23 использует те же кодеки MXL/форм, что 8.3.27; отличается только
    // запись version (код платформы 80323 вместо 80327).
    for (stem, ext) in PHASEC_CROSS_FIXTURES {
        let built = build_on("8.3.23", stem);
        let ours = container::read_container(&built).unwrap();
        let golden = container::read_epf(&fixture(&format!("{stem}_8327.{ext}"))).unwrap();
        let version = ours
            .iter()
            .find(|e| e.name == "version")
            .unwrap_or_else(|| panic!("{stem}@8.3.23: нет записи version"));
        assert_eq!(
            brace::write(&parse_brace(&version.data)).replace(['\r', '\n'], ""),
            "{{216,0,{80323,0}}}",
            "{stem}@8.3.23: version"
        );
        let ours_rest: Vec<Entry> = ours.into_iter().filter(|e| e.name != "version").collect();
        let golden_rest: Vec<Entry> = golden.into_iter().filter(|e| e.name != "version").collect();
        assert_phasec_equivalent(&format!("{stem}@8.3.23"), &ours_rest, &golden_rest);
    }
}

fn root_metadata_entry(entries: &[Entry]) -> Node {
    parse_brace(
        &entries
            .iter()
            .find(|e| e.name == "11111111-1111-4111-8111-111111111111")
            .expect("root metadata entry")
            .data,
    )
}

fn fixture_form_uuids(stem: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let dir = fixture(stem).join("Forms");
    let Ok(read) = std::fs::read_dir(&dir) else {
        return out;
    };
    for entry in read {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("xml") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        if let Some(pos) = text.find("uuid=\"")
            && let Some(end) = text[pos + 6..].find('"')
        {
            out.insert(text[pos + 6..pos + 6 + end].to_string());
        }
    }
    out
}

fn inner4_of(root: &Node) -> Vec<Node> {
    root.as_list().unwrap()[3].as_list().unwrap()[1]
        .as_list()
        .unwrap()[1]
        .as_list()
        .unwrap()
        .to_vec()
}

fn form_descriptor_version(entries: &[Entry], name: &str) -> String {
    let entry = entries
        .iter()
        .find(|e| e.name == name)
        .unwrap_or_else(|| panic!("нет дескриптора формы {name}"));
    let header = parse_brace(&entry.data);
    let node = &header.as_list().unwrap()[1].as_list().unwrap()[1]
        .as_list()
        .unwrap()[1]
        .as_list()
        .unwrap()[0];
    match node {
        Node::Atom(s) => s.clone(),
        other => panic!("версия заголовка формы не атом: {other:?}"),
    }
}

#[test]
fn phasec_cross_platform_erf_inner4_and_form_headers() {
    for (platform, inner_version, inner_len, managed_desc, ordinary_desc) in [
        ("8.3.20", "4", 13, "13", "13"),
        ("8.3.27", "4", 13, "13", "13"),
        ("8.5.1", "5", 14, "14", "14"),
        ("8.5.4", "5", 14, "15", "15"),
    ] {
        let erf = container::read_container(&build_on(platform, "p_erf_rich_safe")).unwrap();
        let root = root_metadata_entry(&erf);
        let inner4 = inner4_of(&root);
        assert_eq!(inner4.len(), inner_len, "{platform}: длина inner4 ERF");
        assert_eq!(
            inner4[0],
            Node::atom(inner_version),
            "{platform}: версия inner4 ERF"
        );
        assert_eq!(
            inner4[11],
            Node::atom("66666666-6666-4666-8666-666666666666"),
            "{platform}: aux form UUID в inner4"
        );
        if inner_version == "5" {
            assert_eq!(
                inner4[12],
                Node::atom("00000000-0000-0000-0000-000000000000")
            );
            assert_eq!(
                inner4[13],
                Node::atom("00000000-0000-0000-0000-000000000000")
            );
        } else {
            assert_eq!(
                inner4[12],
                Node::atom("00000000-0000-0000-0000-000000000000")
            );
            assert_eq!(inner4.len(), 13);
        }
        assert_eq!(
            form_descriptor_version(&erf, "55555555-5555-4555-8555-555555555555"),
            managed_desc,
            "{platform}: дескриптор управляемой формы ERF"
        );
        assert_eq!(
            form_descriptor_version(&erf, "66666666-6666-4666-8666-666666666666"),
            managed_desc,
            "{platform}: дескриптор вспомогательной формы ERF"
        );

        let epf = container::read_container(&build_on(platform, "x_epf_rich")).unwrap();
        let root_epf = root_metadata_entry(&epf);
        let epf_inner4 = inner4_of(&root_epf);
        assert_eq!(epf_inner4.len(), 7, "{platform}: inner4 EPF не меняется");
        assert_eq!(epf_inner4[0], Node::atom("4"));

        let ordinary = container::read_container(&build_on(platform, "x_form_ordinary")).unwrap();
        assert_eq!(
            form_descriptor_version(&ordinary, "c34c330a-991a-4ec9-a0ad-73c04c6a6fc3"),
            ordinary_desc,
            "{platform}: дескриптор обычной формы"
        );
        let payload = ordinary
            .iter()
            .find(|e| e.name == "c34c330a-991a-4ec9-a0ad-73c04c6a6fc3.0")
            .unwrap();
        let inner = container::read_raw_container(&payload.data).unwrap();
        assert_eq!(
            inner.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["form", "module"],
            "{platform}: .0 обычной формы не меняется"
        );
    }
}

#[test]
fn phasec_builds_on_854_match_851_metadata_and_payloads() {
    for (stem, ext) in PHASEC_CROSS_FIXTURES {
        let b854 = container::read_container(&build_on("8.5.4", stem)).unwrap();
        let g851 = container::read_epf(&fixture(&format!("{stem}_851.{ext}"))).unwrap();
        assert_eq!(
            b854.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            g851.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            "{stem}: имена записей 8.5.4 vs 8.5.1"
        );
        let b854_root = root_metadata_entry(&b854);
        let g851_root = root_metadata_entry(&g851);
        assert_eq!(
            b854_root, g851_root,
            "{stem}: корневой заголовок метаданных 8.5.4 совпадает с 8.5.1"
        );
        let map: HashMap<_, _> = b854.iter().map(|e| (e.name.as_str(), &e.data)).collect();
        let form_uuids = fixture_form_uuids(stem);
        for g in &g851 {
            if matches!(g.name.as_str(), "versions" | "version") {
                continue;
            }
            let base_name = g.name.strip_suffix(".0").unwrap_or(&g.name);
            if form_uuids.contains(base_name) {
                // Дескрипторы и form0 форм 4/59 отличаются v14→v15 (фаза B).
                continue;
            }
            if g.data.starts_with(&[0xff, 0xff, 0xff, 0x7f]) {
                let gi = container::read_raw_container(&g.data).unwrap();
                let oi = container::read_raw_container(map[g.name.as_str()]).unwrap();
                assert_eq!(gi.len(), oi.len());
                for (a, b) in gi.iter().zip(oi.iter()) {
                    assert_eq!(a.name, b.name, "{stem}@8.5.4: {}", g.name);
                    assert_eq!(a.data, b.data, "{stem}@8.5.4: {}", g.name);
                }
                continue;
            }
            if is_dcs_envelope(&g.data) {
                // DCS .0 — raw XML fallback; не сравниваем с конвертом платформы.
                continue;
            }
            let o = map[g.name.as_str()];
            if g.data.starts_with(&BOM) && g.data.get(3) == Some(&b'{') {
                assert_eq!(
                    parse_brace(&g.data),
                    parse_brace(o),
                    "{stem}@8.5.4: {}",
                    g.name
                );
            } else {
                assert_eq!(o.as_slice(), g.data.as_slice(), "{stem}@8.5.4: {}", g.name);
            }
        }
        let version = parse_brace(&b854.iter().find(|e| e.name == "version").unwrap().data);
        assert_eq!(
            brace::write(&version).replace(['\r', '\n'], ""),
            "{{216,0,{80504,0}}}",
            "{stem}@8.5.4: version"
        );
    }
}

#[test]
fn phasec_builds_on_all_profiles() {
    let bundle = bundle_combined();
    let platforms = ["8.3.20", "8.3.23", "8.3.27", "8.5.1", "8.5.4"];
    let stems = [
        "p_a_rich_safe",
        "p_erf_rich_safe",
        "p_ts_props",
        "p_ts_two",
        "p_ts_noattrs",
        "p_ts_ref_cfg",
        "p_tpl_html",
        "p_tpl_addin_synth",
        "p_tpl_appearance",
        "p_tpl_dcs_props",
        "p_tpl_mxl_props",
        "x_epf_rich",
        "x_form_ordinary",
        "p_ref_cat_cfg",
        "p_ref_choiceform_cat_cfg",
        "p_ref_choiceparams_cfg",
        "p_ref_composite_all_cfg",
        "p_ref_choicefolders_cfg",
        "p_ref_choiceform_own_cfg",
    ];
    for platform in platforms {
        let profile = bundle
            .resolve(&ProfileSelector::new().platform(platform))
            .unwrap();
        for stem in stems {
            let built = epf::build_epf_bytes_with_config(
                &fixture(&format!("{stem}.xml")),
                Some(&fixture("cf_ref")),
                profile,
            )
            .unwrap_or_else(|e| panic!("{stem} на {platform}: {e}"));
            let entries = container::read_container(&built)
                .unwrap_or_else(|e| panic!("{stem} на {platform}: контейнер: {e}"));
            assert!(
                entries
                    .iter()
                    .any(|e| e.name == "11111111-1111-4111-8111-111111111111"),
                "{stem} на {platform}: нет корневой записи метаданных"
            );
        }
    }
}

fn mxl_payload_from_epf(path: &Path) -> Vec<u8> {
    let entries = container::read_epf(path).unwrap();
    entries
        .into_iter()
        .find(|e| e.name.ends_with(".0") && e.data.starts_with(b"MOXCEL\0"))
        .expect("MXL payload")
        .data
}

#[test]
fn phasec_mxl_version_depends_on_platform() {
    let xml = std::fs::read_to_string(fixture(
        "p_tpl_mxl_props/Templates/МакетMxl/Ext/Template.xml",
    ))
    .unwrap();
    let golden_8320 = mxl_payload_from_epf(&fixture("p_tpl_mxl_props.epf"));
    let golden_8327 = mxl_payload_from_epf(&fixture("p_tpl_mxl_props_8327.epf"));
    let golden_851 = mxl_payload_from_epf(&fixture("p_tpl_mxl_props_851.epf"));
    for code in [80320u32, 80321] {
        let built = mxl::build_mxl_bytes_with_platform(&xml, code).unwrap();
        assert_eq!(built.as_slice(), golden_8320.as_slice(), "MXL {code}");
    }
    for code in [80322u32, 80323, 80327] {
        let built = mxl::build_mxl_bytes_with_platform(&xml, code).unwrap();
        assert_eq!(built.as_slice(), golden_8327.as_slice(), "MXL {code}");
    }
    for code in [80501u32, 80504] {
        let built = mxl::build_mxl_bytes_with_platform(&xml, code).unwrap();
        assert_eq!(built.as_slice(), golden_851.as_slice(), "MXL {code}");
    }
    assert_eq!(&golden_8320[..11], &golden_851[..11]);
    assert_eq!(&golden_8320[13..16], &golden_851[13..16]);
    // Явная проверка версии в заголовке MOXCEL: 8.3.20/21 — 11, 8.3.22+ — 12.
    assert_eq!(u16::from_le_bytes([golden_8320[11], golden_8320[12]]), 11);
    assert_eq!(u16::from_le_bytes([golden_8327[11], golden_8327[12]]), 12);
    assert_eq!(u16::from_le_bytes([golden_851[11], golden_851[12]]), 12);
}

fn copy_dir_all(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let ty = entry.file_type().unwrap();
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), &to).unwrap();
        }
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "onec-epf-phasec-test-{}-{tag}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn build_edited_xml(stem: &str, edit: impl FnOnce(String) -> String) -> Result<Vec<u8>, String> {
    let dir = temp_dir(stem);
    let dst_dir = dir.join(stem);
    copy_dir_all(&fixture(stem), &dst_dir);
    let xml = std::fs::read_to_string(fixture(&format!("{stem}.xml"))).unwrap();
    let xml = edit(xml);
    let xml_path = dir.join(format!("{stem}.xml"));
    std::fs::write(&xml_path, xml).unwrap();
    let bundle = bundle_8320();
    let res = epf::build_epf_bytes_with_config(&xml_path, Some(&fixture("cf_ref")), &bundle);
    let _ = std::fs::remove_dir_all(&dir);
    res
}

fn build_with_tree_edit(stem: &str, edit_dir: impl FnOnce(&Path)) -> Result<Vec<u8>, String> {
    let dir = temp_dir(stem);
    let dst_dir = dir.join(stem);
    copy_dir_all(&fixture(stem), &dst_dir);
    edit_dir(&dst_dir);
    let xml_path = dir.join(format!("{stem}.xml"));
    std::fs::copy(fixture(&format!("{stem}.xml")), &xml_path).unwrap();
    let bundle = bundle_8320();
    let res = epf::build_epf_bytes_with_config(&xml_path, Some(&fixture("cf_ref")), &bundle);
    let _ = std::fs::remove_dir_all(&dir);
    res
}

fn replace_once(text: String, old: &str, new: &str) -> String {
    assert!(text.contains(old), "нет фрагмента {old}");
    text.replacen(old, new, 1)
}

#[test]
fn phasec_rejects_bad_attribute_types_and_values() {
    let err = build_edited_xml("p_a_rich_safe", |xml| {
        replace_once(
            xml,
            "<v8:Type>xs:string</v8:Type>",
            "<v8:Type>xs:int</v8:Type>",
        )
    })
    .unwrap_err();
    assert!(
        err.contains("xs:int") && err.contains("не поддержан"),
        "{err}"
    );

    let err = build_edited_xml("p_a_str_fixed", |xml| {
        replace_once(
            xml,
            "<v8:AllowedLength>Fixed</v8:AllowedLength>",
            "<v8:AllowedLength>Unknown</v8:AllowedLength>",
        )
    })
    .unwrap_err();
    assert!(
        err.contains("AllowedLength") && err.contains("Unknown"),
        "{err}"
    );

    let err = build_edited_xml("p_a_date_time", |xml| {
        replace_once(
            xml,
            "<v8:DateFractions>Time</v8:DateFractions>",
            "<v8:DateFractions>DateOnly</v8:DateFractions>",
        )
    })
    .unwrap_err();
    assert!(
        err.contains("DateFractions") && err.contains("DateOnly"),
        "{err}"
    );

    let err = build_edited_xml("p_a_rich_safe", |xml| {
        replace_once(
            xml,
            r#"<MinValue xsi:type="xs:decimal">0</MinValue>"#,
            r#"<MinValue xsi:type="xs:decimal">abc</MinValue>"#,
        )
    })
    .unwrap_err();
    assert!(
        err.contains("MinValue") && err.contains("не число"),
        "{err}"
    );

    let err = build_edited_xml("p_a_rich_safe", |xml| {
        replace_once(
            xml,
            "<Name>РеквизитСтрока</Name>",
            "<Name>РеквизитСтрока</Name><UnknownProp/>",
        )
    })
    .unwrap_err();
    assert!(
        err.contains("UnknownProp") && err.contains("не поддержано"),
        "{err}"
    );
}

#[test]
fn phasec_rejects_platform_disallowed_attribute_props() {
    for (tag, value) in [
        ("FillFromFillingValue", "true"),
        ("FillFromFillingValue", "false"),
        (
            "FillValue",
            r#"<xr:DesignTimeRef>Catalog.ТестовыйОбъект.EmptyRef</xr:DesignTimeRef>"#,
        ),
        ("Use", "ForItem"),
    ] {
        let err = build_edited_xml("p_a_rich_safe", |xml| {
            let ins = if tag == "FillValue" {
                r#"<FillValue xsi:type="xr:DesignTimeRef">Catalog.ТестовыйОбъект.EmptyRef</FillValue>"#
                    .to_string()
            } else {
                format!("<{tag}>{value}</{tag}>")
            };
            replace_once(
                xml,
                "<ChoiceHistoryOnInput>DontUse</ChoiceHistoryOnInput>",
                &format!("<ChoiceHistoryOnInput>DontUse</ChoiceHistoryOnInput>{ins}"),
            )
        })
        .unwrap_err();
        assert!(
            err.contains(tag) && err.contains("отвергается платформой"),
            "{tag}: {err}"
        );
    }

    let err = build_edited_xml("p_a_rich_safe", |xml| {
        replace_once(
            xml,
            "<ChoiceParameterLinks/>",
            r#"<ChoiceParameterLinks><xr:Link><xr:Name>Отбор</xr:Name></xr:Link></ChoiceParameterLinks>"#,
        )
    })
    .unwrap_err();
    assert!(
        err.contains("ChoiceParameterLinks") && err.contains("синтаксис не установлен"),
        "{err}"
    );

    let err = build_edited_xml("p_a_rich_safe", |xml| {
        replace_once(
            xml,
            "<QuickChoice>Use</QuickChoice>",
            "<QuickChoice>true</QuickChoice>",
        )
    })
    .unwrap_err();
    assert!(
        err.contains("QuickChoice") && err.contains("булево"),
        "{err}"
    );

    let err = build_edited_xml("p_ref_cat_cfg", |xml| {
        replace_once(
            xml,
            "<ChoiceFoldersAndItems>Items</ChoiceFoldersAndItems>",
            "<ChoiceFoldersAndItems>Folders</ChoiceFoldersAndItems>",
        )
    })
    .unwrap_err();
    assert!(
        err.contains("ChoiceFoldersAndItems") && err.contains("Folders"),
        "{err}"
    );
}

#[test]
fn phasec_indexing_fulltext_datahistory_are_ignored() {
    let built = build_edited_xml("p_a_rich_safe", |xml| {
        replace_once(
            xml,
            "<ChoiceHistoryOnInput>DontUse</ChoiceHistoryOnInput>",
            "<ChoiceHistoryOnInput>DontUse</ChoiceHistoryOnInput><Indexing>DontIndex</Indexing><FullTextSearch>Use</FullTextSearch><DataHistory>Use</DataHistory>",
        )
    })
    .unwrap();
    let ours = container::read_container(&built).unwrap();
    let golden = container::read_epf(&fixture("p_a_rich_safe.epf")).unwrap();
    assert_eq!(
        root_metadata_entry(&ours),
        root_metadata_entry(&golden),
        "Indexing/FullTextSearch/DataHistory должны игнорироваться"
    );
}

#[test]
fn phasec_choice_refs_and_config_errors() {
    // Ссылочный тип без --config: понятная ошибка fail-closed.
    let bundle = bundle_8320();
    let err = epf::build_epf_bytes(&fixture("p_ref_cat_cfg.xml"), &bundle).unwrap_err();
    assert!(err.contains("каталог конфигурации"), "{err}");

    // Неизвестный объект конфигурации.
    let err = build_edited_xml("p_ref_cat_cfg", |xml| {
        replace_once(xml, "CatalogRef.ТестовыйОбъект", "CatalogRef.НетОбъекта")
    })
    .unwrap_err();
    assert!(
        err.contains("НетОбъекта.xml") || err.contains("НетОбъекта"),
        "{err}"
    );

    // ChoiceParameters: неподдерживаемый xsi:type.
    let err = build_edited_xml("p_ref_choiceparams_cfg", |xml| {
        replace_once(
            xml,
            r#"xsi:type="xr:DesignTimeRef""#,
            r#"xsi:type="xs:string""#,
        )
    })
    .unwrap_err();
    assert!(
        err.contains("ChoiceParameters") && err.contains("xr:DesignTimeRef"),
        "{err}"
    );

    // ChoiceParameters: DesignTimeRef поддержан только для EmptyRef.
    let err = build_edited_xml("p_ref_choiceparams_cfg", |xml| {
        replace_once(
            xml,
            "Catalog.ТестовыйОбъект.EmptyRef",
            "Catalog.ТестовыйОбъект.Ref",
        )
    })
    .unwrap_err();
    assert!(err.contains("EmptyRef"), "{err}");

    // ChoiceForm на форму конфигурации: несуществующая форма.
    let err = build_edited_xml("p_ref_choiceform_cat_cfg", |xml| {
        replace_once(
            xml,
            "Catalog.ТестовыйОбъект.Form.ФормаЭлемента",
            "Catalog.ТестовыйОбъект.Form.НетФормы",
        )
    })
    .unwrap_err();
    assert!(
        err.contains("НетФормы.xml") || err.contains("НетФормы"),
        "{err}"
    );
}

#[test]
fn phasec_rejects_bad_tabular_sections_and_templates() {
    let err = build_edited_xml("p_ts_props", |xml| {
        replace_once(
            xml,
            "<FillChecking>ShowError</FillChecking></Properties>",
            "<FillChecking>ShowError</FillChecking><Use>true</Use></Properties>",
        )
    })
    .unwrap_err();
    assert!(
        err.contains("Use") && err.contains("TabularSection"),
        "{err}"
    );

    let err = build_edited_xml("p_ts_props", |xml| {
        replace_once(
            xml,
            r#"category="TabularSectionRow""#,
            r#"category="TabularSectionRowUnknown""#,
        )
    })
    .unwrap_err();
    assert!(err.contains("TabularSectionRow"), "{err}");

    let err = build_with_tree_edit("p_tpl_addin_synth", |dir| {
        let path = dir.join("Templates/МакетAddin.xml");
        let text = std::fs::read_to_string(&path).unwrap();
        let text = text.replace(
            "<TemplateType>AddIn</TemplateType>",
            "<TemplateType>GeographicalMap</TemplateType>",
        );
        std::fs::write(&path, text).unwrap();
    })
    .unwrap_err();
    assert!(err.contains("GeographicalMap"), "{err}");

    let err = build_with_tree_edit("p_tpl_html", |dir| {
        let tpl = dir.join("Templates/МакетHtml/Ext");
        let html = std::fs::read(tpl.join("Template/ru.html")).unwrap();
        std::fs::remove_file(tpl.join("Template.xml")).unwrap();
        std::fs::write(tpl.join("Template.html"), html).unwrap();
    })
    .unwrap_err();
    assert!(
        err.contains("HTMLDocument") && err.contains("Template.html"),
        "{err}"
    );

    let err = build_with_tree_edit("p_tpl_html", |dir| {
        let path = dir.join("Templates/МакетHtml/Ext/Template.xml");
        let text = std::fs::read_to_string(&path).unwrap();
        let text = text.replace("<Page>ru</Page>", "<Page>ru</Page>\n\t<Page>en</Page>");
        std::fs::write(&path, text).unwrap();
    })
    .unwrap_err();
    assert!(err.contains("ровно одна страница"), "{err}");
}

fn mxl_doc(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<document xmlns="http://v8.1c.ru/8.2/data/spreadsheet" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">{body}</document>"#
    )
}

fn mxl_format_doc(format_inner: &str) -> String {
    mxl_doc(&format!(
        "<defaultFormatIndex>1</defaultFormatIndex><format>{format_inner}</format>"
    ))
}

fn mxl_cell_doc(cell_inner: &str) -> String {
    mxl_doc(&format!(
        "<rowsItem><index>0</index><row><c><c>{cell_inner}</c></c></row></rowsItem>"
    ))
}

#[test]
fn phasec_rejects_non_ascii_and_invalid_mxl_colors() {
    // M1: не-ASCII 6-байтный цвет не должен паниковать (fail-closed Err).
    for color in [
        "#aбbв", "#12345", "#1234567", "#gggggg", "#12345z", "#+12345",
    ] {
        let xml = mxl_format_doc(&format!("<backColor>{color}</backColor>"));
        let err = mxl::build_mxl_bytes(&xml)
            .map(|_| ())
            .expect_err(&format!("цвет {color} должен быть отвергнут"));
        assert!(
            err.contains("цвет") && err.contains("#RRGGBB"),
            "{color}: {err}"
        );
    }
    // Контроль: валидный #RRGGBB по-прежнему собирается.
    let ok = mxl::build_mxl_bytes(&mxl_format_doc("<backColor>#112233</backColor>")).unwrap();
    assert!(ok.starts_with(b"MOXCEL\0"));
}

#[test]
fn phasec_rejects_invalid_typed_values_and_sizes_in_mxl() {
    // M2: xs:decimal с мусором/неконечным — Err, не тихая строка S.
    for raw in ["abc", "NaN", "inf", "1e999", ""] {
        let xml = mxl_cell_doc(&format!(r#"<v xsi:type="xs:decimal">{raw}</v>"#));
        let err = mxl::build_mxl_bytes(&xml).map(|_| ()).unwrap_err();
        assert!(err.contains("xs:decimal"), "{raw:?}: {err}");
    }
    // xs:boolean: только true/false.
    for raw in ["maybe", "True", "1"] {
        let xml = mxl_cell_doc(&format!(r#"<v xsi:type="xs:boolean">{raw}</v>"#));
        let err = mxl::build_mxl_bytes(&xml).map(|_| ()).unwrap_err();
        assert!(err.contains("xs:boolean"), "{raw}: {err}");
    }
    // protection: только true/false.
    let err = mxl::build_mxl_bytes(&mxl_format_doc("<protection>abc</protection>"))
        .map(|_| ())
        .unwrap_err();
    assert!(err.contains("protection"), "{err}");
    // height шрифта: конечное число в допустимом диапазоне.
    for height in ["NaN", "inf", "1e999", "0", "-1", "5000"] {
        let xml = mxl_doc(&format!(
            r#"<font kind="Absolute" faceName="Arial" height="{height}"/>"#
        ));
        let err = mxl::build_mxl_bytes(&xml).map(|_| ()).unwrap_err();
        assert!(err.contains("font.height"), "{height}: {err}");
    }
    // Контроль: валидные значения собираются.
    let ok = mxl::build_mxl_bytes(&mxl_cell_doc(r#"<v xsi:type="xs:decimal">1.5</v>"#)).unwrap();
    assert!(ok.starts_with(b"MOXCEL\0"));
    let ok = mxl::build_mxl_bytes(&mxl_cell_doc(r#"<v xsi:type="xs:boolean">false</v>"#)).unwrap();
    assert!(ok.starts_with(b"MOXCEL\0"));
    let ok = mxl::build_mxl_bytes(&mxl_format_doc("<protection>true</protection>")).unwrap();
    assert!(ok.starts_with(b"MOXCEL\0"));
    let ok = mxl::build_mxl_bytes(&mxl_doc(
        r#"<font kind="Absolute" faceName="Arial" height="10"/>"#,
    ))
    .unwrap();
    assert!(ok.starts_with(b"MOXCEL\0"));
}

#[test]
fn phasec_rejects_out_of_range_mxl_row_ranges() {
    // M3: indexTo меньше index.
    let err = mxl::build_mxl_bytes(&mxl_doc(
        r#"<rowsItem><index>5</index><indexTo>3</indexTo><row/></rowsItem>"#,
    ))
    .map(|_| ())
    .unwrap_err();
    assert!(err.contains("indexTo") && err.contains("меньше"), "{err}");
    // Огромные/предельные indexTo и index: Err до цикла/аллокации.
    for to in ["600000", "1000001", "18446744073709551615"] {
        let err = mxl::build_mxl_bytes(&mxl_doc(&format!(
            r#"<rowsItem><index>0</index><indexTo>{to}</indexTo><row/></rowsItem>"#
        )))
        .map(|_| ())
        .unwrap_err();
        assert!(
            err.contains("предел") || err.contains("превышает"),
            "{to}: {err}"
        );
    }
    let err = mxl::build_mxl_bytes(&mxl_doc(
        r#"<rowsItem><index>2000000</index><row/></rowsItem>"#,
    ))
    .map(|_| ())
    .unwrap_err();
    assert!(err.contains("index") && err.contains("превышает"), "{err}");
    // Суммарное число строк сверх предела — Err.
    let mut rows = String::new();
    for i in 0..70u32 {
        let start = i * 1000;
        rows.push_str(&format!(
            r#"<rowsItem><index>{start}</index><indexTo>{}</indexTo><row/></rowsItem>"#,
            start + 999
        ));
    }
    let err = mxl::build_mxl_bytes(&mxl_doc(&rows))
        .map(|_| ())
        .unwrap_err();
    assert!(
        err.contains("суммарное число строк") && err.contains("предел"),
        "{err}"
    );
    // Контроль: корректные диапазоны собираются.
    for rows in [
        r#"<rowsItem><index>0</index><indexTo>1</indexTo><row/></rowsItem>"#,
        r#"<rowsItem><index>2</index><indexTo>2</indexTo><row/></rowsItem>"#,
        r#"<rowsItem><index>0</index><row/></rowsItem>"#,
    ] {
        let ok = mxl::build_mxl_bytes(&mxl_doc(rows)).unwrap();
        assert!(ok.starts_with(b"MOXCEL\0"), "{rows}");
    }
}

#[test]
fn phasec_rejects_path_like_names_from_xml() {
    // M4: имена форм/макетов/языка/типов из XML — только одиночный компонент пути.
    for bad in ["../Форма", "sub/Форма", "C:\\evil", "", ".", ".."] {
        let err = build_edited_xml("p_a_rich_safe", |xml| {
            replace_once(xml, "<Form>Форма</Form>", &format!("<Form>{bad}</Form>"))
        })
        .unwrap_err();
        assert!(
            err.contains("Form")
                && (err.contains("недопустим")
                    || err.contains("пустое имя")
                    || err.contains("недопустимые символы")),
            "{bad:?}: {err}"
        );
    }
    for bad in ["../МакетMxl", "sub\\МакетMxl", "", ".."] {
        let err = build_edited_xml("p_tpl_mxl_props", |xml| {
            replace_once(
                xml,
                "<Template>МакетMxl</Template>",
                &format!("<Template>{bad}</Template>"),
            )
        })
        .unwrap_err();
        assert!(
            err.contains("Template")
                && (err.contains("недопустим")
                    || err.contains("пустое имя")
                    || err.contains("недопустимые символы")),
            "{bad:?}: {err}"
        );
    }
    // Язык HTML-страницы из <Page>.
    for bad in ["../ru", "sub/ru", "C:\\ru", "..", ""] {
        let err = build_with_tree_edit("p_tpl_html", |dir| {
            let path = dir.join("Templates/МакетHtml/Ext/Template.xml");
            let text = std::fs::read_to_string(&path).unwrap();
            let text = replace_once(text, "<Page>ru</Page>", &format!("<Page>{bad}</Page>"));
            std::fs::write(&path, text).unwrap();
        })
        .unwrap_err();
        assert!(
            err.contains("Page") || err.contains("пустой"),
            "{bad:?}: {err}"
        );
    }
    // Имя объекта ссылочного типа из --config.
    for bad in ["sub/evil", "../evil", "C:\\evil"] {
        let err = build_edited_xml("p_ref_cat_cfg", |xml| {
            replace_once(
                xml,
                "CatalogRef.ТестовыйОбъект",
                &format!("CatalogRef.{bad}"),
            )
        })
        .unwrap_err();
        assert!(
            (err.contains("ссылочного типа") || err.contains("ссылочный тип"))
                && (err.contains("недопустим")
                    || err.contains("недопустимые символы")
                    || err.contains("пустое имя")),
            "{bad:?}: {err}"
        );
    }
    // Имя формы в ссылке ChoiceForm (Catalog.<Имя>.Form.<Форма>).
    for bad in ["sub/evil", "C:\\evil"] {
        let err = build_edited_xml("p_ref_choiceform_cat_cfg", |xml| {
            replace_once(
                xml,
                "Catalog.ТестовыйОбъект.Form.ФормаЭлемента",
                &format!("Catalog.{bad}.Form.ФормаЭлемента"),
            )
        })
        .unwrap_err();
        assert!(
            err.contains("ChoiceForm")
                && (err.contains("недопустим") || err.contains("недопустимые символы")),
            "{bad:?}: {err}"
        );
    }
}

#[test]
fn phasec_rejects_duplicate_containers_and_mxl_fields() {
    // M5: дубли контейнеров у корневого объекта.
    for (tag, inserted) in [
        ("Properties", "<Properties/>"),
        ("InternalInfo", "<InternalInfo/>"),
        ("ChildObjects", "<ChildObjects/>"),
    ] {
        let err = build_edited_xml("p_a_rich_safe", |xml| {
            replace_once(
                xml,
                "</ExternalDataProcessor>",
                &format!("{inserted}</ExternalDataProcessor>"),
            )
        })
        .unwrap_err();
        assert!(err.contains(tag) && err.contains("дважды"), "{tag}: {err}");
    }
    // Дубль Properties у Attribute.
    let err = build_edited_xml("p_ref_cat_cfg", |xml| {
        replace_once(
            xml,
            "</Properties></Attribute>",
            "</Properties><Properties/></Attribute>",
        )
    })
    .unwrap_err();
    assert!(
        err.contains("Attribute") && err.contains("Properties") && err.contains("дважды"),
        "{err}"
    );
    // Дубли контейнеров у TabularSection.
    for (tag, inserted) in [
        ("InternalInfo", "<InternalInfo/>"),
        ("Properties", "<Properties/>"),
        ("ChildObjects", "<ChildObjects/>"),
    ] {
        let err = build_edited_xml("p_ts_props", |xml| {
            replace_once(
                xml,
                "</TabularSection>",
                &format!("{inserted}</TabularSection>"),
            )
        })
        .unwrap_err();
        assert!(
            err.contains("TabularSection") && err.contains(tag) && err.contains("дважды"),
            "{tag}: {err}"
        );
    }
    // Дубль Properties у дескриптора Form.
    let err = build_with_tree_edit("p_a_rich_safe", |dir| {
        let path = dir.join("Forms/Форма.xml");
        let text = std::fs::read_to_string(&path).unwrap();
        let text = replace_once(text, "</Properties>", "</Properties><Properties/>");
        std::fs::write(&path, text).unwrap();
    })
    .unwrap_err();
    assert!(
        err.contains("Form") && err.contains("Properties") && err.contains("дважды"),
        "{err}"
    );
    // Дубль Properties у дескриптора Template.
    let err = build_with_tree_edit("p_tpl_mxl_props", |dir| {
        let path = dir.join("Templates/МакетMxl.xml");
        let text = std::fs::read_to_string(&path).unwrap();
        let text = replace_once(text, "</Properties>", "</Properties><Properties/>");
        std::fs::write(&path, text).unwrap();
    })
    .unwrap_err();
    assert!(
        err.contains("Template") && err.contains("Properties") && err.contains("дважды"),
        "{err}"
    );
    // Дубли полей MXL.
    for (tag, body) in [
        ("languageSettings", "<languageSettings/><languageSettings/>"),
        (
            "templateMode",
            "<templateMode>true</templateMode><templateMode>true</templateMode>",
        ),
        (
            "defaultFormatIndex",
            "<defaultFormatIndex>0</defaultFormatIndex><defaultFormatIndex>0</defaultFormatIndex>",
        ),
        ("height", "<height>1</height><height>1</height>"),
    ] {
        let err = mxl::build_mxl_bytes(&mxl_doc(body))
            .map(|_| ())
            .unwrap_err();
        assert!(err.contains(tag) && err.contains("дважды"), "{tag}: {err}");
    }
}

#[test]
fn phasec_rejects_bad_metadata_values_dates_refs_and_duplicates() {
    // M6: MinValue/MaxValue — только конечные числа.
    for bad in ["NaN", "inf", "1e999"] {
        let err = build_edited_xml("p_a_rich_safe", |xml| {
            replace_once(
                xml,
                r#"<MinValue xsi:type="xs:decimal">0</MinValue>"#,
                &format!(r#"<MinValue xsi:type="xs:decimal">{bad}</MinValue>"#),
            )
        })
        .unwrap_err();
        assert!(
            err.contains("MinValue") && err.contains("не число"),
            "{bad}: {err}"
        );
    }
    // Даты: проверка диапазонов (месяц/день/високосность/время).
    for bad in [
        "9999-99-99T99:99:99",
        "2023-02-29T00:00:00",
        "2024-13-01T00:00:00",
        "2024-01-01T24:00:00",
        "2024-01-01T00:60:00",
        "0000-01-01T00:00:00",
    ] {
        let err = build_edited_xml("p_a_rich_safe", |xml| {
            replace_once(
                xml,
                r#"<MinValue xsi:type="xs:decimal">0</MinValue>"#,
                &format!(r#"<MinValue xsi:type="xs:dateTime">{bad}</MinValue>"#),
            )
        })
        .unwrap_err();
        assert!(
            err.contains("MinValue")
                && (err.contains("недопустим") || err.contains("не в формате")),
            "{bad}: {err}"
        );
    }
    // Контроль: корректная дата (29.02 високосного года) собирается.
    build_edited_xml("p_a_rich_safe", |xml| {
        replace_once(
            xml,
            r#"<MinValue xsi:type="xs:decimal">0</MinValue>"#,
            r#"<MinValue xsi:type="xs:dateTime">2024-02-29T23:59:59</MinValue>"#,
        )
    })
    .unwrap();
    // DefaultForm/AuxiliaryForm: полный формат, префикс объекта и точный регистр.
    for bad in [
        "Произвольный.Префикс.Форма",
        "ExternalDataProcessor.Другой.Form.Форма",
        "ExternalDataProcessor.p_a_rich_safe.Form.форма",
        "ExternalDataProcessor.p_a_rich_safe.Форма",
    ] {
        let err = build_edited_xml("p_a_rich_safe", |xml| {
            replace_once(
                xml,
                "<DefaultForm>ExternalDataProcessor.p_a_rich_safe.Form.Форма</DefaultForm>",
                &format!("<DefaultForm>{bad}</DefaultForm>"),
            )
        })
        .unwrap_err();
        assert!(err.contains("DefaultForm"), "{bad}: {err}");
    }
    // Дубли ChoiceParameters и атрибут name в чужом пространстве имён.
    let err = build_edited_xml("p_ref_choiceparams_cfg", |xml| {
        replace_once(
            xml,
            r#"<ChoiceParameters><app:item name="Отбор.Активен"><app:value xsi:type="xr:DesignTimeRef">Catalog.ТестовыйОбъект.EmptyRef</app:value></app:item></ChoiceParameters>"#,
            r#"<ChoiceParameters><app:item name="Отбор.Активен"><app:value xsi:type="xr:DesignTimeRef">Catalog.ТестовыйОбъект.EmptyRef</app:value></app:item><app:item name="Отбор.Активен"><app:value xsi:type="xr:DesignTimeRef">Catalog.ТестовыйОбъект.EmptyRef</app:value></app:item></ChoiceParameters>"#,
        )
    })
    .unwrap_err();
    assert!(
        err.contains("ChoiceParameters") && err.contains("Отбор.Активен") && err.contains("дважды"),
        "{err}"
    );
    let err = build_edited_xml("p_ref_choiceparams_cfg", |xml| {
        replace_once(
            xml,
            r#"<app:item name="Отбор.Активен">"#,
            r#"<app:item xr:name="Отбор.Активен">"#,
        )
    })
    .unwrap_err();
    assert!(err.contains("app:item") && err.contains("name"), "{err}");
    // Дублирующийся GeneratedType category=Ref в --config.
    let dir = temp_dir("dup-gen");
    copy_dir_all(&fixture("cf_ref"), &dir.join("cf"));
    let cat = dir.join("cf/Catalogs/ТестовыйОбъект.xml");
    let text = std::fs::read_to_string(&cat).unwrap();
    let start_tag = r#"<xr:GeneratedType name="CatalogRef.ТестовыйОбъект" category="Ref">"#;
    let start = text
        .find(start_tag)
        .unwrap_or_else(|| panic!("нет GeneratedType Ref в cf_ref"));
    let close = "</xr:GeneratedType>";
    let end = text[start..].find(close).unwrap() + start + close.len();
    let dup = text[start..end].to_string();
    std::fs::write(&cat, format!("{}{}{}", &text[..end], dup, &text[end..])).unwrap();
    copy_dir_all(&fixture("p_ref_cat_cfg"), &dir.join("p_ref_cat_cfg"));
    let xml_path = dir.join("p_ref_cat_cfg.xml");
    std::fs::copy(fixture("p_ref_cat_cfg.xml"), &xml_path).unwrap();
    let bundle = bundle_8320();
    let err =
        epf::build_epf_bytes_with_config(&xml_path, Some(&dir.join("cf")), &bundle).unwrap_err();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        err.contains("GeneratedType") && err.contains("дублир"),
        "{err}"
    );
}

#[test]
fn phasec_validates_mxl_datetime_values() {
    // G1/M9: xs:dateTime в MXL-ячейке — полный формат и диапазоны.
    for bad in [
        "9999-99-99T99:99:99",
        "2023-02-29T00:00:00",
        "2024-13-01T00:00:00",
        "2024-00-10T00:00:00",
        "2024-01-01T24:00:00",
        "2024-01-01T00:60:00",
        "2024-01-01T00:00:60",
        "0000-01-01T00:00:00",
        "2024-02-29 23:59:59",
        "2024/02/29T23:59:59",
        "2024-02-29T23-59-59",
        "2024-02-29T23:59:59Z",
        "2024-2-29T23:59:59",
    ] {
        let xml = mxl_cell_doc(&format!(r#"<v xsi:type="xs:dateTime">{bad}</v>"#));
        let err = mxl::build_mxl_bytes(&xml).map(|_| ()).unwrap_err();
        assert!(
            err.contains("cell.v") && (err.contains("не в формате") || err.contains("недопустим")),
            "{bad}: {err}"
        );
    }
    // Контроль: валидные даты (включая 29.02 високосного) собираются.
    for ok in [
        "2024-02-29T23:59:59",
        "0001-01-01T00:00:00",
        "2000-02-29T12:34:56",
    ] {
        let xml = mxl_cell_doc(&format!(r#"<v xsi:type="xs:dateTime">{ok}</v>"#));
        let built = mxl::build_mxl_bytes(&xml).unwrap();
        assert!(built.starts_with(b"MOXCEL\0"), "{ok}");
    }
    // Остальные типы не сломаны (контроль).
    let ok = mxl::build_mxl_bytes(&mxl_cell_doc(
        r#"<v xsi:type="xs:string">2024-02-29T23:59:59</v>"#,
    ))
    .unwrap();
    assert!(ok.starts_with(b"MOXCEL\0"));
}

#[test]
fn phasec_rejects_negative_format_sizes_auxiliary_form_and_nested_mxl_duplicates() {
    // G2/M10: отрицательные height/width формата MXL.
    let err = mxl::build_mxl_bytes(&mxl_format_doc("<height>-1</height>"))
        .map(|_| ())
        .unwrap_err();
    assert!(
        err.contains("format.height") && err.contains("диапазона"),
        "{err}"
    );
    let err = mxl::build_mxl_bytes(&mxl_format_doc("<width>-5</width>"))
        .map(|_| ())
        .unwrap_err();
    assert!(
        err.contains("format.width") && err.contains("диапазона"),
        "{err}"
    );
    let ok = mxl::build_mxl_bytes(&mxl_format_doc("<height>0</height><width>10</width>")).unwrap();
    assert!(ok.starts_with(b"MOXCEL\0"));
    // G2/M10: AuxiliaryForm — тот же полный формат и точный регистр.
    for bad in [
        "Произвольный.Префикс.Форма",
        "ExternalDataProcessor.Другой.Form.Форма",
        "ExternalDataProcessor.p_a_rich_safe.Form.форма",
        "ExternalDataProcessor.p_a_rich_safe.Форма",
    ] {
        let err = build_edited_xml("p_a_rich_safe", |xml| {
            replace_once(
                xml,
                "<AuxiliaryForm></AuxiliaryForm>",
                &format!("<AuxiliaryForm>{bad}</AuxiliaryForm>"),
            )
        })
        .unwrap_err();
        assert!(err.contains("AuxiliaryForm"), "{bad}: {err}");
    }
    build_edited_xml("p_a_rich_safe", |xml| {
        replace_once(
            xml,
            "<AuxiliaryForm></AuxiliaryForm>",
            "<AuxiliaryForm>ExternalDataProcessor.p_a_rich_safe.Form.Форма</AuxiliaryForm>",
        )
    })
    .unwrap();
    // G2/M10: вложенные дубли MXL отвергаются fail-closed.
    for (tag, body) in [
        (
            "currentLanguage",
            "<languageSettings><currentLanguage>ru</currentLanguage><currentLanguage>en</currentLanguage></languageSettings>",
        ),
        (
            "defaultLanguage",
            "<languageSettings><defaultLanguage>ru</defaultLanguage><defaultLanguage>en</defaultLanguage></languageSettings>",
        ),
        ("row", "<rowsItem><index>0</index><row/><row/></rowsItem>"),
        ("size", "<columns><size>1</size><size>2</size></columns>"),
        ("id", "<columns><id>a</id><id>b</id></columns>"),
        (
            "formatIndex",
            "<columns><formatIndex>0</formatIndex><formatIndex>1</formatIndex></columns>",
        ),
        (
            "name",
            r#"<namedItem xsi:type="NamedItemCells"><name>A</name><name>B</name></namedItem>"#,
        ),
        (
            "area",
            r#"<namedItem xsi:type="NamedItemCells"><name>A</name><area><type>Rows</type></area><area><type>Rows</type></area></namedItem>"#,
        ),
        (
            "cell.f",
            "<rowsItem><index>0</index><row><c><c><f>0</f><f>1</f></c></c></row></rowsItem>",
        ),
        (
            "cell.v",
            r#"<rowsItem><index>0</index><row><c><c><v xsi:type="xs:string">a</v><v xsi:type="xs:string">b</v></c></c></row></rowsItem>"#,
        ),
        (
            "cell.r",
            "<rowsItem><index>0</index><row><c><c><r>1</r><r>2</r></c></c></row></rowsItem>",
        ),
    ] {
        let err = mxl::build_mxl_bytes(&mxl_doc(body))
            .map(|_| ())
            .unwrap_err();
        assert!(err.contains(tag) && err.contains("дважды"), "{tag}: {err}");
    }
    // Контроль: язык, строка, колонки и ячейка без дублей собираются.
    let ok = mxl::build_mxl_bytes(&mxl_doc(
        r#"<languageSettings><currentLanguage>ru</currentLanguage><defaultLanguage>ru</defaultLanguage><languageInfo><id>ru</id><code>Русский</code><description>Русский</description></languageInfo></languageSettings><columns><size>1</size><id>c</id><formatIndex>1</formatIndex><columnsItem><index>0</index><column><formatIndex>1</formatIndex></column></columnsItem></columns><rowsItem><index>0</index><row><c><c><f>1</f><v xsi:type="xs:string">x</v></c></c></row></rowsItem><namedItem xsi:type="NamedItemCells"><name>A</name><area><type>Rows</type><beginRow>0</beginRow><endRow>0</endRow></area></namedItem><format><width>10</width></format>"#,
    ))
    .unwrap();
    assert!(ok.starts_with(b"MOXCEL\0"));
}

fn build_edited_tree_with_cf(stem: &str, edit_dir: impl FnOnce(&Path)) -> Result<Vec<u8>, String> {
    let dir = temp_dir(&format!("{stem}-cf"));
    let dst_dir = dir.join(stem);
    copy_dir_all(&fixture(stem), &dst_dir);
    edit_dir(&dst_dir);
    let xml_path = dir.join(format!("{stem}.xml"));
    std::fs::copy(fixture(&format!("{stem}.xml")), &xml_path).unwrap();
    let bundle = bundle_8320();
    let res = epf::build_epf_bytes_with_config(&xml_path, Some(&fixture("cf")), &bundle);
    let _ = std::fs::remove_dir_all(&dir);
    res
}

#[test]
fn phasec_rejects_path_like_refs_in_form_layout_config() {
    // G3/M8: ссылки layout формы в --config проверяются так же, как в epf.rs.
    // Контроль: легитимная форма с cf-ссылками (ChoiceForm, cfg-тип, CommonCommand)
    // собирается как раньше.
    build_edited_tree_with_cf("Oracle449Form", |_| {}).unwrap();
    build_edited_tree_with_cf("Oracle449Features", |_| {}).unwrap();

    // ChoiceForm 4-part: <Вид>.<Имя>.Form.<Форма> — разделитель в имени.
    for bad in [
        "Catalog.sub/evil.Form.ФормаВыбора",
        "Catalog.C:\\evil.Form.ФормаВыбора",
    ] {
        let err = build_edited_tree_with_cf("Oracle449Form", |dir| {
            let path = dir.join("Forms/Форма/Ext/Form.xml");
            let text = std::fs::read_to_string(&path).unwrap();
            let text = replace_once(
                text,
                "<ChoiceForm>Catalog.Склады.Form.ФормаВыбора</ChoiceForm>",
                &format!("<ChoiceForm>{bad}</ChoiceForm>"),
            );
            std::fs::write(&path, text).unwrap();
        })
        .unwrap_err();
        assert!(
            err.contains("ссылка") && err.contains("недопустимые символы"),
            "{bad}: {err}"
        );
    }
    // 2-part ссылка метаданных <Вид>.<Имя> -> resolve_metadata_uuid.
    for bad in ["Catalog.sub/evil", "Catalog.C:\\evil"] {
        let err = build_edited_tree_with_cf("Oracle449Form", |dir| {
            let path = dir.join("Forms/Форма/Ext/Form.xml");
            let text = std::fs::read_to_string(&path).unwrap();
            let text = replace_once(
                text,
                "<ChoiceForm>Catalog.Склады.Form.ФормаВыбора</ChoiceForm>",
                &format!("<ChoiceForm>{bad}</ChoiceForm>"),
            );
            std::fs::write(&path, text).unwrap();
        })
        .unwrap_err();
        assert!(
            err.contains("метаданные") && err.contains("недопустимые символы"),
            "{bad}: {err}"
        );
    }
    // Тип конфигурации cfg:CatalogRef.<Имя> в атрибуте layout формы.
    for bad in ["CatalogRef.sub/evil", "CatalogRef.C:\\evil"] {
        let err = build_edited_tree_with_cf("Oracle449Features", |dir| {
            let path = dir.join("Forms/Форма/Ext/Form.xml");
            let text = std::fs::read_to_string(&path).unwrap();
            let text = replace_once(text, "cfg:CatalogRef.Склады", &format!("cfg:{bad}"));
            std::fs::write(&path, text).unwrap();
        })
        .unwrap_err();
        assert!(
            err.contains("тип") && err.contains("недопустимые символы"),
            "{bad}: {err}"
        );
    }
    // CommonCommand.<Имя> в CommandInterface layout формы.
    for bad in ["CommonCommand.../evil", "CommonCommand.C:\\evil"] {
        let err = build_edited_tree_with_cf("Oracle449Features", |dir| {
            let path = dir.join("Forms/Форма/Ext/Form.xml");
            let text = std::fs::read_to_string(&path).unwrap();
            let text = replace_once(text, "CommonCommand.АвтономнаяРабота", bad);
            std::fs::write(&path, text).unwrap();
        })
        .unwrap_err();
        assert!(
            err.contains("команда") && err.contains("недопустимые символы"),
            "{bad}: {err}"
        );
    }
}
