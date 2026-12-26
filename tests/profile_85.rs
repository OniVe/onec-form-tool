use onec_form_tool::brace::{self, Node};
use onec_form_tool::bundle::{
    self, CompiledBundle, ProfileSelector, compile_bundle_85_from_data,
    compile_bundle_851_from_data, compile_range_bundle_85_from_data,
};
use onec_form_tool::container;
use onec_form_tool::epf;
use onec_form_tool::form;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
fn fixture(name: &str) -> PathBuf {
    root().join("tests/fixtures").join(name)
}
fn release(name: &str) -> PathBuf {
    root().join("profiles").join(name)
}
fn bundle() -> CompiledBundle {
    CompiledBundle::load_file(fixture("platform-range-8.3.20-8.5.v8fb")).unwrap()
}
fn parse_brace(data: &[u8]) -> Node {
    brace::parse(std::str::from_utf8(data).unwrap()).unwrap()
}
fn form0_of(entries: &[container::Entry]) -> Node {
    let e = entries
        .iter()
        .find(|e| e.name.ends_with(".0") && e.data.starts_with(&[0xef, 0xbb, 0xbf, b'{', b'4']))
        .unwrap();
    parse_brace(&e.data)
}
fn header_of(entries: &[container::Entry]) -> Node {
    let e = entries
        .iter()
        .find(|e| e.name == "55555555-5555-4555-8555-555555555555")
        .unwrap();
    parse_brace(&e.data)
}
fn props_of(form0: &Node) -> &[Node] {
    form0.as_list().unwrap()[1].as_list().unwrap()
}
fn single_item_body(form0: &Node) -> Vec<Node> {
    props_of(form0)[25]
        .as_list()
        .expect("тело единственного элемента формы")
        .to_vec()
}
fn minimal_xml(version: &str, child: &str, form_prop: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Form xmlns="http://v8.1c.ru/8.3/xcf/logform" xmlns:app="http://v8.1c.ru/8.2/managed-application/core" xmlns:cfg="http://v8.1c.ru/8.1/data/enterprise/current-config" xmlns:v8="http://v8.1c.ru/8.1/data/core" xmlns:xr="http://v8.1c.ru/8.3/xcf/readable" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" version="{version}">
<AutoCommandBar name="ФормаКоманднаяПанель" id="-1"/>
{form_prop}
<ChildItems>{child}</ChildItems>
<Attributes>
<Attribute name="Объект" id="1"><Type><v8:Type>cfg:ExternalDataProcessorObject.ProbeAll</v8:Type></Type><MainAttribute>true</MainAttribute></Attribute>
<Attribute name="Данные" id="2"><Type><v8:Type>xs:string</v8:Type></Type></Attribute>
</Attributes>
<Commands/>
</Form>"#
    )
}
fn build_min(
    profile: &onec_form_tool::bundle::PlatformProfile,
    xml: &str,
) -> Result<form::FormBuilt, String> {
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
        xml,
        "",
        None,
        false,
        "11111111-1111-4111-8111-111111111111",
    )
}
fn expect_err(profile: &onec_form_tool::bundle::PlatformProfile, xml: &str, what: &str) -> String {
    match build_min(profile, xml) {
        Ok(_) => panic!("{what}: ожидалась ошибка"),
        Err(e) => e,
    }
}

#[test]
fn range_85_resolves_selectors_and_keeps_83_profiles() {
    let b = bundle();
    assert_eq!(b.platform_range(), ">=8.3.20,<8.6");
    for platform in ["8.5.4", "8.5.4.2071", "8.5.4.2072"] {
        let p = b
            .resolve(&ProfileSelector::new().platform(platform))
            .unwrap();
        assert_eq!(p.id, "platform-8.5.4");
        assert_eq!(p.format, "4/59");
        assert_eq!(p.xml_schema, "2.22");
        assert_eq!(p.platform_range, ">=8.5.4,<8.6");
        assert_eq!(p.compat, vec!["8.5.4".to_string()]);
        assert_eq!(p.layout.platform_version, "80504");
        assert_eq!(p.layout.binary_version_major, 216);
        assert_eq!(p.layout.binary_version_minor, 0);
        assert_eq!(p.layout.form_layout, 59);
    }
    for sel in [
        ProfileSelector::new().platform("8.5.4").format("4/59"),
        ProfileSelector::new().platform("8.5.4").xml_schema("2.22"),
        ProfileSelector::new().platform("8.5.4").compat("8.5.4"),
        ProfileSelector::new().xml_schema("2.22"),
        ProfileSelector::new().compat("8.5.4"),
    ] {
        let p = b.resolve(&sel).unwrap_or_else(|e| panic!("{sel:?}: {e}"));
        assert_eq!(p.id, "platform-8.5.4", "{sel:?}");
    }
    for platform in ["8.5.1", "8.5.1.1664", "8.5.2", "8.5.3"] {
        let p = b
            .resolve(&ProfileSelector::new().platform(platform))
            .unwrap();
        assert_eq!(p.id, "platform-8.5.1", "{platform}");
        assert_eq!(p.format, "4/59");
        assert_eq!(p.xml_schema, "2.21");
        assert_eq!(p.platform_range, ">=8.5.1,<8.5.4");
        assert_eq!(p.compat, vec!["8.5.1".to_string()]);
        assert_eq!(p.layout.platform_version, "80501");
        assert_eq!(p.layout.binary_version_major, 216);
        assert_eq!(p.layout.binary_version_minor, 0);
        assert_eq!(p.layout.form_layout, 59);
    }
    for sel in [
        ProfileSelector::new().platform("8.5.1").format("4/59"),
        ProfileSelector::new().platform("8.5.1").xml_schema("2.21"),
        ProfileSelector::new().platform("8.5.1").compat("8.5.1"),
        ProfileSelector::new().format("4/59").xml_schema("2.21"),
        ProfileSelector::new().xml_schema("2.21"),
        ProfileSelector::new().compat("8.5.1"),
    ] {
        let p = b.resolve(&sel).unwrap_or_else(|e| panic!("{sel:?}: {e}"));
        assert_eq!(p.id, "platform-8.5.1", "{sel:?}");
    }
    for platform in ["8.3.20", "8.3.21", "8.3.22", "8.3.23", "8.3.27"] {
        let old = b
            .resolve(&ProfileSelector::new().platform(platform))
            .unwrap();
        assert_ne!(old.id, "platform-8.5.4");
        assert_ne!(old.format, "4/59");
    }
    for sel in [
        // 8.5.0 не входит в диапазон 8.5.1, 8.5 — тем более; 8.5.4 идёт
        // только в свой профиль.
        ProfileSelector::new().platform("8.5"),
        ProfileSelector::new().platform("8.5.0"),
        ProfileSelector::new().platform("8.6"),
        ProfileSelector::new().platform("8.3.28"),
        ProfileSelector::new().platform("8.4"),
        ProfileSelector::new().platform("8.5.4").compat("8.5"),
        ProfileSelector::new().platform("8.5.4").xml_schema("2.21"),
        ProfileSelector::new().compat("8.5"),
        ProfileSelector::new().platform("8.5.1").xml_schema("2.22"),
        ProfileSelector::new().platform("8.5.1").compat("8.5.4"),
        ProfileSelector::new().format("4/59"),
        ProfileSelector::new().platform("8.5.4").format("4/50"),
        ProfileSelector::new().platform("8.5.4").xml_schema("2.20"),
        ProfileSelector::new().platform("8.5.4").compat("8.3.27"),
        ProfileSelector::new().platform("8.3.27").format("4/59"),
        ProfileSelector::new()
            .platform("8.3.27")
            .format("4/59")
            .xml_schema("2.22")
            .compat("8.5.4"),
        ProfileSelector::new()
            .platform("8.5.4")
            .format("4/59")
            .compat("8.3"),
        ProfileSelector::new().format("4/50").xml_schema("2.22"),
    ] {
        assert!(
            b.resolve(&sel).is_err(),
            "несовместимый селектор {sel:?} должен отвергаться"
        );
    }
}

