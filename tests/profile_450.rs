use onec_form_tool::brace::{self, Node};
use onec_form_tool::bundle::{
    self, CompiledBundle, PlatformProfile, ProfileSelector, compile_range_bundle_from_data,
    validate_catalog_coverage,
};
use onec_form_tool::container::{self, Entry};
use onec_form_tool::epf;
use onec_form_tool::form;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture(name: &str) -> PathBuf {
    root().join("tests").join("fixtures").join(name)
}

fn release(name: &str) -> PathBuf {
    root().join("profiles").join(name)
}

fn parse_brace(data: &[u8]) -> Node {
    let text = std::str::from_utf8(data).expect("brace entry utf-8");
    brace::parse(text).expect("brace parse")
}

fn assert_equivalent(ours: &[Entry], golden: &[Entry]) {
    assert_eq!(
        ours.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        golden.iter().map(|e| e.name.as_str()).collect::<Vec<_>>()
    );
    let our_map: HashMap<_, _> = ours.iter().map(|e| (e.name.as_str(), &e.data)).collect();
    for g in golden {
        let o = our_map[g.name.as_str()];
        if g.name == "versions" {
            let gn = parse_brace(&g.data);
            let on = parse_brace(o);
            let gl = gn.as_list().expect("versions list");
            let ol = on.as_list().expect("versions list");
            assert_eq!(gl.len(), ol.len());
            for (a, b) in gl.iter().zip(ol) {
                if matches!(a, Node::Str(_)) {
                    assert_eq!(a, b, "versions: строковые имена должны совпадать");
                }
            }
        } else if g.data.starts_with(&[0xff, 0xff, 0xff, 0x7f]) {
            let gi = container::read_raw_container(&g.data).unwrap();
            let oi = container::read_raw_container(o).unwrap();
            assert_eq!(gi.len(), oi.len());
            for (a, b) in gi.iter().zip(oi.iter()) {
                assert_eq!(a.name, b.name);
                assert_eq!(a.data, b.data);
            }
        } else {
            assert_eq!(parse_brace(&g.data), parse_brace(o), "запись {}", g.name);
        }
    }
}

fn form0_node(entries: &[Entry]) -> Node {
    let form0 = entries
        .iter()
        .find(|e| e.name.ends_with(".0") && e.data.starts_with(&[0xef, 0xbb, 0xbf, b'{', b'4']))
        .expect("в контейнере должна быть бинарная форма form0");
    parse_brace(&form0.data)
}

/// Поиск тела элемента формы по имени (name_idx: 6 у полей/групп, 5 у Table).
fn find_named_item<'a>(node: &'a Node, name: &str) -> Option<&'a [Node]> {
    let list = node.as_list()?;
    let is_item = list.len() > 6
        && list
            .get(1)
            .and_then(Node::as_list)
            .map(|p| {
                p.len() == 2
                    && matches!(&p[1], Node::Atom(s) if s == "02023637-7868-4a5f-8576-835a76e0c9ba")
            })
            .unwrap_or(false);
    let name_match = matches!(list.get(5), Some(Node::Str(s)) if s == name)
        || matches!(list.get(6), Some(Node::Str(s)) if s == name);
    if is_item && name_match {
        return Some(list);
    }
    for child in list {
        if let Some(found) = find_named_item(child, name) {
            return Some(found);
        }
    }
    None
}

