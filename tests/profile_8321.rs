use onec_form_tool::brace::{self, Node};
use onec_form_tool::bundle::{
    self, CompiledBundle, PlatformProfile, ProfileSelector, compile_range_bundle_from_data,
    validate_catalog_coverage,
};
use onec_form_tool::container::{self, Entry};
use onec_form_tool::epf;
use onec_form_tool::form;
use std::collections::{BTreeSet, HashMap};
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

fn range_bundle() -> CompiledBundle {
    CompiledBundle::load_file(release("platform-range-8.3.20-8.3.27.v8fb"))
        .expect("диапазонный .v8fb должен загружаться")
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
    entries
        .iter()
        .find(|e| e.name.ends_with(".0") && e.data.starts_with(&[0xef, 0xbb, 0xbf, b'{', b'4']))
        .map(|e| parse_brace(&e.data))
        .expect("в контейнере должна быть бинарная форма form0")
}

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

fn minimal_form_xml(profile: &PlatformProfile, child_items: &str, extra_form: &str) -> String {
    let version = &profile.xml_schema;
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
{extra_form}</Form>"#
    )
}

fn build_form_built(
    profile: &PlatformProfile,
    child_items: &str,
    extra_form: &str,
) -> Result<form::FormBuilt, String> {
    let xml = minimal_form_xml(profile, child_items, extra_form);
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

fn template_list(profile: &PlatformProfile, key: &str) -> Vec<Node> {
    profile
        .templates
        .get(key)
        .unwrap_or_else(|| panic!("нет шаблона {key}"))
        .as_list()
        .expect("шаблон-список")
        .to_vec()
}

fn catalog_props(path: &std::path::Path) -> BTreeSet<(String, String)> {
    let value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut out = BTreeSet::new();
    for (ctx, info) in value["object_types"].as_object().unwrap() {
        if let Some(props) = info.get("properties").and_then(|p| p.as_object()) {
            for prop in props.keys() {
                out.insert((ctx.clone(), prop.clone()));
            }
        }
    }
    out
}

#[test]
fn range_bundle_resolves_8321_8322_and_overlays() {
    let bundle = range_bundle();
    assert_eq!(bundle.platform_range(), ">=8.3.20,<8.3.28");
    assert_eq!(bundle.profiles().unwrap().len(), 3);
    assert_eq!(bundle.overlay_count(), 2);

    let p20 = bundle
        .resolve(&ProfileSelector::new().platform("8.3.20"))
        .unwrap();
    assert_eq!(p20.id, "platform-8.3.20");
    assert_eq!(p20.format, "4/49");
    assert_eq!(p20.xml_schema, "2.13");
    assert_eq!(p20.layout.platform_version, "80320");

    let p21_short = bundle
        .resolve(&ProfileSelector::new().platform("8.3.21"))
        .unwrap();
    let p21_patch = bundle
        .resolve(&ProfileSelector::new().platform("8.3.21.1895"))
        .unwrap();
    assert_eq!(p21_short.id, "platform-8.3.21");
    assert_eq!(p21_patch.id, "platform-8.3.21");
    assert_eq!(p21_short.platform, "8.3.21");
    assert_eq!(p21_short.platform_range, ">=8.3.21,<8.3.23");
    assert_eq!(p21_short.format, "4/49");
    assert_eq!(p21_short.xml_schema, "2.14");
    assert_eq!(
        p21_short.compat,
        vec!["8.3.21".to_string(), "8.3.22".to_string()]
    );
    assert_eq!(p21_short.layout.platform_version, "80321");
    assert_eq!(p21_short.layout.platform_version_patch, "0");
    assert_eq!(p21_short.layout.form_format, 4);
    assert_eq!(p21_short.layout.form_layout, 49);
    assert!(p21_short.overlays.is_empty());
    let cov21 = validate_catalog_coverage(
        p21_short,
        &root().join("tools/platform_logform_catalog_8321.json"),
    )
    .unwrap();
    assert_eq!((cov21.object_types, cov21.properties), (66, 2384));
    assert_eq!(
        p21_short
            .templates
            .get("FormTail")
            .unwrap()
            .as_list()
            .unwrap()
            .len(),
        23
    );
    let input_tpl = template_list(p21_short, "InputField");
    assert_eq!(input_tpl.len(), 59);
    assert_eq!(input_tpl[0], Node::atom("37"));
    assert_eq!(template_list(p21_short, "LabelField").len(), 59);
    let pdf_tpl = template_list(p21_short, "PDFDocumentField");
    assert_eq!(pdf_tpl.len(), 60);
    assert_eq!(pdf_tpl[0], Node::atom("37"));
    let gantt_tpl = template_list(p21_short, "GanttChartField");
    assert_eq!(gantt_tpl.len(), 59);
    assert_eq!(gantt_tpl[39].as_list().unwrap().len(), 12);
    assert_eq!(template_list(p21_short, "Table")[0], Node::atom("55"));
    assert_eq!(template_list(p21_short, "Table").len(), 99);
    assert_eq!(
        p21_short.oracle_props["InputField"]["ChoiceParameterLinks"].paths,
        vec![vec![39usize, 26]]
    );
    let gantt_loc = &p21_short.oracle_props["GanttChartField"]["TableLocation"];
    assert_eq!(gantt_loc.codec, "effects");
    assert_eq!(
        gantt_loc.effects.get("Left").map(|v| v.as_slice()),
        Some(&[(vec![39usize, 11], Node::atom("1"))][..])
    );
    assert_eq!(
        p21_short.oracle_props["Table"]["AllowGettingCurrentRowURL"].codec,
        "bag"
    );
    for (ctx, prop) in [
        ("InputField", "MultipleValuesBackColor"),
        ("InputField", "ExtendedEditMultipleValues"),
        ("InputField", "AutofillHint"),
        ("Form", "SaveWindowSettings"),
        ("PDFDocumentField", "ViewStatusLocation"),
        ("GanttChartField", "ValuesSelectionMode"),
    ] {
        assert!(
            !p21_short.oracle_props[ctx].contains_key(prop),
            "8.3.21 не должен содержать 8.3.23+ свойство {ctx}.{prop}"
        );
    }
    assert!(
        !p21_short.oracle_props["Table"]["Events"]
            .event_guids
            .contains_key("URLGetProcessing")
    );

    for selector in ["8.3.22", "8.3.22.2557"] {
        let p22 = bundle
            .resolve(&ProfileSelector::new().platform(selector))
            .unwrap();
        assert_eq!(p22.id, "platform-8.3.21+platform-8.3.22-overlay");
        assert_eq!(p22.platform, "8.3.22");
        assert_eq!(p22.platform_range, ">=8.3.22,<8.3.23");
        assert_eq!(p22.format, "4/49");
        assert_eq!(p22.xml_schema, "2.15");
        assert_eq!(p22.compat, vec!["8.3.22".to_string()]);
        assert_eq!(p22.layout.platform_version, "80322");
        assert_eq!(p22.layout.platform_version_patch, "0");
        assert_eq!(p22.layout.form_format, 4);
        assert_eq!(p22.layout.form_layout, 49);
        assert_eq!(p22.overlays, vec!["platform-8.3.22-overlay".to_string()]);
        let cov22 = validate_catalog_coverage(
            p22,
            &root().join("tools/platform_logform_catalog_8322.json"),
        )
        .unwrap();
        assert_eq!((cov22.object_types, cov22.properties), (66, 2384));
        let events = &p22.oracle_props["Table"]["Events"];
        assert!(events.event_guids.contains_key("URLGetProcessing"));
        assert!(events.event_guids.contains_key("URLListGetProcessing"));
        assert_eq!(
            events.event_guids["OnActivateRow"],
            "60edb81d-887b-478e-94ee-7fef2b13393d"
        );
        assert!(!p22.oracle_props["InputField"].contains_key("MultipleValuesBackColor"));
        assert_eq!(
            p22.oracle_props["GanttChartField"]["TableLocation"].effects,
            gantt_loc.effects
        );
    }

    // Селекторы без --platform различают варианты по effective XML-схеме.
    let by_xml_13 = bundle
        .resolve(&ProfileSelector::new().format("4/49").xml_schema("2.13"))
        .unwrap();
    assert_eq!(by_xml_13.id, "platform-8.3.20");
    let by_xml_14 = bundle
        .resolve(&ProfileSelector::new().format("4/49").xml_schema("2.14"))
        .unwrap();
    assert_eq!(by_xml_14.id, "platform-8.3.21");
    assert_eq!(by_xml_14.xml_schema, "2.14");
    let by_xml_15 = bundle
        .resolve(&ProfileSelector::new().format("4/49").xml_schema("2.15"))
        .unwrap();
    assert_eq!(by_xml_15.id, "platform-8.3.21+platform-8.3.22-overlay");
    assert_eq!(by_xml_15.xml_schema, "2.15");
    let err = bundle
        .resolve(&ProfileSelector::new().format("4/49"))
        .unwrap_err();
    assert!(err.contains("неоднозначен"), "{err}");

    // Отказы несовместимых селекторов.
    for selector in [
        ProfileSelector::new().platform("8.3.21").format("4/50"),
        ProfileSelector::new().platform("8.3.21").xml_schema("2.15"),
        ProfileSelector::new().platform("8.3.21").compat("8.3.23"),
        ProfileSelector::new().platform("8.3.22").xml_schema("2.14"),
        ProfileSelector::new().platform("8.3.22").compat("8.3.21"),
        ProfileSelector::new().platform("8.3.23").format("4/49"),
        ProfileSelector::new()
            .platform("8.3.22.2557")
            .format("4/50"),
        ProfileSelector::new().platform("8.3.21").compat("8.3.27"),
        ProfileSelector::new()
            .platform("8.3.22.2557")
            .compat("8.3.21"),
    ] {
        assert!(
            bundle.resolve(&selector).is_err(),
            "селектор должен отвергаться: {selector:?}"
        );
    }
    assert!(
        bundle
            .resolve(&ProfileSelector::new().platform("8.3.21").compat("8.3.21"))
            .is_ok()
    );
    assert!(
        bundle
            .resolve(&ProfileSelector::new().platform("8.3.22").compat("8.3.22"))
            .is_ok()
    );
    assert!(
        bundle
            .resolve(
                &ProfileSelector::new()
                    .platform("8.3.22.2557")
                    .xml_schema("2.15")
            )
            .is_ok()
    );
}

#[test]
fn range_bundle_compilation_is_deterministic_and_matches_fixture() {
    let data = root().join("data");
    let build = || {
        compile_range_bundle_from_data(
            &data,
            &root().join("tools/platform_logform_catalog.json"),
            &root().join("tools/platform_logform_catalog_8321.json"),
            &root().join("tools/platform_logform_catalog_8322.json"),
            &root().join("tools/platform_logform_catalog_8323.json"),
            &root().join("tools/platform_logform_catalog_8327.json"),
        )
        .unwrap()
    };
    let (bytes_a, cov_a) = build();
    let (bytes_b, cov_b) = build();
    assert_eq!(
        bytes_a, bytes_b,
        "сборка --range должна быть детерминирована"
    );
    assert_eq!(bundle::sha256_hex(&bytes_a), bundle::sha256_hex(&bytes_b));
    assert_eq!(cov_a, cov_b);
    assert_eq!(cov_a.profiles, 3);
    assert_eq!(cov_a.overlays, 2);
    assert_eq!(
        (
            cov_a.coverage_8320.object_types,
            cov_a.coverage_8320.properties
        ),
        (65, 2272)
    );
    assert_eq!(
        (
            cov_a.coverage_8321.object_types,
            cov_a.coverage_8321.properties
        ),
        (66, 2384)
    );
    assert_eq!(
        (
            cov_a.coverage_8322.object_types,
            cov_a.coverage_8322.properties
        ),
        (66, 2384)
    );
    assert_eq!(
        (
            cov_a.coverage_8323.object_types,
            cov_a.coverage_8323.properties
        ),
        (66, 2404)
    );
    assert_eq!(
        (
            cov_a.coverage_8327.object_types,
            cov_a.coverage_8327.properties
        ),
        (66, 2405)
    );
    let fixture_bytes = std::fs::read(release("platform-range-8.3.20-8.3.27.v8fb")).unwrap();
    assert_eq!(
        bytes_a, fixture_bytes,
        "фикстура должна совпадать со сборкой"
    );
}

#[test]
fn bundle_build_range_cli_deterministic_sha256() {
    let dir = std::env::temp_dir().join(format!(
        "onec-form-tool-8321-cli-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let out_a = dir.join("a.v8fb");
    let out_b = dir.join("b.v8fb");
    for out in [&out_a, &out_b] {
        let result = Command::new(env!("CARGO_BIN_EXE_bundle-build"))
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
                out.to_str().unwrap(),
            ])
            .current_dir(root())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "bundle-build --range: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let a = std::fs::read(&out_a).unwrap();
    let b = std::fs::read(&out_b).unwrap();
    assert_eq!(bundle::sha256_hex(&a), bundle::sha256_hex(&b));
    assert_eq!(
        a,
        std::fs::read(release("platform-range-8.3.20-8.3.27.v8fb")).unwrap()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn builds_8321_and_8322_features_equivalent_to_platform_golden() {
    let bundle = range_bundle();
    let p21 = bundle
        .resolve(&ProfileSelector::new().platform("8.3.21.1895"))
        .unwrap();
    let built21 = epf::build_epf_bytes(&fixture("Oracle8321Features.xml"), p21).unwrap();
    let ours21 = container::read_container(&built21).unwrap();
    let golden21 = container::read_epf(&fixture("Oracle8321Features.epf")).unwrap();
    assert_equivalent(&ours21, &golden21);
    let ver21 = ours21.iter().find(|e| e.name == "version").unwrap();
    assert!(String::from_utf8_lossy(&ver21.data).contains("80321"));
    let f21 = form0_node(&ours21);
    let text21 = brace::write(&f21);
    assert!(text21.contains("{4,"), "формат 4");
    assert!(f21.as_list().unwrap()[1].as_list().unwrap()[0] == Node::atom("49"));
    let input21 = find_named_item(&f21, "ПолеВвода").unwrap();
    assert_eq!(input21.len(), 59);
    assert_eq!(input21[0], Node::atom("37"));
    let raw39 = input21[39].as_list().unwrap();
    assert_eq!(raw39.len(), 62);
    assert_eq!(raw39[26].as_list().unwrap()[0], Node::atom("5006"));
    assert_eq!(raw39[26].as_list().unwrap()[1], Node::atom("1"));
    assert!(
        !text21.contains("{5007,"),
        "8.3.21 не должен кодировать 5007"
    );
    let pdf21 = find_named_item(&f21, "PDFПоле").unwrap();
    assert_eq!(pdf21.len(), 60);
    assert_eq!(pdf21[0], Node::atom("37"));
    let gantt21 = find_named_item(&f21, "Гант").unwrap();
    assert_eq!(gantt21.len(), 59);
    let gantt_raw39 = gantt21[39].as_list().unwrap();
    assert_eq!(gantt_raw39.len(), 12);
    assert_eq!(gantt_raw39[11], Node::atom("1"));
    let border21 = find_named_item(&f21, "Рамка").unwrap();
    let border_node = border21[18].as_list().unwrap()[8].as_list().unwrap();
    assert_eq!(
        border_node[6],
        Node::atom("00000000-0000-0000-0000-000000000000"),
        "8.3.21 в 4/49 пишет нулевой style-GUID рамки"
    );
    assert!(!text21.contains("URLGetProcessing"));
    assert!(!text21.contains("674956b3-e469-4fdc-acf5-24ebf88cf7ab"));

    let p22 = bundle
        .resolve(&ProfileSelector::new().platform("8.3.22.2557"))
        .unwrap();
    let built22 = epf::build_epf_bytes(&fixture("Oracle8322Features.xml"), p22).unwrap();
    let ours22 = container::read_container(&built22).unwrap();
    let golden22 = container::read_epf(&fixture("Oracle8322Features.epf")).unwrap();
    assert_equivalent(&ours22, &golden22);
    let ver22 = ours22.iter().find(|e| e.name == "version").unwrap();
    assert!(String::from_utf8_lossy(&ver22.data).contains("80322"));
    let f22 = form0_node(&ours22);
    let text22 = brace::write(&f22);
    let input22 = find_named_item(&f22, "ПолеВвода").unwrap();
    assert_eq!(input22.len(), 59);
    assert_eq!(input22[0], Node::atom("37"));
    let raw39_22 = input22[39].as_list().unwrap();
    assert_eq!(raw39_22.len(), 62);
    assert_eq!(raw39_22[26].as_list().unwrap()[0], Node::atom("5006"));
    assert!(
        !text22.contains("{5007,"),
        "8.3.22 не должен кодировать 5007"
    );
    let pdf22 = find_named_item(&f22, "PDFПоле").unwrap();
    assert_eq!(pdf22.len(), 60);
    let gantt22 = find_named_item(&f22, "Гант").unwrap();
    assert_eq!(gantt22[39].as_list().unwrap().len(), 12);
    let border22 = find_named_item(&f22, "Рамка").unwrap();
    let border_node22 = border22[18].as_list().unwrap()[8].as_list().unwrap();
    assert_eq!(
        border_node22[6],
        Node::atom("48312c09-257f-4b29-b280-284dd89efc1e"),
        "8.3.22 в 4/49 сохраняет style-GUID рамки"
    );
    assert!(text22.contains("674956b3-e469-4fdc-acf5-24ebf88cf7ab"));
    assert!(text22.contains("44498116-1641-4bfa-ae33-86e53c205797"));
}

#[test]
fn rejects_823_only_features_and_nested_table_on_8321_8322() {
    let bundle = range_bundle();
    for platform in ["8.3.21", "8.3.22"] {
        let profile = bundle
            .resolve(&ProfileSelector::new().platform(platform))
            .unwrap();
        let cases: Vec<(&str, &str, &str, &str)> = vec![
            (
                "InputField",
                "AllowInputEmptyMultipleValues",
                r#"<InputField name="П" id="100"><AllowInputEmptyMultipleValues>true</AllowInputEmptyMultipleValues></InputField>"#,
                "",
            ),
            (
                "InputField",
                "AllowMultipleValuesDuplicates",
                r#"<InputField name="П" id="100"><AllowMultipleValuesDuplicates>true</AllowMultipleValuesDuplicates></InputField>"#,
                "",
            ),
            (
                "InputField",
                "AutofillHint",
                r#"<InputField name="П" id="100"><AutofillHint>Email</AutofillHint></InputField>"#,
                "",
            ),
            (
                "InputField",
                "ExtendedEditMultipleValues",
                r#"<InputField name="П" id="100"><ExtendedEditMultipleValues>true</ExtendedEditMultipleValues></InputField>"#,
                "",
            ),
            (
                "InputField",
                "MultipleValueDataPath",
                r#"<InputField name="П" id="100"><MultipleValueDataPath>Объект</MultipleValueDataPath></InputField>"#,
                "",
            ),
            (
                "InputField",
                "MultipleValuePictureDataPath",
                r#"<InputField name="П" id="100"><MultipleValuePictureDataPath>Объект</MultipleValuePictureDataPath></InputField>"#,
                "",
            ),
            (
                "InputField",
                "MultipleValuePictureShape",
                r#"<InputField name="П" id="100"><MultipleValuePictureShape>Circle</MultipleValuePictureShape></InputField>"#,
                "",
            ),
            (
                "InputField",
                "MultipleValuePictureSize",
                r#"<InputField name="П" id="100"><MultipleValuePictureSize>Large</MultipleValuePictureSize></InputField>"#,
                "",
            ),
            (
                "InputField",
                "MultipleValuePresentDataPath",
                r#"<InputField name="П" id="100"><MultipleValuePresentDataPath>Объект</MultipleValuePresentDataPath></InputField>"#,
                "",
            ),
            (
                "InputField",
                "MultipleValuesBackColor",
                r#"<InputField name="П" id="100"><MultipleValuesBackColor>#FF0000</MultipleValuesBackColor></InputField>"#,
                "",
            ),
            (
                "InputField",
                "MultipleValuesFont",
                r#"<InputField name="П" id="100"><MultipleValuesFont faceName="Arial" height="10" bold="true" italic="false" underline="false" strikeout="false" kind="Absolute" scale="100"/></InputField>"#,
                "",
            ),
            (
                "InputField",
                "MultipleValuesHyperlink",
                r#"<InputField name="П" id="100"><MultipleValuesHyperlink>true</MultipleValuesHyperlink></InputField>"#,
                "",
            ),
            (
                "InputField",
                "MultipleValuesPicture",
                r#"<InputField name="П" id="100"><MultipleValuesPicture/></InputField>"#,
                "",
            ),
            (
                "InputField",
                "MultipleValuesTextColor",
                r#"<InputField name="П" id="100"><MultipleValuesTextColor>#00FF00</MultipleValuesTextColor></InputField>"#,
                "",
            ),
            (
                "InputField",
                "ShowCheckBoxesInDropList",
                r#"<InputField name="П" id="100"><ShowCheckBoxesInDropList>true</ShowCheckBoxesInDropList></InputField>"#,
                "",
            ),
            (
                "GanttChartField",
                "IntervalsSelectionMode",
                r#"<GanttChartField name="Г" id="100"><IntervalsSelectionMode>Multiple</IntervalsSelectionMode></GanttChartField>"#,
                "",
            ),
            (
                "GanttChartField",
                "ShowHorizontalLinesFlag",
                r#"<GanttChartField name="Г" id="100"><ShowHorizontalLinesFlag>true</ShowHorizontalLinesFlag></GanttChartField>"#,
                "",
            ),
            (
                "GanttChartField",
                "ShowVerticalLinesFlag",
                r#"<GanttChartField name="Г" id="100"><ShowVerticalLinesFlag>false</ShowVerticalLinesFlag></GanttChartField>"#,
                "",
            ),
            (
                "GanttChartField",
                "ValuesSelectionMode",
                r#"<GanttChartField name="Г" id="100"><ValuesSelectionMode>Single</ValuesSelectionMode></GanttChartField>"#,
                "",
            ),
            (
                "Form",
                "SaveWindowSettings",
                "",
                "<SaveWindowSettings>false</SaveWindowSettings>\n",
            ),
        ];
        let diff: BTreeSet<(String, String)> =
            catalog_props(&root().join("tools/platform_logform_catalog_8323.json"))
                .difference(&catalog_props(
                    &root().join("tools/platform_logform_catalog_8321.json"),
                ))
                .cloned()
                .collect();
        assert_eq!(diff.len(), 20, "diff каталогов 8.3.23 vs 8.3.21: {diff:?}");
        let covered: BTreeSet<(String, String)> = cases
            .iter()
            .map(|(ctx, prop, _, _)| ((*ctx).to_string(), (*prop).to_string()))
            .collect();
        assert_eq!(
            covered, diff,
            "тест должен покрывать все свойства diff каталогов 8.3.23 vs 8.3.21"
        );
        for (ctx, prop, child_xml, extra_form) in &cases {
            let err = build_form_built(profile, child_xml, extra_form)
                .err()
                .expect("ожидалась ошибка");
            let ctx_or_form = *ctx == "Form" || err.contains(ctx);
            assert!(
                err.contains(prop)
                    && ctx_or_form
                    && (err.contains("не поддержано") || err.contains("не поддержан")),
                "platform={platform} {ctx}.{prop}: {err}"
            );
        }
        // PDFDocumentField.ViewStatusLocation есть только в overlay 8.3.27,
        // в 8.3.21/8.3.22 отвергается.
        let err = build_form_built(
            profile,
            r#"<PDFDocumentField name="П" id="100"><ViewStatusLocation>Top</ViewStatusLocation></PDFDocumentField>"#,
            "",
        )
        .err()
        .expect("ожидалась ошибка");
        assert!(
            err.contains("ViewStatusLocation")
                && (err.contains("не поддержано") || err.contains("не поддержан")),
            "platform={platform} PDFDocumentField.ViewStatusLocation: {err}"
        );

        // Вложенный Table в 4/49 (8.3.21/8.3.22) — fail-closed.
        for xml in [
            r#"<InputField name="П" id="100"><Table name="Т" id="101"/></InputField>"#,
            r#"<PDFDocumentField name="П" id="100"><Table name="Т" id="101"/></PDFDocumentField>"#,
            r#"<Table name="Т" id="100"><Table name="Т2" id="101"/></Table>"#,
            r#"<GanttChartField name="Г" id="100"><Table name="Т" id="101"/></GanttChartField>"#,
        ] {
            let err = build_form_built(profile, xml, "")
                .err()
                .expect("ожидалась ошибка");
            assert!(
                err.contains("вложенный Table") && err.contains("4/50"),
                "platform={platform}: {err}"
            );
        }

        // Табличное событие URLGetProcessing есть только в 8.3.22.
        let table_events = r#"<Table name="Т" id="100"><Events><Event name="URLGetProcessing">Обработка</Event></Events><ChildItems/></Table>"#;
        let result = build_form_built(profile, table_events, "");
        if platform == "8.3.21" {
            let err = result.err().expect("ожидалась ошибка");
            assert!(
                err.contains("неизвестное событие 'URLGetProcessing'"),
                "{err}"
            );
        } else {
            let built = result.unwrap();
            let text = brace::write(&built.form0);
            assert!(text.contains("674956b3-e469-4fdc-acf5-24ebf88cf7ab"));
        }

        // GanttChartField.TableLocation кодируется в raw39[11].
        let gantt = build_form_built(
            profile,
            r#"<GanttChartField name="Г" id="100"><TableLocation>Right</TableLocation></GanttChartField>"#,
            "",
        )
        .unwrap();
        let node = built_form0(&gantt);
        let item = find_named_item(&node, "Г").unwrap();
        let raw39 = item[39].as_list().unwrap();
        assert_eq!(raw39.len(), 12);
        assert_eq!(raw39[11], Node::atom("2"));

        // <Table> на корне <Form> — fail-closed (не должен молча теряться).
        let err = build_form_built(profile, "", r#"<Table name="Т" id="100"/>"#)
            .err()
            .expect("ожидалась ошибка Form.Table");
        assert!(
            err.contains("Table")
                && (err.contains("не поддержано") || err.contains("не поддерживается")),
            "platform={platform} Form.Table: {err}"
        );
    }

    // SaveWindowSettings — только 8.3.23+ (4/50); в 8.3.21/22 отклоняется.
    let p21 = bundle
        .resolve(&ProfileSelector::new().platform("8.3.21"))
        .unwrap();
    let err = build_form_built(
        p21,
        r#"<InputField name="П" id="100"/>"#,
        "<SaveWindowSettings>false</SaveWindowSettings>\n",
    )
    .err()
    .expect("ожидалась ошибка");
    assert!(
        err.contains("SaveWindowSettings") && err.contains("не поддержано"),
        "{err}"
    );
}

#[test]
fn border_without_border_writes_style_guid_by_platform() {
    let bundle = range_bundle();
    let zero = "00000000-0000-0000-0000-000000000000";
    let style = "48312c09-257f-4b29-b280-284dd89efc1e";
    let period_border = r#"<PeriodField name="Период" id="700"><Border width="1"><v8ui:style xsi:type="v8ui:ControlBorderType">WithoutBorder</v8ui:style></Border></PeriodField>"#;
    let label_border = |style_name: &str, width: u32| {
        format!(
            r#"<LabelDecoration name="Рамка" id="700"><Border width="{width}"><v8ui:style xsi:type="v8ui:ControlBorderType">{style_name}</v8ui:style></Border></LabelDecoration>"#
        )
    };
    let calendar_border = r#"<CalendarField name="Календарь" id="700"><Border width="1"><v8ui:style xsi:type="v8ui:ControlBorderType">Single</v8ui:style></Border></CalendarField>"#;
    let border_at = |item: &[Node], path: &[usize]| -> Vec<Node> {
        let (first, rest) = path.split_first().unwrap();
        let mut node = &item[*first];
        for idx in rest {
            node = &node.as_list().unwrap()[*idx];
        }
        node.as_list().unwrap().to_vec()
    };
    for (platform, non_default_style) in [
        ("8.3.20", zero),
        ("8.3.21", zero),
        ("8.3.22", style),
        ("8.3.23", style),
        ("8.3.27", style),
    ] {
        let profile = bundle
            .resolve(&ProfileSelector::new().platform(platform))
            .unwrap();

        // WithoutBorder width=1 для PeriodField — не шаблонная рамка
        // (шаблон PeriodField — Single width=1): 8.3.20/8.3.21 пишут zero,
        // 8.3.22+ сохраняют 48312c09-... (сверено с платформой 8.3.21/8.3.22).
        let built = build_form_built(profile, period_border, "").unwrap();
        let node = built_form0(&built);
        let item = find_named_item(&node, "Период").expect("Период в form0");
        let border = border_at(item, &[39, 8]);
        assert_eq!(border[3], Node::atom("0"), "platform={platform} code");
        assert_eq!(border[4], Node::atom("1"), "platform={platform} width");
        assert_eq!(
            border[6],
            Node::atom(non_default_style),
            "platform={platform} PeriodField WithoutBorder width=1 style-GUID"
        );

        // LabelDecoration WithoutBorder width=1 совпадает с шаблонной рамкой
        // (код 0, ширина 1): платформа не перезаписывает рамку и сохраняет
        // шаблонный style-GUID 48312c09-... на всех платформах.
        let built = build_form_built(profile, &label_border("WithoutBorder", 1), "").unwrap();
        let node = built_form0(&built);
        let item = find_named_item(&node, "Рамка").expect("Рамка в form0");
        let border = border_at(item, &[18, 8]);
        assert_eq!(border[3], Node::atom("0"), "platform={platform} code");
        assert_eq!(border[4], Node::atom("1"), "platform={platform} width");
        assert_eq!(
            border[6],
            Node::atom(style),
            "platform={platform} LabelDecoration WithoutBorder width=1 (template default) style-GUID"
        );

        // WithoutBorder width=2: [3] совпадает с шаблоном, [4] отличается —
        // проверка «same» обязана сравнивать весь список, а не только [3]/[4].
        let built = build_form_built(profile, &label_border("WithoutBorder", 2), "").unwrap();
        let node = built_form0(&built);
        let item = find_named_item(&node, "Рамка").expect("Рамка в form0");
        let border = border_at(item, &[18, 8]);
        assert_eq!(border[4], Node::atom("2"), "platform={platform} width=2");
        assert_eq!(
            border[6],
            Node::atom(non_default_style),
            "platform={platform} LabelDecoration WithoutBorder width=2 style-GUID"
        );

        // Контроль: Single width=1 по-прежнему пишет код 1 и GUID по платформе.
        let built = build_form_built(profile, &label_border("Single", 1), "").unwrap();
        let node = built_form0(&built);
        let item = find_named_item(&node, "Рамка").expect("Рамка в form0");
        let border = border_at(item, &[18, 8]);
        assert_eq!(
            border[3],
            Node::atom("1"),
            "platform={platform} Single code"
        );
        assert_eq!(
            border[4],
            Node::atom("1"),
            "platform={platform} Single width"
        );
        assert_eq!(
            border[6],
            Node::atom(non_default_style),
            "platform={platform} Single style-GUID"
        );

        // Контроль: Single width=2 — не-шаблонная рамка.
        let built = build_form_built(profile, &label_border("Single", 2), "").unwrap();
        let node = built_form0(&built);
        let item = find_named_item(&node, "Рамка").expect("Рамка в form0");
        let border = border_at(item, &[18, 8]);
        assert_eq!(border[3], Node::atom("1"), "platform={platform} code");
        assert_eq!(border[4], Node::atom("2"), "platform={platform} width=2");
        assert_eq!(
            border[6],
            Node::atom(non_default_style),
            "platform={platform} Single width=2 style-GUID"
        );

        // Контроль: CalendarField Single width=1 совпадает с шаблонной рамкой
        // (Single width=1) и не должен меняться — GUID остаётся шаблонным.
        let built = build_form_built(profile, calendar_border, "").unwrap();
        let node = built_form0(&built);
        let item = find_named_item(&node, "Календарь").expect("Календарь в form0");
        let border = border_at(item, &[39, 18]);
        assert_eq!(border[3], Node::atom("1"), "platform={platform} code");
        assert_eq!(border[4], Node::atom("1"), "platform={platform} width");
        assert_eq!(
            border[6],
            Node::atom(style),
            "platform={platform} CalendarField Single width=1 (template default) style-GUID"
        );
    }
}

#[test]
fn form_level_table_is_rejected_and_child_table_is_valid() {
    let bundle = range_bundle();
    for platform in ["8.3.20", "8.3.21", "8.3.22", "8.3.23", "8.3.27"] {
        let profile = bundle
            .resolve(&ProfileSelector::new().platform(platform))
            .unwrap();
        let err = build_form_built(profile, "", r#"<Table name="Т" id="100"/>"#)
            .err()
            .expect("ожидалась ошибка Form.Table");
        assert!(
            err.contains("Table")
                && (err.contains("не поддержано") || err.contains("не поддерживается")),
            "platform={platform}: {err}"
        );
        // Контроль: Table как дочерний элемент ChildItems — валидный элемент.
        let built = build_form_built(
            profile,
            r#"<Table name="Т" id="100"><ChildItems/></Table>"#,
            "",
        )
        .unwrap();
        let node = built_form0(&built);
        assert!(find_named_item(&node, "Т").is_some());
    }
}

#[test]
fn nested_table_in_nested_contexts_fails_closed() {
    let bundle = range_bundle();
    for platform in ["8.3.20", "8.3.21", "8.3.22", "8.3.23", "8.3.27"] {
        let profile = bundle
            .resolve(&ProfileSelector::new().platform(platform))
            .unwrap();
        for xml in [
            r#"<Table name="Т" id="100"><AutoCommandBar name="АКП" id="101"><Table name="Т2" id="102"/></AutoCommandBar></Table>"#,
            r#"<InputField name="П" id="100"><ContextMenu name="КМ" id="101"><Table name="Т" id="102"/></ContextMenu></InputField>"#,
            r#"<InputField name="П" id="100"><ExtendedTooltip name="ПП" id="101"><Table name="Т" id="102"/></ExtendedTooltip></InputField>"#,
            r#"<InputField name="П" id="100"><ContextMenu name="КМ" id="101"><PredefinedChildItems><Table name="Т" id="102"/></PredefinedChildItems></ContextMenu></InputField>"#,
        ] {
            let err = build_form_built(profile, xml, "")
                .err()
                .expect("ожидалась ошибка вложенного Table");
            assert!(
                err.contains("вложенный Table"),
                "platform={platform}: {err}"
            );
            if matches!(platform, "8.3.20" | "8.3.21" | "8.3.22") {
                assert!(err.contains("4/50"), "platform={platform}: {err}");
            } else {
                assert!(err.contains("не поддержан"), "platform={platform}: {err}");
            }
        }
        // Контроль: валидный вложенный Table InputField в 4/50 продолжает работать.
        if matches!(platform, "8.3.23" | "8.3.27") {
            let built = build_form_built(
                profile,
                r#"<InputField name="П" id="100"><Table name="Т" id="101"><ChildItems/></Table></InputField>"#,
                "",
            )
            .unwrap();
            let node = built_form0(&built);
            assert!(find_named_item(&node, "Т").is_some());
        }
    }
}

fn built_form0(built: &form::FormBuilt) -> Node {
    built.form0.clone()
}