#[test]
fn range_85_compilation_is_deterministic_and_covers_catalog() {
    let data = root().join("data");
    let args = (
        &data,
        root().join("tools/platform_logform_catalog.json"),
        root().join("tools/platform_logform_catalog_8321.json"),
        root().join("tools/platform_logform_catalog_8322.json"),
        root().join("tools/platform_logform_catalog_8323.json"),
        root().join("tools/platform_logform_catalog_8327.json"),
        root().join("tools/platform_logform_catalog_851.json"),
        root().join("tools/platform_logform_catalog_85.json"),
    );
    let (a, cov) = compile_range_bundle_85_from_data(
        args.0, &args.1, &args.2, &args.3, &args.4, &args.5, &args.6, &args.7,
    )
    .unwrap_or_else(|e| panic!("сборка: {e}"));
    let (b2, cov2) = compile_range_bundle_85_from_data(
        &data,
        &root().join("tools/platform_logform_catalog.json"),
        &root().join("tools/platform_logform_catalog_8321.json"),
        &root().join("tools/platform_logform_catalog_8322.json"),
        &root().join("tools/platform_logform_catalog_8323.json"),
        &root().join("tools/platform_logform_catalog_8327.json"),
        &root().join("tools/platform_logform_catalog_851.json"),
        &root().join("tools/platform_logform_catalog_85.json"),
    )
    .unwrap();
    assert_eq!(a, b2, "сборка --range-85 должна быть детерминирована");
    assert_eq!(
        a,
        std::fs::read(fixture("platform-range-8.3.20-8.5.v8fb")).unwrap()
    );
    assert_eq!((cov.profiles, cov.overlays), (5, 2));
    assert_eq!((cov2.profiles, cov2.overlays), (5, 2));
    for (coverage, expected, label) in [
        (&cov.coverage_8320, (65, 2272), "8.3.20"),
        (&cov.coverage_8321, (66, 2384), "8.3.21"),
        (&cov.coverage_8322, (66, 2384), "8.3.22"),
        (&cov.coverage_8323, (66, 2404), "8.3.23"),
        (&cov.coverage_8327, (66, 2405), "8.3.27"),
        (&cov.coverage_851, (68, 2859), "8.5.1"),
        (&cov.coverage_854, (69, 2939), "8.5.4"),
    ] {
        assert_eq!(
            (coverage.object_types, coverage.properties),
            expected,
            "покрытие каталога {label}"
        );
    }
    // Проверка SHA-256 фикстуры через public helper.
    assert_eq!(
        bundle::sha256_hex(&a),
        "6b646ac2aafe346051fc985a1509112d55165bbc901324543b1f9625936181e5"
    );
    // 8.3-бандл детерминирован и совпадает с профильным файлом.
    assert_eq!(
        bundle::sha256_hex(&std::fs::read(release("platform-range-8.3.20-8.3.27.v8fb")).unwrap()),
        "4e1eacce5ae0e657c4154d9c2e139ef3076098f86f69b6fc646541814ccf865b"
    );
}

#[test]
fn only_85_bundle_compilation_is_deterministic_and_covers_catalog() {
    let data = root().join("data");
    let catalog85 = root().join("tools/platform_logform_catalog_85.json");
    let (a, cov) = compile_bundle_85_from_data(&data, &catalog85).unwrap_or_else(|e| panic!("{e}"));
    let (b, cov2) = compile_bundle_85_from_data(&data, &catalog85).unwrap();
    assert_eq!(a, b, "сборка --only-85 должна быть детерминирована");
    assert_eq!(
        a,
        std::fs::read(release("platform-8.5.4.v8fb")).unwrap(),
        "--only-85 должен совпадать с фикстурой platform-8.5.4.v8fb"
    );
    assert_eq!(
        bundle::sha256_hex(&a),
        "2bc77c73e1bc0a0d4aa8767a39f7453fdb95b4004a69b3836524a0f61b0be74c"
    );
    assert_eq!((cov.object_types, cov.properties), (69, 2939));
    assert_eq!(cov, cov2);

    let bundle = CompiledBundle::load_file(release("platform-8.5.4.v8fb")).unwrap();
    assert_eq!(bundle.platform_range(), ">=8.5.4,<8.6");
    assert_eq!(bundle.profiles().unwrap().len(), 1);
    assert_eq!(bundle.overlay_count(), 0);
    for platform in ["8.5.4", "8.5.4.2071", "8.5.4.2072"] {
        let p = bundle
            .resolve(&ProfileSelector::new().platform(platform))
            .unwrap();
        assert_eq!(p.id, "platform-8.5.4");
        assert_eq!(p.platform_range, ">=8.5.4,<8.6");
        assert_eq!(p.format, "4/59");
        assert_eq!(p.xml_schema, "2.22");
        assert_eq!(p.compat, vec!["8.5.4".to_string()]);
        assert_eq!(p.layout.platform_version, "80504");
        assert_eq!(p.layout.form_layout, 59);
        assert_eq!(p.layout.form_format, 4);
    }
    for platform in ["8.3.20", "8.3.23", "8.3.27", "8.5", "8.5.1", "8.6"] {
        assert!(
            bundle
                .resolve(&ProfileSelector::new().platform(platform))
                .is_err(),
            "8.5-only бандл не должен содержать профиль под {platform}"
        );
    }
}

#[test]
fn only_851_bundle_compilation_is_deterministic_and_covers_catalog() {
    let data = root().join("data");
    let catalog851 = root().join("tools/platform_logform_catalog_851.json");
    let (a, cov) =
        compile_bundle_851_from_data(&data, &catalog851).unwrap_or_else(|e| panic!("{e}"));
    let (b, cov2) = compile_bundle_851_from_data(&data, &catalog851).unwrap();
    assert_eq!(a, b, "сборка --only-851 должна быть детерминирована");
    assert_eq!(
        a,
        std::fs::read(release("platform-8.5.1.v8fb")).unwrap(),
        "--only-851 должен совпадать с фикстурой platform-8.5.1.v8fb"
    );
    assert_eq!(
        bundle::sha256_hex(&a),
        "340bc609dce3b692fa868a515c3e28b503e661473ac90c1ba688f80fa9c2a3e9"
    );
    assert_eq!((cov.object_types, cov.properties), (68, 2859));
    assert_eq!(cov, cov2);

    let bundle = CompiledBundle::load_file(release("platform-8.5.1.v8fb")).unwrap();
    assert_eq!(bundle.platform_range(), ">=8.5.1,<8.5.4");
    assert_eq!(bundle.profiles().unwrap().len(), 1);
    assert_eq!(bundle.overlay_count(), 0);
    for platform in ["8.5.1", "8.5.1.1664", "8.5.2", "8.5.3"] {
        let p = bundle
            .resolve(&ProfileSelector::new().platform(platform))
            .unwrap();
        assert_eq!(p.id, "platform-8.5.1");
        assert_eq!(p.platform_range, ">=8.5.1,<8.5.4");
        assert_eq!(p.format, "4/59");
        assert_eq!(p.xml_schema, "2.21");
        assert_eq!(p.compat, vec!["8.5.1".to_string()]);
        assert_eq!(p.layout.platform_version, "80501");
        assert_eq!(p.layout.form_layout, 59);
        assert_eq!(p.layout.form_format, 4);
        p.validate().unwrap();
    }
    let sel = ProfileSelector::new()
        .platform("8.5.1.1664")
        .format("4/59")
        .xml_schema("2.21")
        .compat("8.5.1");
    assert_eq!(bundle.resolve(&sel).unwrap().id, "platform-8.5.1");
    for platform in ["8.3.20", "8.3.23", "8.3.27", "8.5", "8.5.0", "8.5.4", "8.6"] {
        assert!(
            bundle
                .resolve(&ProfileSelector::new().platform(platform))
                .is_err(),
            "8.5.1-only бандл не должен содержать профиль под {platform}"
        );
    }
}