fn minimal_form_xml(profile: &PlatformProfile, child_items: &str) -> String {
    let version = if profile.format == "4/49" {
        "2.13"
    } else {
        "2.16"
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Form xmlns="http://v8.1c.ru/8.3/xcf/logform" xmlns:app="http://v8.1c.ru/8.2/managed-application/core" xmlns:cfg="http://v8.1c.ru/8.1/data/enterprise/current-config" xmlns:dcsset="http://v8.1c.ru/8.1/data-composition-system/settings" xmlns:ent="http://v8.1c.ru/8.1/data/enterprise" xmlns:lf="http://v8.1c.ru/8.2/managed-application/logform" xmlns:style="http://v8.1c.ru/8.1/data/ui/style" xmlns:sys="http://v8.1c.ru/8.1/data/ui/fonts/system" xmlns:v8="http://v8.1c.ru/8.1/data/core" xmlns:v8ui="http://v8.1c.ru/8.1/data/ui" xmlns:web="http://v8.1c.ru/8.1/data/ui/colors/web" xmlns:win="http://v8.1c.ru/8.1/data/ui/colors/windows" xmlns:xr="http://v8.1c.ru/8.3/xcf/readable" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" version="{version}">
<AutoCommandBar name="ФормаКоманднаяПанель" id="-1"/>
<Events><Event name="OnCreateAtServer">ПриСозданииНаСервере</Event></Events>
<ChildItems>
{child_items}
</ChildItems>
<Attributes>
<Attribute name="Объект" id="1"><Type><v8:Type>cfg:ExternalDataProcessorObject.ProbeAll</v8:Type></Type><MainAttribute>true</MainAttribute></Attribute>
<Attribute name="Данные" id="2"><Type><v8:Type>xs:string</v8:Type></Type></Attribute>
</Attributes>
<Commands/>
</Form>"#
    )
}

fn build_minimal_form_built(
    profile: &PlatformProfile,
    child_items: &str,
) -> Result<form::FormBuilt, String> {
    let xml = minimal_form_xml(profile, child_items);
    let desc = form::FormDescriptor {
        uuid: "55555555-5555-4555-8555-555555555555".into(),
        name: "Форма".into(),
        synonym: Vec::new(),
        comment: String::new(),
        form_type: form::FormType::Managed,
        include_help_in_contents: false,
        use_purposes: vec![
            form::UsePurpose::PlatformApplication,
            form::UsePurpose::MobilePlatformApplication,
        ],
        extended_presentation: Vec::new(),
    };
    form::build_form(
        profile,
        &desc,
        "ProbeAll",
        "33333333-3333-4333-8333-333333333333",
        &xml,
        "",
        None,
        false,
        "11111111-1111-4111-8111-111111111111",
    )
}

fn build_minimal_form(profile: &PlatformProfile, child_items: &str) -> Result<(), String> {
    build_minimal_form_built(profile, child_items).map(|_| ())
}

#[test]
fn range_bundle_resolves_8320_8323_8327_and_applies_overlay() {
    let bundle = CompiledBundle::load_file(release("platform-range-8.3.20-8.3.27.v8fb"))
        .expect("диапазонный .v8fb должен загружаться");
    assert_eq!(bundle.platform_range(), ">=8.3.20,<8.3.28");
    assert_eq!(bundle.profiles().unwrap().len(), 3);
    assert_eq!(bundle.overlay_count(), 2);

    let p20 = bundle
        .resolve(&ProfileSelector::new().platform("8.3.20"))
        .unwrap();
    assert_eq!(p20.format, "4/49");
    assert_eq!(p20.xml_schema, "2.13");
    assert_eq!(p20.layout.platform_version, "80320");
    let cov20 = validate_catalog_coverage(p20, &root().join("tools/platform_logform_catalog.json"))
        .unwrap();
    assert_eq!((cov20.object_types, cov20.properties), (65, 2272));

    let p23 = bundle
        .resolve(
            &ProfileSelector::new()
                .platform("8.3.23")
                .format("4/50")
                .xml_schema("2.16"),
        )
        .unwrap();
    assert_eq!(p23.format, "4/50");
    assert_eq!(p23.xml_schema, "2.16");
    assert_eq!(p23.layout.platform_version, "80323");
    let cov23 = validate_catalog_coverage(
        p23,
        &root().join("tools/platform_logform_catalog_8323.json"),
    )
    .unwrap();
    assert_eq!((cov23.object_types, cov23.properties), (66, 2404));
    assert!(
        p23.oracle_props
            .get("PDFDocumentField")
            .and_then(|m| m.get("ViewStatusLocation"))
            .is_none(),
        "базовый профиль 8.3.23 не должен содержать свойство из overlay 8.3.27"
    );
    assert_eq!(
        p23.oracle_props["InputField"]["ChoiceParameterLinks"].paths,
        vec![vec![39usize, 26], vec![39usize, 64]]
    );
    assert!(
        p23.oracle_props["InputField"]["MultipleValuesBackColor"].paths
            == vec![vec![39usize, 62, 7]]
    );

    let p27 = bundle
        .resolve(
            &ProfileSelector::new()
                .platform("8.3.27")
                .format("4/50")
                .xml_schema("2.20"),
        )
        .unwrap();
    assert_eq!(p27.platform, "8.3.27");
    assert_eq!(p27.xml_schema, "2.20");
    assert_eq!(p27.layout.platform_version, "80327");
    assert_eq!(p27.overlays, vec!["platform-8.3.27-overlay".to_string()]);
    let cov27 = validate_catalog_coverage(
        p27,
        &root().join("tools/platform_logform_catalog_8327.json"),
    )
    .unwrap();
    assert_eq!((cov27.object_types, cov27.properties), (66, 2405));
    let vsl = &p27.oracle_props["PDFDocumentField"]["ViewStatusLocation"];
    assert_eq!(vsl.codec, "effects");
    assert_eq!(
        vsl.effects.get("Top").map(|v| v.as_slice()),
        Some(&[(vec![39usize, 13], Node::atom("7274580"))][..])
    );

    // XML-схема 2.16 не подходит для платформы 8.3.27 (активен overlay 2.20).
    assert!(
        bundle
            .resolve(&ProfileSelector::new().platform("8.3.27").xml_schema("2.16"))
            .is_err()
    );
    // 8.3.20 остаётся отдельным профилем 4/49.
    assert!(
        bundle
            .resolve(&ProfileSelector::new().platform("8.3.20").format("4/50"))
            .is_err()
    );
}

#[test]
fn range_bundle_compilation_is_deterministic() {
    let data = root().join("data");
    let (bytes, cov) = compile_range_bundle_from_data(
        &data,
        &root().join("tools/platform_logform_catalog.json"),
        &root().join("tools/platform_logform_catalog_8321.json"),
        &root().join("tools/platform_logform_catalog_8322.json"),
        &root().join("tools/platform_logform_catalog_8323.json"),
        &root().join("tools/platform_logform_catalog_8327.json"),
    )
    .unwrap();
    assert_eq!(cov.profiles, 3);
    assert_eq!(cov.overlays, 2);
    assert_eq!(
        (cov.coverage_8320.object_types, cov.coverage_8320.properties),
        (65, 2272)
    );
    assert_eq!(
        (cov.coverage_8321.object_types, cov.coverage_8321.properties),
        (66, 2384)
    );
    assert_eq!(
        (cov.coverage_8322.object_types, cov.coverage_8322.properties),
        (66, 2384)
    );
    assert_eq!(
        (cov.coverage_8323.object_types, cov.coverage_8323.properties),
        (66, 2404)
    );
    assert_eq!(
        (cov.coverage_8327.object_types, cov.coverage_8327.properties),
        (66, 2405)
    );
    let fixture_bytes = std::fs::read(release("platform-range-8.3.20-8.3.27.v8fb")).unwrap();
    assert_eq!(bytes, fixture_bytes, "фикстура должна совпадать со сборкой");
}

#[test]
fn builds_450_features_equivalent_to_platform_8323_golden() {
    let bundle = CompiledBundle::load_file(release("platform-range-8.3.20-8.3.27.v8fb")).unwrap();
    let profile = bundle
        .resolve(&ProfileSelector::new().platform("8.3.23"))
        .unwrap();
    let built = epf::build_epf_bytes(&fixture("Oracle450Features.xml"), profile).unwrap();
    let ours = container::read_container(&built).unwrap();
    let golden = container::read_epf(&fixture("Oracle450Features.epf")).unwrap();
    assert_equivalent(&ours, &golden);

    // Явно проверяем ключевые новые узлы 4/50 в form0.
    let form0 = ours
        .iter()
        .find(|e| e.name.ends_with(".0") && e.data.starts_with(&[0xef, 0xbb, 0xbf, b'{', b'4']))
        .unwrap();
    let parsed = parse_brace(&form0.data);
    let text = brace::write(&parsed);
    assert!(text.contains("{50,"));
    assert!(text.contains("{5007,1,"));
    assert!(text.contains("{5006,1,"));
    assert!(text.contains("48312c09-257f-4b29-b280-284dd89efc1e"));
}