#[test]
fn bundle_build_only_85_cli_is_deterministic_and_mutually_exclusive() {
    let dir = std::env::temp_dir().join(format!(
        "onec-form-tool-85-cli-{}-{}",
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
        let result = std::process::Command::new(env!("CARGO_BIN_EXE_bundle-build"))
            .args([
                "--only-85",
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
            "bundle-build --only-85: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(
            stdout.contains("профиль 8.5.4: 69 object_types / 2939 свойств")
                && stdout.contains("platform-8.5.4"),
            "{stdout}"
        );
    }
    let a = std::fs::read(&out_a).unwrap();
    let b = std::fs::read(&out_b).unwrap();
    assert_eq!(bundle::sha256_hex(&a), bundle::sha256_hex(&b));
    assert_eq!(a, std::fs::read(release("platform-8.5.4.v8fb")).unwrap());
    for flags in [
        vec!["--range", "--only-85"],
        vec!["--range-85", "--only-85"],
        vec!["--range", "--range-85"],
        vec!["--only-85", "--only-851"],
    ] {
        let result = std::process::Command::new(env!("CARGO_BIN_EXE_bundle-build"))
            .args(flags.iter())
            .current_dir(root())
            .output()
            .unwrap();
        assert_eq!(
            result.status.code(),
            Some(2),
            "{flags:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bundle_build_only_851_cli_is_deterministic_and_mutually_exclusive() {
    let dir = std::env::temp_dir().join(format!(
        "onec-form-tool-851-cli-{}-{}",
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
        let result = std::process::Command::new(env!("CARGO_BIN_EXE_bundle-build"))
            .args([
                "--only-851",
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
            "bundle-build --only-851: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(
            stdout.contains("профиль 8.5.1: 68 object_types / 2859 свойств")
                && stdout.contains("platform-8.5.1"),
            "{stdout}"
        );
    }
    let a = std::fs::read(&out_a).unwrap();
    let b = std::fs::read(&out_b).unwrap();
    assert_eq!(bundle::sha256_hex(&a), bundle::sha256_hex(&b));
    assert_eq!(a, std::fs::read(release("platform-8.5.1.v8fb")).unwrap());
    for flags in [
        vec!["--range", "--only-851"],
        vec!["--range-85", "--only-851"],
        vec!["--only-85", "--only-851"],
    ] {
        let result = std::process::Command::new(env!("CARGO_BIN_EXE_bundle-build"))
            .args(flags.iter())
            .current_dir(root())
            .output()
            .unwrap();
        assert_eq!(
            result.status.code(),
            Some(2),
            "{flags:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn builds_459_types_and_features_match_platform_golden_form0() {
    let b = bundle();
    let profile = b
        .resolve(&ProfileSelector::new().platform("8.5.4.2072"))
        .unwrap();
    for (src, golden) in [
        ("Oracle459Types.xml", "Oracle459Types.epf"),
        ("Oracle459Features.xml", "Oracle459Features.epf"),
        ("Oracle459FormExtras.xml", "Oracle459FormExtras.epf"),
        ("Oracle459FormBag.xml", "Oracle459FormBag.epf"),
        ("Oracle449Report.xml", "Oracle459Report.erf"),
    ] {
        let bytes =
            epf::build_epf_bytes(&fixture(src), profile).unwrap_or_else(|e| panic!("{src}: {e}"));
        let ours = container::read_container(&bytes).unwrap();
        let gold = container::read_epf(&fixture(golden)).unwrap();
        assert_eq!(
            form0_of(&ours),
            form0_of(&gold),
            "{src}: form0 должен совпадать с golden платформы 8.5.4"
        );
        let form0 = form0_of(&ours);
        let props = props_of(&form0);
        assert_eq!(props[0], Node::atom("59"));
        assert_eq!(
            ours.iter().find(|e| e.name == "version").unwrap().data,
            gold.iter().find(|e| e.name == "version").unwrap().data
        );
        let version = parse_brace(&ours.iter().find(|e| e.name == "version").unwrap().data);
        assert_eq!(
            brace::write(&version).replace(['\r', '\n'], ""),
            "{{216,0,{80504,0}}}"
        );
        assert_eq!(
            header_of(&ours),
            header_of(&gold),
            "{src}: header формы должен полностью совпадать с golden 8.5.4"
        );
        assert!(props.len() >= 36 + 22, "хвост формы 36 слотов");
    }
}

#[test]
fn builds_851_features_match_platform_golden_form0() {
    let b = bundle();
    let profile = b
        .resolve(&ProfileSelector::new().platform("8.5.1"))
        .unwrap();
    profile.validate().unwrap();
    let bytes = epf::build_epf_bytes(&fixture("Oracle851Features.xml"), profile).unwrap();
    let ours = container::read_container(&bytes).unwrap();
    let gold = container::read_epf(&fixture("Oracle851Features.epf")).unwrap();
    assert_eq!(
        form0_of(&ours),
        form0_of(&gold),
        "Oracle851Features.xml: form0 должен совпадать с golden платформы 8.5.1"
    );
    let form0 = form0_of(&ours);
    let props = props_of(&form0);
    assert_eq!(props[0], Node::atom("59"));
    assert_eq!(
        ours.iter().find(|e| e.name == "version").unwrap().data,
        gold.iter().find(|e| e.name == "version").unwrap().data
    );
    let version = parse_brace(&ours.iter().find(|e| e.name == "version").unwrap().data);
    assert_eq!(
        brace::write(&version).replace(['\r', '\n'], ""),
        "{{216,0,{80501,0}}}"
    );
    assert_eq!(
        header_of(&ours),
        header_of(&gold),
        "Oracle851Features.xml: дескриптор формы должен совпадать с golden 8.5.1"
    );
    assert!(props.len() >= 36 + 22);
    assert_eq!(
        bundle::sha256_hex(&std::fs::read(fixture("Oracle851Features.epf")).unwrap()),
        "d84409f9dd11bcba83f3226f73f3cee9a31a10dd35903f673d56be9e6acb2d98"
    );
}

#[test]
fn profile_851_rejects_representable_document_field_and_supports_4_59_features() {
    let b = bundle();
    let p851 = b
        .resolve(&ProfileSelector::new().platform("8.5.1"))
        .unwrap();
    p851.validate().unwrap();
    let field = r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath></InputField>"#;
    let err = expect_err(
        p851,
        &minimal_xml(
            "2.21",
            r#"<RepresentableDocumentField name="R1" id="200"/>"#,
            "",
        ),
        "RepresentableDocumentField на 8.5.1",
    );
    assert!(
        err.contains("RepresentableDocumentField") && err.contains("не поддержан"),
        "{err}"
    );
    // TextSize и вложенный Table в 8.5.1 поддержаны (как в 8.5.4).
    let xml = minimal_xml(
        "2.21",
        r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath><TextSize>Reduced</TextSize><Table name="T9" id="210"><ChildItems><InputField name="F9" id="211"><DataPath>Данные</DataPath></InputField></ChildItems></Table></InputField>"#,
        "",
    );
    let built = build_min(p851, &xml).expect("8.5.1: TextSize + вложенный Table");
    assert!(brace::write(&built.form0).contains("{59,"));
    // Панели RowActionsPanel/SelectedItemsActionsPanel отвергаются и в 8.5.1.
    let err = expect_err(
        p851,
        &minimal_xml("2.21", r#"<RowActionsPanel name="RAP1" id="300"/>"#, ""),
        "RowActionsPanel на 8.5.1",
    );
    assert!(
        err.contains("RowActionsPanel")
            && (err.contains("не поддерживается платформой")
                || err.contains("не поддержан платформой")),
        "{err}"
    );
    // F6: текст ошибки для 8.5.1 не должен ссылаться на платформу 8.5.4.
    assert!(
        err.contains("8.5.1") && !err.contains("8.5.4"),
        "ошибка должна указывать профиль 8.5.1: {err}"
    );
    // 2.21 принимается, 2.22 отвергается как более новая.
    build_min(p851, &minimal_xml("2.21", field, "")).expect("2.21 -> 8.5.1");
    build_min(p851, &minimal_xml("2.13", field, "")).expect("2.13 -> 8.5.1");
    let err = expect_err(p851, &minimal_xml("2.22", field, ""), "2.22 -> 8.5.1");
    assert!(err.contains("новее") && err.contains("2.22"), "{err}");
    let err = epf::build_epf_bytes(&fixture("Oracle459Features.xml"), p851).unwrap_err();
    assert!(
        err.contains("новее") && err.contains("2.22"),
        "MetaDataObject 2.22 -> 8.5.1: {err}"
    );
}

#[test]
fn form_properties_scale_variant_window_view_mode_and_buttons_group_picture() {
    let b = bundle();
    let p85 = b
        .resolve(&ProfileSelector::new().platform("8.5.4"))
        .unwrap();
    let field = r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath></InputField>"#;
    for (value, code) in [
        ("Auto", "0"),
        ("Normal", "1"),
        ("Compact", "2"),
        ("NormalIfPossible", "3"),
    ] {
        let xml = minimal_xml(
            "2.22",
            field,
            &format!("<ScaleVariant>{value}</ScaleVariant>"),
        );
        let built = build_min(p85, &xml).unwrap_or_else(|e| panic!("{value}: {e}"));
        assert_eq!(props_of(&built.form0)[61], Node::atom(code), "{value}");
    }
    let xml = minimal_xml("2.22", field, "<ScaleVariant>Bogus</ScaleVariant>");
    let err = expect_err(p85, &xml, "ScaleVariant bogus");
    assert!(
        err.contains("ScaleVariant") && err.contains("Bogus"),
        "{err}"
    );

    for (value, expected) in [
        ("A", "65"),
        ("AB", "4325441"),
        ("ABC", "4325441"),
        ("Normal", "7274574"),
    ] {
        let xml = minimal_xml(
            "2.22",
            field,
            &format!("<WindowViewMode>{value}</WindowViewMode>"),
        );
        let built = build_min(p85, &xml).unwrap_or_else(|e| panic!("{value}: {e}"));
        assert_eq!(
            props_of(&built.form0)[55],
            Node::atom(expected),
            "WindowViewMode={value}"
        );
    }
    let xml = minimal_xml("2.22", field, "<WindowViewMode/>");
    let built = build_min(p85, &xml).unwrap();
    assert_eq!(props_of(&built.form0)[55], Node::atom("0"));
    for value in ["InMainWindow", "InDialogWindow"] {
        let xml = minimal_xml(
            "2.22",
            field,
            &format!("<WindowViewMode>{value}</WindowViewMode>"),
        );
        let err = expect_err(p85, &xml, &format!("WindowViewMode={value}"));
        assert!(
            err.contains("WindowViewMode") && err.contains("недетерминировано"),
            "{value}: {err}"
        );
    }

    let pic = minimal_xml(
        "2.22",
        field,
        r#"<CreateButtonsGroupPicture><xr:Ref>StdPicture.Document</xr:Ref><xr:LoadTransparent>true</xr:LoadTransparent></CreateButtonsGroupPicture>"#,
    );
    let built = build_min(p85, &pic).unwrap();
    let expected =
        brace::parse(r#"{4,1,{0,894afc03-9904-465d-b671-f555ffb9b21c},"",-1,-1,1,0,""}"#).unwrap();
    assert_eq!(props_of(&built.form0)[51], expected);

    let empty_pic = minimal_xml("2.22", field, "<CreateButtonsGroupPicture/>");
    let built = build_min(p85, &empty_pic).unwrap();
    assert_eq!(
        props_of(&built.form0)[51],
        brace::parse(r#"{4,0,{0},"",-1,-1,1,0,""}"#).unwrap()
    );
    let bogus_pic = minimal_xml(
        "2.22",
        field,
        "<CreateButtonsGroupPicture>Bogus</CreateButtonsGroupPicture>",
    );
    let err = expect_err(p85, &bogus_pic, "CreateButtonsGroupPicture bogus");
    assert!(
        err.contains("CreateButtonsGroupPicture")
            && (err.contains("Bogus") || err.contains("не поддержан")),
        "{err}"
    );
}

#[test]
fn noop_codec_validates_values_by_85_catalog() {
    let b = bundle();
    let p85 = b
        .resolve(&ProfileSelector::new().platform("8.5.4"))
        .unwrap();
    let p27 = b
        .resolve(&ProfileSelector::new().platform("8.3.27"))
        .unwrap();

    for (prop, bad, good) in [
        (
            "<FixInCard>Bogus</FixInCard>",
            "<FixInCard>auto</FixInCard>",
            "FixInCard",
        ),
        (
            "<FixInCard>True</FixInCard>",
            "<FixInCard>true</FixInCard>",
            "FixInCard",
        ),
    ] {
        let bad_xml = minimal_xml(
            "2.22",
            &format!(
                r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath>{prop}</InputField>"#
            ),
            "",
        );
        let err = expect_err(p85, &bad_xml, prop);
        assert!(err.contains(good) && err.contains("не поддержано"), "{err}");
        let good_xml = minimal_xml(
            "2.22",
            &format!(
                r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath>{bad}</InputField>"#
            ),
            "",
        );
        build_min(p85, &good_xml).unwrap_or_else(|e| panic!("{bad}: {e}"));
    }
    for (prop, valid) in [("ShowInCard", "false"), ("ShowInCard", "true")] {
        let bad_xml = minimal_xml(
            "2.22",
            &format!(
                r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath><{prop}>Bogus</{prop}></InputField>"#
            ),
            "",
        );
        let err = expect_err(p85, &bad_xml, prop);
        assert!(err.contains(prop) && err.contains("boolean"), "{err}");
        let good_xml = minimal_xml(
            "2.22",
            &format!(
                r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath><{prop}>{valid}</{prop}></InputField>"#
            ),
            "",
        );
        build_min(p85, &good_xml).unwrap_or_else(|e| panic!("{prop}={valid}: {e}"));
    }
    // DisplayImportance как XML-элемент (синтетический дубль DisplayImportance1
    // в XDTO): валидное значение принимается, мусор отвергается.
    let di_good = minimal_xml(
        "2.22",
        r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath><DisplayImportance>High</DisplayImportance></InputField>"#,
        "",
    );
    build_min(p85, &di_good).expect("DisplayImportance=High");
    let di_bad = minimal_xml(
        "2.22",
        r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath><DisplayImportance>Bogus</DisplayImportance></InputField>"#,
        "",
    );
    let err = expect_err(p85, &di_bad, "DisplayImportance bogus");
    assert!(
        err.contains("DisplayImportance") && err.contains("не поддержано"),
        "{err}"
    );

    // Enum-свойство noop: AutoCommandBar.AppearanceMode (FormCommandBarAppearanceMode).
    let bad_enum = minimal_xml(
        "2.22",
        r#"<Table name="T" id="200"><AutoCommandBar name="TКП" id="201"><AppearanceMode>Bogus</AppearanceMode></AutoCommandBar></Table>"#,
        "",
    );
    let err = expect_err(p85, &bad_enum, "AppearanceMode bogus");
    assert!(
        err.contains("AppearanceMode") && err.contains("не поддержано"),
        "{err}"
    );
    for valid in ["Auto", "CommandBar", "UsualGroup"] {
        let xml = minimal_xml(
            "2.22",
            &format!(
                r#"<Table name="T" id="200"><AutoCommandBar name="TКП" id="201"><AppearanceMode>{valid}</AppearanceMode></AutoCommandBar></Table>"#
            ),
            "",
        );
        build_min(p85, &xml).unwrap_or_else(|e| panic!("AppearanceMode={valid}: {e}"));
    }

    // Integer noop.
    let bad_int = minimal_xml(
        "2.22",
        r#"<Table name="T" id="200"><FixedLeft>Bogus</FixedLeft></Table>"#,
        "",
    );
    let err = expect_err(p85, &bad_int, "FixedLeft bogus");
    assert!(
        err.contains("FixedLeft") && err.contains("десятичное"),
        "{err}"
    );
    let good_int = minimal_xml(
        "2.22",
        r#"<Table name="T" id="200"><FixedLeft>10</FixedLeft></Table>"#,
        "",
    );
    build_min(p85, &good_int).unwrap();

    // String noop: значение-строка принимается, неизвестный тип — fail-closed.
    let good_str = minimal_xml(
        "2.22",
        r#"<UsualGroup name="G" id="200"><CollapsedRepresentationItem>Заголовок</CollapsedRepresentationItem></UsualGroup>"#,
        "",
    );
    build_min(p85, &good_str).unwrap();
    // LFEDataPath: валидный путь принимается и попадает в form-head bag
    // (ключи 5/6/20), невалидный — понятная ошибка пути, а не «неизвестный тип».
    let field_f1 = r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath></InputField>"#;
    for (prop, key) in [
        ("ReportResult", "5"),
        ("DetailsData", "6"),
        ("VariantAppearance", "20"),
    ] {
        let xml = minimal_xml("2.22", field_f1, &format!("<{prop}>Данные</{prop}>"));
        let built = build_min(p85, &xml).unwrap_or_else(|e| panic!("{prop}: {e}"));
        let props = props_of(&built.form0);
        assert_eq!(props[18], Node::atom("1"), "{prop}: bag count");
        assert_eq!(props[19], Node::atom(key), "{prop}: bag key");
        assert_eq!(
            props[20],
            brace::parse(r##"{"#",11cfd3e0-86f8-4480-aaa5-dc6a6ccac689,{1,{2},""}}"##).unwrap(),
            "{prop}: LFEDataPath value"
        );
    }
    let bad_lfe = minimal_xml("2.22", field_f1, "<DetailsData>НетТакого</DetailsData>");
    let err = expect_err(p85, &bad_lfe, "DetailsData bad path");
    assert!(
        err.contains("DetailsData") && err.contains("нет реквизита"),
        "{err}"
    );

    // Статическая таблица enum-значений должна совпадать с каталогом 8.5.
    let catalog: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root().join("tools/platform_logform_catalog_85.json")).unwrap(),
    )
    .unwrap();
    let value_types = catalog["value_types"].as_object().unwrap();
    let expected = [
        (
            "FormCommandBarAppearanceMode",
            vec!["Auto", "CommandBar", "UsualGroup"],
        ),
        (
            "DisplayImportance",
            vec!["Auto", "VeryHigh", "High", "Usual", "Low", "VeryLow"],
        ),
        ("BWAValue", vec!["true", "false", "auto"]),
    ];
    for (name, values) in expected {
        let enumerations: Vec<String> = value_types[name]["enumerations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(enumerations, values, "{name}");
        let all_ctx = p85.oracle_props.values().any(|ctx| {
            ctx.values().any(|op| {
                op.codec == "noop"
                    && op
                        .catalog_type
                        .as_deref()
                        .is_some_and(|t| t.ends_with(name))
            })
        });
        assert!(all_ctx, "в oracle_props 8.5 нет noop-свойства типа {name}");
    }
    for (ctx, props) in &p85.oracle_props {
        for (name, op) in props {
            if op.codec != "noop" {
                continue;
            }
            let base = op
                .catalog_type
                .as_deref()
                .unwrap_or("")
                .rsplit_once(':')
                .map(|(_, b)| b)
                .unwrap_or("");
            if matches!(
                base,
                "FormCommandBarAppearanceMode" | "DisplayImportance" | "BWAValue"
            ) {
                continue;
            }
            assert!(
                !value_types.contains_key(base) || base == "xs:string",
                "noop {ctx}.{name}: enum-тип {base} не учтён в валидаторе"
            );
        }
    }

    // Старые профили 8.3 не меняют поведение noop-валидации (контроль).
    let legacy = minimal_xml(
        "2.20",
        r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath></InputField>"#,
        "",
    );
    build_min(p27, &legacy).unwrap();
}

#[test]
fn n1_known_catalog_types_are_validated_and_form_bag_is_encoded() {
    let b = bundle();
    let p85 = b
        .resolve(&ProfileSelector::new().platform("8.5.4"))
        .unwrap();
    let field = r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath></InputField>"#;

    // d4p1:Color — валидируется существующими правилами цвета (эффекта на form0 нет).
    for color in [
        "auto",
        "#FF0000",
        "web:Gray",
        "web:red",
        "style:BorderColor",
    ] {
        let child = format!(
            r#"<PictureField name="P1" id="200"><DataPath>Данные</DataPath><PictureColor>{color}</PictureColor></PictureField>"#
        );
        build_min(p85, &minimal_xml("2.22", &child, ""))
            .unwrap_or_else(|e| panic!("PictureColor={color}: {e}"));
    }
    for bad in ["Bogus", "web:NoSuchColor", "#12345"] {
        let child = format!(
            r#"<PictureField name="P1" id="200"><DataPath>Данные</DataPath><PictureColor>{bad}</PictureColor></PictureField>"#
        );
        let err = expect_err(
            p85,
            &minimal_xml("2.22", &child, ""),
            &format!("PictureColor={bad}"),
        );
        assert!(err.contains("PictureColor"), "{bad}: {err}");
        assert!(
            !err.contains("не поддержан для noop-свойства"),
            "{bad}: {err}"
        );
    }

    // DataCompositionComplexSettingsViewMode: Show/DontShow (платформа 8.5.4
    // не меняет form0); мусор отвергается.
    for value in ["Show", "DontShow"] {
        let child = format!(
            r#"<Table name="T1" id="200"><ComplexSettingsViewMode>{value}</ComplexSettingsViewMode><ChildItems/></Table>"#
        );
        build_min(p85, &minimal_xml("2.22", &child, ""))
            .unwrap_or_else(|e| panic!("ComplexSettingsViewMode={value}: {e}"));
    }
    let bad_complex = minimal_xml(
        "2.22",
        r#"<Table name="T1" id="200"><ComplexSettingsViewMode>Bogus</ComplexSettingsViewMode><ChildItems/></Table>"#,
        "",
    );
    let err = expect_err(p85, &bad_complex, "ComplexSettingsViewMode bogus");
    assert!(
        err.contains("ComplexSettingsViewMode") && err.contains("Show, DontShow"),
        "{err}"
    );

    // d3p1:CommandsContent у PDFDocumentField: пустой CommandSet принимается,
    // неизвестная команда/структура отвергается (как encode_command_set).
    build_min(
        p85,
        &minimal_xml(
            "2.22",
            r#"<PDFDocumentField name="P1" id="200"><DataPath>Данные</DataPath><CommandSet></CommandSet></PDFDocumentField>"#,
            "",
        ),
    )
    .expect("PDFDocumentField.CommandSet empty");
    let bad_cmd = minimal_xml(
        "2.22",
        r#"<PDFDocumentField name="P1" id="200"><DataPath>Данные</DataPath><CommandSet><ExcludedCommand>SaveValues</ExcludedCommand></CommandSet></PDFDocumentField>"#,
        "",
    );
    let err = expect_err(p85, &bad_cmd, "PDFDocumentField.CommandSet unknown command");
    assert!(
        err.contains("ExcludedCommand") && err.contains("SaveValues"),
        "{err}"
    );
    let bad_cmd2 = minimal_xml(
        "2.22",
        r#"<PDFDocumentField name="P1" id="200"><DataPath>Данные</DataPath><CommandSet><Foo/></CommandSet></PDFDocumentField>"#,
        "",
    );
    let err = expect_err(p85, &bad_cmd2, "PDFDocumentField.CommandSet structure");
    assert!(err.contains("CommandSet.Foo"), "{err}");

    // d3p1:FormItemRef: ссылка на элемент проверяется и кодируется в form-head
    // bag (GroupList -> ключ 1, CustomSettingsFolder -> ключ 23; пусто -> ["N",0]).
    for (prop, key) in [("GroupList", "1"), ("CustomSettingsFolder", "23")] {
        let xml = minimal_xml("2.22", field, &format!("<{prop}>F1</{prop}>"));
        let built = build_min(p85, &xml).unwrap_or_else(|e| panic!("{prop}: {e}"));
        let props = props_of(&built.form0);
        assert_eq!(props[18], Node::atom("1"), "{prop}: bag count");
        assert_eq!(props[19], Node::atom(key), "{prop}: bag key");
        assert_eq!(
            props[20],
            brace::parse(r#"{"N",200}"#).unwrap(),
            "{prop}: item id"
        );
        let empty = minimal_xml("2.22", field, &format!("<{prop}/>"));
        let built = build_min(p85, &empty).unwrap();
        assert_eq!(
            props_of(&built.form0)[20],
            brace::parse(r#"{"N",0}"#).unwrap(),
            "{prop}: empty ref"
        );
        let bad = minimal_xml("2.22", field, &format!("<{prop}>Nope</{prop}>"));
        let err = expect_err(p85, &bad, &format!("{prop}=Nope"));
        assert!(
            err.contains(prop) && err.contains("Nope") && err.contains("не найден"),
            "{err}"
        );
    }

    // Комбинированный bag: ключи сортируются по возрастанию (1,5,6,20,23).
    let combined = minimal_xml(
        "2.22",
        field,
        "<ReportResult>Данные</ReportResult><DetailsData>Данные</DetailsData><VariantAppearance>Данные</VariantAppearance><CustomSettingsFolder>F1</CustomSettingsFolder><GroupList>F1</GroupList>",
    );
    let built = build_min(p85, &combined).unwrap();
    let props = props_of(&built.form0);
    assert_eq!(props[18], Node::atom("5"));
    for (idx, key) in [(19usize, "1"), (21, "5"), (23, "6"), (25, "20"), (27, "23")] {
        assert_eq!(props[idx], Node::atom(key), "bag key index {idx}");
    }
}

#[test]
fn n2_decimal_noop_accepts_fraction_and_rejects_garbage() {
    let b = bundle();
    let p85 = b
        .resolve(&ProfileSelector::new().platform("8.5.4"))
        .unwrap();
    for (child, what) in [
        (
            r#"<PDFDocumentField name="P1" id="200"><DataPath>Данные</DataPath><Scale>1.5</Scale></PDFDocumentField>"#,
            "PDFDocumentField.Scale=1.5",
        ),
        (
            r#"<PDFDocumentField name="P1" id="200"><DataPath>Данные</DataPath><Scale>1</Scale></PDFDocumentField>"#,
            "PDFDocumentField.Scale=1",
        ),
        (
            r#"<Table name="T1" id="200"><FixedLeft>1.5</FixedLeft><ChildItems/></Table>"#,
            "Table.FixedLeft=1.5",
        ),
        (
            r#"<Table name="T1" id="200"><FixedRight>-0.5</FixedRight><ChildItems/></Table>"#,
            "Table.FixedRight=-0.5",
        ),
    ] {
        build_min(p85, &minimal_xml("2.22", child, "")).unwrap_or_else(|e| panic!("{what}: {e}"));
    }
    for (child, needle, what) in [
        (
            r#"<PDFDocumentField name="P1" id="200"><DataPath>Данные</DataPath><Scale>1.2.3</Scale></PDFDocumentField>"#,
            "Scale",
            "Scale=1.2.3",
        ),
        (
            r#"<Table name="T1" id="200"><FixedLeft>abc</FixedLeft><ChildItems/></Table>"#,
            "FixedLeft",
            "FixedLeft=abc",
        ),
        (
            r#"<Table name="T1" id="200"><FixedLeft>--1</FixedLeft><ChildItems/></Table>"#,
            "FixedLeft",
            "FixedLeft=--1",
        ),
    ] {
        let err = expect_err(p85, &minimal_xml("2.22", child, ""), what);
        assert!(
            err.contains(needle) && err.contains("десятичное"),
            "{what}: {err}"
        );
    }
}

#[test]
fn explicit_row_actions_and_selected_items_panels_are_rejected() {
    let b = bundle();
    let p85 = b
        .resolve(&ProfileSelector::new().platform("8.5.4"))
        .unwrap();
    for (child, prop, what) in [
        (
            r#"<RowActionsPanel name="RAP1" id="300"/>"#,
            "",
            "standalone RowActionsPanel",
        ),
        (
            r#"<SelectedItemsActionsPanel name="SIAP1" id="301"/>"#,
            "",
            "standalone SelectedItemsActionsPanel",
        ),
        (
            r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath><RowActionsPanel name="P1" id="201"/></InputField>"#,
            "",
            "InputField.RowActionsPanel",
        ),
        (
            r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath><SelectedItemsActionsPanel name="P1" id="201"/></InputField>"#,
            "",
            "InputField.SelectedItemsActionsPanel",
        ),
        (
            r#"<UsualGroup name="G1" id="200"><SelectedItemsActionsPanel name="P1" id="201"/></UsualGroup>"#,
            "",
            "UsualGroup.SelectedItemsActionsPanel",
        ),
        (
            r#"<Table name="T1" id="200"><RowActionsPanel name="P1" id="201"/><ChildItems/></Table>"#,
            "",
            "Table.RowActionsPanel",
        ),
        (
            r#"<RepresentableDocumentField name="R1" id="200"><DataPath>Данные</DataPath><RowActionsPanel name="P1" id="201"/></RepresentableDocumentField>"#,
            "",
            "RepresentableDocumentField.RowActionsPanel",
        ),
        (
            r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath></InputField>"#,
            r#"<RowActionsPanel name="P1" id="300"/>"#,
            "Form.RowActionsPanel",
        ),
    ] {
        let xml = minimal_xml("2.22", child, prop);
        let err = expect_err(p85, &xml, what);
        let tag = if what.contains("Selected") {
            "SelectedItemsActionsPanel"
        } else {
            "RowActionsPanel"
        };
        assert!(
            err.contains(tag)
                && (err.contains("не поддерживается платформой")
                    || err.contains("не поддержан платформой"))
                && !err.contains("неизвестн")
                && !err.contains("oracle-кодек"),
            "{what}: {err}"
        );
    }
    // Контроль: поле без явных панелей собирается (автопанели остаются в шаблоне).
    let ok = minimal_xml(
        "2.22",
        r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath></InputField>"#,
        "",
    );
    let built = build_min(p85, &ok).unwrap();
    assert!(
        brace::write(&built.form0).contains("F1ПанельДействийВыделенныхСтрок"),
        "автопанель поля должна остаться"
    );
}

#[test]
fn nested_table_in_4_59_is_supported_for_fields_and_fails_closed_elsewhere() {
    let b = bundle();
    let p85 = b
        .resolve(&ProfileSelector::new().platform("8.5.4"))
        .unwrap();
    for (tag, marker) in [
        ("InputField", 58usize),
        ("LabelField", 58),
        ("CheckBoxField", 58),
        ("PictureField", 58),
        ("TextDocumentField", 58),
        ("RepresentableDocumentField", 58),
        ("PDFDocumentField", 59),
    ] {
        let child = format!(
            r#"<{tag} name="F" id="200"><DataPath>Данные</DataPath><Table name="T9" id="210"><ChildItems><InputField name="F9" id="211"><DataPath>Данные</DataPath></InputField></ChildItems></Table></{tag}>"#
        );
        let built = build_min(p85, &minimal_xml("2.22", &child, ""))
            .unwrap_or_else(|e| panic!("{tag}: {e}"));
        let body = single_item_body(&built.form0);
        assert_eq!(body[marker], Node::atom("1"), "{tag}: маркер");
        let table = body[marker + 1]
            .as_list()
            .unwrap_or_else(|| panic!("{tag}: тело таблицы после маркера"));
        assert!(
            matches!(table.get(5), Some(Node::Str(s)) if s == "T9"),
            "{tag}: имя вложенной таблицы"
        );
        assert_eq!(table[11], body[11], "{tag}: DataPath наследуется");
        assert_eq!(body.len(), 75 + usize::from(tag == "PDFDocumentField"));
    }
    for (child, needle, what) in [
        (
            r#"<UsualGroup name="G" id="200"><Table name="T9" id="210"/></UsualGroup>"#,
            "вложенный Table",
            "UsualGroup.Table",
        ),
        (
            r#"<Button name="B" id="200"><Table name="T9" id="210"/></Button>"#,
            "вложенный Table",
            "Button.Table",
        ),
        (
            r#"<LabelDecoration name="L" id="200"><Table name="T9" id="210"/></LabelDecoration>"#,
            "вложенный Table",
            "LabelDecoration.Table",
        ),
        (
            r#"<Table name="T" id="200"><Table name="T9" id="210"/><ChildItems/></Table>"#,
            "вложенный Table",
            "Table.Table",
        ),
        (
            r#"<InputField name="F" id="200"><DataPath>Данные</DataPath><PredefinedChildItems><Table name="T9" id="210"/></PredefinedChildItems></InputField>"#,
            "PredefinedChildItems",
            "PredefinedChildItems.Table",
        ),
        (
            r#"<InputField name="F" id="200"><DataPath>Данные</DataPath><Table name="T9" id="210"/><PredefinedChildItems><Table name="T10" id="211"/></PredefinedChildItems></InputField>"#,
            "PredefinedChildItems",
            "direct Table + PredefinedChildItems.Table",
        ),
        (
            r#"<InputField name="F" id="200"><DataPath>Данные</DataPath><PredefinedChildItems><Foo name="X" id="1"/></PredefinedChildItems></InputField>"#,
            "PredefinedChildItems",
            "PredefinedChildItems.Foo",
        ),
    ] {
        let err = expect_err(p85, &minimal_xml("2.22", child, ""), what);
        assert!(
            err.contains(needle) && (err.contains("не поддерж") || err.contains("отбрасывается")),
            "{what}: {err}"
        );
    }
    // Контроль: 4/50 (8.3.27) по-прежнему поддерживает PredefinedChildItems.Table.
    let p27 = b
        .resolve(&ProfileSelector::new().platform("8.3.27"))
        .unwrap();
    let p50_predef = minimal_xml(
        "2.20",
        r#"<InputField name="F" id="200"><DataPath>Данные</DataPath><PredefinedChildItems><Table name="T" id="210"><ChildItems/></Table></PredefinedChildItems></InputField>"#,
        "",
    );
    build_min(p27, &p50_predef).expect("4/50 PredefinedChildItems.Table не должен ломаться");
}

#[test]
fn xml_schema_version_policy_is_enforced() {
    let b = bundle();
    let p20 = b
        .resolve(&ProfileSelector::new().platform("8.3.20"))
        .unwrap();
    let p27 = b
        .resolve(&ProfileSelector::new().platform("8.3.27"))
        .unwrap();
    let p85 = b
        .resolve(&ProfileSelector::new().platform("8.5.4"))
        .unwrap();
    let child = r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath></InputField>"#;

    let err = expect_err(p20, &minimal_xml("2.22", child, ""), "2.22 -> 8.3.20");
    assert!(err.contains("новее") && err.contains("2.22"), "{err}");
    build_min(p27, &minimal_xml("2.16", child, "")).expect("2.16 -> 8.3.27");
    build_min(p85, &minimal_xml("2.13", child, "")).expect("2.13 -> 8.5.4");
    let err = expect_err(p85, &minimal_xml("2.23", child, ""), "2.23 -> 8.5.4");
    assert!(err.contains("новее") && err.contains("2.23"), "{err}");

    // Корень MetaDataObject исходника тоже проверяется.
    let err = epf::build_epf_bytes(&fixture("Oracle459Features.xml"), p20).unwrap_err();
    assert!(
        err.contains("новее") && err.contains("2.22"),
        "MetaDataObject 2.22 -> 8.3.20: {err}"
    );
    // 2.16 под 8.3.27 (XML 2.20) — старее профильной, разрешено.
    epf::build_epf_bytes(&fixture("Oracle450Features.xml"), p27).expect("2.16 -> 8.3.27");
}

#[test]
fn platform_profile_validator_checks_form_head_and_tail() {
    let b = bundle();
    let p85 = b
        .resolve(&ProfileSelector::new().platform("8.5.4"))
        .unwrap();
    let p20 = b
        .resolve(&ProfileSelector::new().platform("8.3.20"))
        .unwrap();
    p85.validate().unwrap();
    p20.validate().unwrap();

    let mut bad_head = p85.clone();
    let mut head = bad_head.templates["FormHead"].as_list().unwrap().to_vec();
    head[0] = Node::atom("50");
    bad_head
        .templates
        .insert("FormHead".into(), Node::List(head));
    let err = bad_head.validate().unwrap_err();
    assert!(err.contains("FormHead"), "{err}");

    let mut bad_tail = p85.clone();
    let mut tail = bad_tail.templates["FormTail"].as_list().unwrap().to_vec();
    tail.pop();
    bad_tail
        .templates
        .insert("FormTail".into(), Node::List(tail));
    let err = bad_tail.validate().unwrap_err();
    assert!(err.contains("FormTail") && err.contains("36"), "{err}");

    let mut no_head = p85.clone();
    no_head.templates.remove("FormHead");
    let err = no_head.validate().unwrap_err();
    assert!(err.contains("FormHead"), "{err}");

    let mut bad_tail_20 = p20.clone();
    let mut tail = bad_tail_20.templates["FormTail"]
        .as_list()
        .unwrap()
        .to_vec();
    tail.push(Node::atom("0"));
    bad_tail_20
        .templates
        .insert("FormTail".into(), Node::List(tail));
    let err = bad_tail_20.validate().unwrap_err();
    assert!(err.contains("FormTail") && err.contains("23"), "{err}");
}

#[test]
fn new_85_features_build_and_old_profiles_reject_them() {
    let b = bundle();
    let p85 = b
        .resolve(&ProfileSelector::new().platform("8.5.4"))
        .unwrap();
    let p27 = b
        .resolve(&ProfileSelector::new().platform("8.3.27"))
        .unwrap();
    let xml = minimal_xml(
        "2.22",
        r#"<RepresentableDocumentField name="R1" id="200"><AppearanceInCard>Extended</AppearanceInCard><CellMark>IconCircle</CellMark><WidthInCard>Half</WidthInCard><MarkRequiredComplete>true</MarkRequiredComplete></RepresentableDocumentField>
<InputField name="F1" id="201"><TextSize>Reduced</TextSize><AppearanceInCard>Extended</AppearanceInCard></InputField>
<CheckBoxField name="C1" id="202"><TumblerRepresentation>Text</TumblerRepresentation></CheckBoxField>
<Table name="T1" id="203"><RowActionsShowType>ShowOnHover</RowActionsShowType><CellHyperlinksRepresentation>ForAll</CellHyperlinksRepresentation><SaveColors>ByKeyForUser</SaveColors><InitialRowActivation>Activate</InitialRowActivation><MarkRequiredComplete>true</MarkRequiredComplete><CardBehaviorOnVerticalCompression>HideItems</CardBehaviorOnVerticalCompression></Table>"#,
        "<ShowCommandBar>true</ShowCommandBar>",
    );
    let built = build_min(p85, &xml).expect("8.5.4 должен собирать новые типы/свойства");
    let text = brace::write(&built.form0);
    assert!(text.contains("{59,"));

    // 8.3.27 отвергает каждый 8.5-only тип/свойство изолированно и называет его.
    let p27_feature_xml = [
        (
            r#"<RepresentableDocumentField name="R1" id="200"/>"#,
            "RepresentableDocumentField",
        ),
        (
            r#"<InputField name="F1" id="200"><TextSize>Reduced</TextSize></InputField>"#,
            "TextSize",
        ),
        (
            r#"<InputField name="F1" id="200"><AppearanceInCard>Extended</AppearanceInCard></InputField>"#,
            "AppearanceInCard",
        ),
        (
            r#"<InputField name="F1" id="200"><CellMark>IconCircle</CellMark></InputField>"#,
            "CellMark",
        ),
        (
            r#"<InputField name="F1" id="200"><WidthInCard>Half</WidthInCard></InputField>"#,
            "WidthInCard",
        ),
        (
            r#"<InputField name="F1" id="200"><MarkRequiredComplete>true</MarkRequiredComplete></InputField>"#,
            "MarkRequiredComplete",
        ),
        (
            r#"<CheckBoxField name="C1" id="200"><TumblerRepresentation>Text</TumblerRepresentation></CheckBoxField>"#,
            "TumblerRepresentation",
        ),
        (
            r#"<Table name="T1" id="200"><RowActionsShowType>ShowOnHover</RowActionsShowType></Table>"#,
            "RowActionsShowType",
        ),
        (
            r#"<Table name="T1" id="200"><CellHyperlinksRepresentation>ForAll</CellHyperlinksRepresentation></Table>"#,
            "CellHyperlinksRepresentation",
        ),
        (
            r#"<Table name="T1" id="200"><SaveColors>ByKeyForUser</SaveColors></Table>"#,
            "SaveColors",
        ),
        (
            r#"<Table name="T1" id="200"><InitialRowActivation>Activate</InitialRowActivation></Table>"#,
            "InitialRowActivation",
        ),
        (
            r#"<Table name="T1" id="200"><MarkRequiredComplete>true</MarkRequiredComplete></Table>"#,
            "MarkRequiredComplete",
        ),
        (
            r#"<Table name="T1" id="200"><CardBehaviorOnVerticalCompression>HideItems</CardBehaviorOnVerticalCompression></Table>"#,
            "CardBehaviorOnVerticalCompression",
        ),
        (
            r#"<InputField name="F1" id="200"><DataPath>Данные</DataPath></InputField>"#,
            "",
        ),
    ];
    for (child, needle) in p27_feature_xml {
        // Версия 2.20 (профильная для 8.3.27), чтобы проверялась поддержка
        // элемента/свойства, а не политика версии XML.
        let xml27 = minimal_xml("2.20", child, "");
        let result = build_min(p27, &xml27);
        if needle.is_empty() {
            result.expect("контрольное поле 8.3.27 должно собираться");
            continue;
        }
        let err = match result {
            Ok(_) => panic!("8.3.27 не должен принимать 8.5-only '{needle}'"),
            Err(e) => e,
        };
        assert!(
            err.contains(needle) && (err.contains("не поддержано") || err.contains("не поддержан")),
            "8.3.27 '{needle}': {err}"
        );
    }
}

#[test]
fn raw39_picture_field_color_updates_both_slots_in_4_59() {
    let b = bundle();
    let expected = Node::List(vec![
        Node::atom("4"),
        Node::atom("0"),
        Node::List(vec![Node::atom("255")]),
        Node::atom("0"),
    ]);
    for (platform, xml_ver, color_tag) in [
        ("8.5.1", "2.21", "PictureColor"),
        ("8.5.4", "2.22", "TextColor"),
    ] {
        let p = b
            .resolve(&ProfileSelector::new().platform(platform))
            .unwrap();
        let tpl = p.templates["PictureField"].as_list().unwrap();
        let tpl_raw39 = tpl[39].as_list().expect("шаблонный raw39 — список");
        assert_eq!(tpl_raw39.len(), 26, "{platform}: длина raw39");
        let child = format!(
            r#"<PictureField name="P1" id="200"><DataPath>Данные</DataPath><{color_tag}>#FF0000</{color_tag}></PictureField>"#
        );
        let built = build_min(p, &minimal_xml(xml_ver, &child, "")).unwrap();
        let body = single_item_body(&built.form0);
        let raw39 = body[39].as_list().unwrap();
        assert_eq!(raw39.len(), 26, "{platform}: длина raw39 в форме");
        assert_eq!(raw39[10], expected, "{platform}: слот 10");
        assert_eq!(raw39[25], expected, "{platform}: слот 25");
        // Контроль: слоты шаблона не совпадают с записанным цветом.
        assert_ne!(tpl_raw39[10], expected, "{platform}: шаблонный слот 10");
    }
}

#[test]
fn raw39_picture_field_color_rejects_non_template_len_in_4_59() {
    let b = bundle();
    for (platform, xml_ver, color_tag) in [
        ("8.5.1", "2.21", "PictureColor"),
        ("8.5.4", "2.22", "TextColor"),
    ] {
        let mut p = b
            .resolve(&ProfileSelector::new().platform(platform))
            .unwrap()
            .clone();
        let tpl = p
            .templates
            .get_mut("PictureField")
            .unwrap()
            .as_list_mut()
            .unwrap();
        let raw39 = tpl[39].as_list_mut().expect("шаблонный raw39 — список");
        assert_eq!(raw39.len(), 26, "{platform}: длина raw39");
        raw39.push(Node::atom("0"));
        let child = format!(
            r#"<PictureField name="P1" id="200"><DataPath>Данные</DataPath><{color_tag}>#FF0000</{color_tag}></PictureField>"#
        );
        let err = expect_err(
            &p,
            &minimal_xml(xml_ver, &child, ""),
            "PictureField color при raw39 длины 27",
        );
        assert!(
            err.contains("raw39 вне шаблона"),
            "{platform}: ожидалась ошибка «raw39 вне шаблона», получено: {err}"
        );
    }
}