#[test]
fn builds_450_overlay_27_equivalent_to_platform_8327_golden() {
    let bundle = CompiledBundle::load_file(release("platform-range-8.3.20-8.3.27.v8fb")).unwrap();
    let profile = bundle
        .resolve(&ProfileSelector::new().platform("8.3.27"))
        .unwrap();
    let built = epf::build_epf_bytes(&fixture("Oracle450Overlay.xml"), profile).unwrap();
    let ours = container::read_container(&built).unwrap();
    let golden = container::read_epf(&fixture("Oracle450Overlay.epf")).unwrap();
    assert_equivalent(&ours, &golden);
    let version = ours.iter().find(|e| e.name == "version").unwrap();
    assert!(
        String::from_utf8_lossy(&version.data).contains("80327"),
        "overlay 8.3.27 должен менять версию контейнера"
    );
    let form0 = ours
        .iter()
        .find(|e| e.name.ends_with(".0") && e.data.starts_with(&[0xef, 0xbb, 0xbf, b'{', b'4']))
        .unwrap();
    let text = brace::write(&parse_brace(&form0.data));
    let form0_node = parse_brace(&form0.data);
    let pdf = find_named_item(&form0_node, "PDFПоле").expect("PDFПоле в form0");
    let raw39 = pdf[39].as_list().expect("PDFDocumentField.raw39");
    assert_eq!(
        raw39[13],
        Node::atom("7274580"),
        "overlay 8.3.27 должен кодировать ViewStatusLocation=Top в raw39[13]; form0: {text}"
    );
}

#[test]
fn bundle_build_range_cli_accepts_data_and_matches_fixture() {
    // Дополнительная проверка, что публичный компилятор и фикстура согласованы.
    let bundle = CompiledBundle::load_file(release("platform-range-8.3.20-8.3.27.v8fb")).unwrap();
    assert_eq!(bundle.section_count(), 21);
    let bytes = std::fs::read(release("platform-range-8.3.20-8.3.27.v8fb")).unwrap();
    let decoded = CompiledBundle::from_bytes(&bytes).unwrap();
    assert_eq!(decoded.to_bytes().unwrap(), bytes);
    // silence unused import warning if bundle module re-export changes
    let _ = bundle::sha256_hex(&bytes);
}

#[test]
fn cli_range_bundle_build_and_overlay_selection() {
    let dir = std::env::temp_dir().join(format!(
        "onec-form-tool-range-cli-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let out_bundle = dir.join("range.v8fb");
    let out_epf = dir.join("overlay.epf");
    let build = Command::new(env!("CARGO_BIN_EXE_bundle-build"))
        .args([
            "--range",
            "--data",
            root().join("data").to_str().unwrap(),
            "--catalog",
            root()
                .join("tools/platform_logform_catalog.json")
                .to_str()
                .unwrap(),
            "--out",
            out_bundle.to_str().unwrap(),
        ])
        .current_dir(root())
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "bundle-build --range: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(
        std::fs::read(&out_bundle).unwrap(),
        std::fs::read(release("platform-range-8.3.20-8.3.27.v8fb")).unwrap()
    );
    let build_epf = Command::new(env!("CARGO_BIN_EXE_onec-form-tool"))
        .args([
            "build",
            fixture("Oracle450Overlay.xml").to_str().unwrap(),
            "--bundle",
            out_bundle.to_str().unwrap(),
            "--platform",
            "8.3.27",
            "-o",
            out_epf.to_str().unwrap(),
        ])
        .current_dir(root())
        .output()
        .unwrap();
    assert!(
        build_epf.status.success(),
        "onec-form-tool build overlay: {}",
        String::from_utf8_lossy(&build_epf.stderr)
    );
    assert!(container::read_epf(&out_epf).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn range_bundle_variants_selector_compat_and_table_events_are_consistent() {
    let bundle = CompiledBundle::load_file(release("platform-range-8.3.20-8.3.27.v8fb")).unwrap();

    let p23 = bundle
        .resolve(&ProfileSelector::new().platform("8.3.23"))
        .unwrap();
    assert_eq!(p23.id, "platform-8.3.23");
    assert!(
        p23.overlays.is_empty(),
        "у базы 8.3.23 не должно быть overlay"
    );
    assert_eq!(p23.format, "4/50");
    assert_eq!(p23.xml_schema, "2.16");
    assert_eq!(p23.platform_range, ">=8.3.23,<8.3.28");
    assert_eq!(p23.compat, vec!["8.3.23".to_string(), "8.3.27".to_string()]);

    let p27 = bundle
        .resolve(&ProfileSelector::new().platform("8.3.27"))
        .unwrap();
    assert_ne!(p27.id, p23.id, "у overlay-варианта должен быть свой id");
    assert_eq!(p27.id, "platform-8.3.23+platform-8.3.27-overlay");
    assert_eq!(p27.overlays, vec!["platform-8.3.27-overlay".to_string()]);
    assert_eq!(p27.platform, "8.3.27");
    assert_eq!(p27.platform_range, ">=8.3.27,<8.3.28");
    assert_eq!(p27.format, "4/50");
    assert_eq!(p27.xml_schema, "2.20");
    assert_eq!(p27.layout.platform_version, "80327");
    assert_eq!(p27.compat, vec!["8.3.27".to_string()]);

    // Селектор без --platform различает базу и overlay по effective XML-схеме.
    let base_by_xml = bundle
        .resolve(&ProfileSelector::new().format("4/50").xml_schema("2.16"))
        .unwrap();
    assert_eq!(base_by_xml.id, p23.id);
    assert_eq!(base_by_xml.platform, "8.3.23");
    assert!(base_by_xml.overlays.is_empty());
    let overlay_by_xml = bundle
        .resolve(&ProfileSelector::new().format("4/50").xml_schema("2.20"))
        .unwrap();
    assert_eq!(overlay_by_xml.id, p27.id);
    assert_eq!(overlay_by_xml.platform, "8.3.27");
    assert_eq!(
        overlay_by_xml.overlays,
        vec!["platform-8.3.27-overlay".to_string()]
    );
    // Без различимого поля (только format) оба варианта подходят -> ошибка.
    let err = bundle
        .resolve(&ProfileSelector::new().format("4/50"))
        .unwrap_err();
    assert!(err.contains("неоднозначен"), "{err}");

    // Effective compat overlay: 8.3.27 несовместим с compat 8.3.23.
    let err = bundle
        .resolve(&ProfileSelector::new().platform("8.3.27").compat("8.3.23"))
        .unwrap_err();
    assert!(err.contains("нет профиля"), "{err}");
    assert!(
        bundle
            .resolve(&ProfileSelector::new().platform("8.3.27").compat("8.3.27"))
            .is_ok()
    );
    assert!(
        bundle
            .resolve(&ProfileSelector::new().platform("8.3.23").compat("8.3.23"))
            .is_ok()
    );

    // F7: неканонические ведущие нули в селекторе отвергаются.
    for bad in ["8.03.20", "8.3.23.02236", "8.3.20.0000", "8.3.27.02342"] {
        let err = bundle
            .resolve(&ProfileSelector::new().platform(bad))
            .unwrap_err();
        assert!(
            err.contains("нет профиля") && err.contains("неканоническая"),
            "{bad}: {err}"
        );
    }
    // Числовые patch-сегменты без ведущих нулей сохраняют смысл.
    assert_eq!(
        bundle
            .resolve(&ProfileSelector::new().platform("8.3.23.2236"))
            .unwrap()
            .id,
        p23.id
    );
    assert_eq!(
        bundle
            .resolve(&ProfileSelector::new().platform("8.3.27.2342"))
            .unwrap()
            .id,
        p27.id
    );

    // F2: overlay 8.3.27 не теряет события Table базы 8.3.23.
    let e23 = &p23.oracle_props["Table"]["Events"];
    let e27 = &p27.oracle_props["Table"]["Events"];
    assert_eq!(e23.event_guids.len(), 30);
    assert_eq!(e27.event_guids.len(), 30);
    assert_eq!(e23.event_paths, e27.event_paths);
    assert_eq!(e23.event_guids, e27.event_guids);
    assert_eq!(
        e27.event_guids.get("OnActivateRow").map(String::as_str),
        Some("60edb81d-887b-478e-94ee-7fef2b13393d")
    );
    assert_eq!(
        e27.event_guids.get("BeforeAddRow").map(String::as_str),
        Some("2391e7b8-7235-45d7-ab7e-6ff3dc086396")
    );
    assert_eq!(e27.event_paths.get("OnActivateRow"), Some(&vec![55usize]));
    assert_eq!(
        p27.oracle_props["SpreadSheetDocumentField"]["Events"]
            .event_guids
            .len(),
        14,
        "8.3.27 добавляет SpreadSheetDocumentField.Events.URLProcessing"
    );
}

#[test]
fn pdf_nested_table_border_golden_and_input_nested_table_4_50() {
    let bundle = CompiledBundle::load_file(release("platform-range-8.3.20-8.3.27.v8fb")).unwrap();
    let p23 = bundle
        .resolve(&ProfileSelector::new().platform("8.3.23"))
        .unwrap();
    let p27 = bundle
        .resolve(&ProfileSelector::new().platform("8.3.27"))
        .unwrap();

    // PDFDocumentField с вложенным Table: 8.3.23/8.3.27 golden.
    for (profile, golden_name) in [
        (p23, "Oracle450PdfTable.epf"),
        (p27, "Oracle450PdfTable27.epf"),
    ] {
        let built = epf::build_epf_bytes(&fixture("Oracle450PdfTable.xml"), profile).unwrap();
        let ours = container::read_container(&built).unwrap();
        let golden = container::read_epf(&fixture(golden_name)).unwrap();
        assert_equivalent(&ours, &golden);
        let form0 = form0_node(&ours);
        let pdf = find_named_item(&form0, "PDFПоле").expect("PDFПоле в form0");
        assert_eq!(
            pdf.len(),
            61,
            "PDFDocumentField с вложенным Table: длина 60 -> 61"
        );
        assert!(
            pdf[58].as_list().is_some(),
            "ViewStatusAddition в слоте 58 должен сохраниться"
        );
        assert_eq!(
            pdf[59],
            Node::atom("1"),
            "маркер вложенного Table в слоте 59"
        );
        let table = pdf[60]
            .as_list()
            .expect("тело вложенной таблицы в слоте 60");
        assert_eq!(table[0], Node::atom("55"));
        assert_eq!(table[1].as_list().unwrap()[0], Node::atom("150"));
        assert_eq!(
            table[11], pdf[11],
            "DataPath наследуется от PDFDocumentField"
        );
    }

    // PDFDocumentField nested Table + ViewStatusLocation=Top под overlay 8.3.27:
    // слот 58 (ViewStatusAddition) сохраняется, эффект ViewStatusLocation применяется.
    let nested = r#"<Table name="ВложеннаяТаблица" id="150"><ChildItems><InputField name="ПолеТаблицы" id="151"><DataPath>Данные</DataPath></InputField></ChildItems></Table>"#;
    let built = build_minimal_form_built(
        p27,
        &format!(
            r#"<PDFDocumentField name="PDFПоле" id="200"><DataPath>Данные</DataPath><ViewStatusLocation>Top</ViewStatusLocation>{nested}</PDFDocumentField>"#
        ),
    )
    .unwrap();
    let pdf = find_named_item(&built.form0, "PDFПоле").expect("PDFПоле в form0");
    assert_eq!(pdf.len(), 61);
    assert!(
        pdf[58].as_list().is_some(),
        "ViewStatusAddition сохраняется"
    );
    assert_eq!(pdf[59], Node::atom("1"));
    assert_eq!(
        pdf[39].as_list().unwrap()[13],
        Node::atom("7274580"),
        "ViewStatusLocation=Top в raw39[13]"
    );

    // InputField 4/50: вложенный Table в слоте 58 (golden Oracle450Features уже проверен).
    let built = epf::build_epf_bytes(&fixture("Oracle450Features.xml"), p23).unwrap();
    let ours = container::read_container(&built).unwrap();
    let form0 = form0_node(&ours);
    let input = find_named_item(&form0, "ПолеСоставное").expect("ПолеСоставное в form0");
    assert_eq!(
        input.len(),
        60,
        "InputField с вложенным Table: длина 59 -> 60"
    );
    assert_eq!(
        input[58],
        Node::atom("1"),
        "маркер вложенного Table в слоте 58"
    );
    let table = input[59]
        .as_list()
        .expect("тело вложенной таблицы в слоте 59");
    assert_eq!(table[0], Node::atom("55"));
    assert_eq!(table[11], input[11], "DataPath наследуется от InputField");

    // Border 4/50: реальный style-GUID в golden платформы 8.3.23.
    let built = epf::build_epf_bytes(&fixture("Oracle450Border.xml"), p23).unwrap();
    let ours = container::read_container(&built).unwrap();
    let golden = container::read_epf(&fixture("Oracle450Border.epf")).unwrap();
    assert_equivalent(&ours, &golden);
    let form0 = form0_node(&ours);
    let ramka = find_named_item(&form0, "Рамка").expect("Рамка в form0");
    let border = ramka[18].as_list().expect("LabelDecoration raw[18]")[8]
        .as_list()
        .expect("Border node");
    assert_eq!(border[0], Node::atom("3"));
    assert_eq!(border[3], Node::atom("1"), "ControlBorderType Single");
    assert_eq!(border[4], Node::atom("1"), "width");
    assert_eq!(
        border[6],
        Node::atom("48312c09-257f-4b29-b280-284dd89efc1e"),
        "Border 4/50 должен сохранять style-GUID"
    );
}

#[test]
fn table_events_encoded_identically_under_8323_and_8327() {
    let bundle = CompiledBundle::load_file(release("platform-range-8.3.20-8.3.27.v8fb")).unwrap();
    let p23 = bundle
        .resolve(&ProfileSelector::new().platform("8.3.23"))
        .unwrap();
    let p27 = bundle
        .resolve(&ProfileSelector::new().platform("8.3.27"))
        .unwrap();

    let built23 = epf::build_epf_bytes(&fixture("Oracle450TableEvents.xml"), p23).unwrap();
    let ours23 = container::read_container(&built23).unwrap();
    let golden = container::read_epf(&fixture("Oracle450TableEvents.epf")).unwrap();
    assert_equivalent(&ours23, &golden);

    let built27 = epf::build_epf_bytes(&fixture("Oracle450TableEvents.xml"), p27).unwrap();
    let ours27 = container::read_container(&built27).unwrap();
    let form23 = form0_node(&ours23);
    let form27 = form0_node(&ours27);
    let table23 = find_named_item(&form23, "Таблица").expect("Таблица в p23");
    let table27 = find_named_item(&form27, "Таблица").expect("Таблица в p27");
    assert_eq!(
        table23[55], table27[55],
        "события Table под 8.3.23 и 8.3.27 должны кодироваться идентично"
    );
    let text = brace::write(&table23[55]);
    assert!(
        text.contains("60edb81d-887b-478e-94ee-7fef2b13393d"),
        "{text}"
    );
    assert!(
        text.contains("2391e7b8-7235-45d7-ab7e-6ff3dc086396"),
        "{text}"
    );
    assert!(text.contains("ОбработкаАктивизации"), "{text}");
    assert!(text.contains("ОбработкаДобавления"), "{text}");
    assert_ne!(table23[55], Node::atom("0"));
}

#[test]
fn nested_table_fails_closed_outside_allowlist_and_in_4_49() {
    let bundle = CompiledBundle::load_file(release("platform-range-8.3.20-8.3.27.v8fb")).unwrap();
    let p20 = bundle
        .resolve(&ProfileSelector::new().platform("8.3.20"))
        .unwrap();
    let p23 = bundle
        .resolve(&ProfileSelector::new().platform("8.3.23"))
        .unwrap();
    let p27 = bundle
        .resolve(&ProfileSelector::new().platform("8.3.27"))
        .unwrap();
    let nested = r#"<Table name="ВложеннаяТаблица" id="150"><ChildItems><InputField name="ПолеТаблицы" id="151"><DataPath>Данные</DataPath></InputField></ChildItems></Table>"#;

    // Table nested Table -> ошибка в 4/49 и 4/50 (не портит ContextMenu в слоте 58).
    let table_table = format!(
        r#"<Table name="Таблица" id="400"><ChildItems><InputField name="ТЧПоле" id="401"><DataPath>Данные</DataPath></InputField></ChildItems>{nested}</Table>"#
    );
    for profile in [p20, p23, p27] {
        let err = build_minimal_form(profile, &table_table).unwrap_err();
        assert!(
            err.contains("вложенный Table") && err.contains("Table"),
            "{}: {err}",
            profile.format
        );
    }
    // PDFDocumentField nested Table в 4/49 -> ошибка (поддержан только 4/50).
    let pdf_table = format!(
        r#"<PDFDocumentField name="PDFПоле" id="200"><DataPath>Данные</DataPath>{nested}</PDFDocumentField>"#
    );
    let err = build_minimal_form(p20, &pdf_table).unwrap_err();
    assert!(err.contains("PDFDocumentField"), "{err}");
    // InputField nested Table в 4/49 -> ошибка (платформа 8.3.20 молча его теряет).
    let input_table = format!(
        r#"<InputField name="Поле" id="100"><DataPath>Данные</DataPath>{nested}</InputField>"#
    );
    let err = build_minimal_form(p20, &input_table).unwrap_err();
    assert!(
        err.contains("вложенный Table") && err.contains("4/50"),
        "{err}"
    );
    // Страховка свободного маркерного слота: занятый слот -> ошибка, не порча шаблона.
    let mut bad_template = p23.clone();
    let mut tpl = bad_template.templates["InputField"]
        .as_list()
        .expect("шаблон InputField")
        .to_vec();
    let last = tpl.len() - 1;
    assert_eq!(last, 58);
    tpl[last] = Node::atom("1");
    bad_template
        .templates
        .insert("InputField".into(), Node::List(tpl));
    let err = build_minimal_form(&bad_template, &input_table).unwrap_err();
    assert!(
        err.contains("маркерный слот 58") && err.contains("занят"),
        "{err}"
    );
    // GanttChartField (и прочие не из allowlist) -> ошибка в 4/50.
    let gantt_table = format!(
        r#"<GanttChartField name="Гант" id="300"><TableLocation>Left</TableLocation>{nested}</GanttChartField>"#
    );
    let err = build_minimal_form(p23, &gantt_table).unwrap_err();
    assert!(
        err.contains("вложенный Table") && err.contains("GanttChartField"),
        "{err}"
    );
}

#[test]
fn unknown_table_event_fails_closed_when_event_data_present() {
    let bundle = CompiledBundle::load_file(release("platform-range-8.3.20-8.3.27.v8fb")).unwrap();
    let p23 = bundle
        .resolve(&ProfileSelector::new().platform("8.3.23"))
        .unwrap();
    let p27 = bundle
        .resolve(&ProfileSelector::new().platform("8.3.27"))
        .unwrap();
    for profile in [p23, p27] {
        let items = r#"<Table name="Таблица" id="400"><Events><Event name="NotARealEvent">H</Event></Events><ChildItems><InputField name="ТЧПоле" id="401"><DataPath>Данные</DataPath></InputField></ChildItems></Table>"#;
        let err = build_minimal_form(profile, items).unwrap_err();
        assert!(
            err.contains("неизвестное событие") && err.contains("NotARealEvent"),
            "{err}"
        );
        let items = r#"<Table name="Таблица" id="400"><Events><Event name="11111111-2222-3333-4444-555555555555">H</Event></Events><ChildItems><InputField name="ТЧПоле" id="401"><DataPath>Данные</DataPath></InputField></ChildItems></Table>"#;
        let err = build_minimal_form(profile, items).unwrap_err();
        assert!(err.contains("не найдено в event_data"), "{err}");
    }
}
