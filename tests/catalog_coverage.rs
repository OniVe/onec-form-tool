use onec_form_tool::bundle::{CompiledBundle, validate_catalog_coverage};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

fn load(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn platform_8320_bundle_covers_catalog_and_has_checksums() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let bundle = CompiledBundle::load_file(root.join("tests/fixtures/platform-8.3.20.v8fb"))
        .expect("fixture .v8fb должен загружаться с проверкой magic/version/checksum");
    let profile = bundle.resolve_default().expect("единственный профиль");
    assert_eq!(profile.platform, "8.3.20");
    assert_eq!(profile.format, "4/49");
    assert_eq!(profile.layout.platform_version, "80320");
    let coverage =
        validate_catalog_coverage(profile, &root.join("tools/platform_logform_catalog.json"))
            .expect("бандл должен покрывать весь каталог");
    assert_eq!(coverage.object_types, 65);
    assert_eq!(coverage.properties, 2272);
}

#[test]
fn oracle_props_covers_every_platform_catalog_type_and_property() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let catalog = load(&root.join("tools/platform_logform_catalog.json"));
    let oracle = load(&root.join("data/oracle_props_449.json"));

    let cat_types = catalog["object_types"].as_object().expect("object_types");
    let ora_contexts = oracle["contexts"].as_object().expect("contexts");
    assert_eq!(cat_types.len(), 65);
    assert_eq!(ora_contexts.len(), cat_types.len());

    let mut catalog_prop_count = 0usize;
    let mut oracle_prop_count = 0usize;
    for (ctx, info) in cat_types {
        let cat_props = info["properties"].as_object().expect("properties");
        let ora_props = ora_contexts
            .get(ctx)
            .and_then(Value::as_object)
            .unwrap_or_else(|| panic!("в oracle_props нет контекста {ctx}"));
        let cat_names: BTreeSet<&str> = cat_props.keys().map(String::as_str).collect();
        let ora_names: BTreeSet<&str> = ora_props.keys().map(String::as_str).collect();
        assert_eq!(
            cat_names, ora_names,
            "набор свойств {ctx} не совпадает с tools/platform_logform_catalog.json"
        );
        for (prop, spec) in ora_props {
            let codec = spec["codec"].as_str().unwrap_or("");
            assert!(
                !codec.is_empty(),
                "у {ctx}.{prop} пустой codec в oracle_props_449.json"
            );
            let cat_type = cat_props[prop].get("type").and_then(Value::as_str);
            if let Some(cat_type) = cat_type {
                assert_eq!(
                    spec["catalog_type"].as_str(),
                    Some(cat_type),
                    "у {ctx}.{prop} catalog_type не совпадает с каталогом"
                );
            }
        }
        catalog_prop_count += cat_names.len();
        oracle_prop_count += ora_names.len();
    }
    assert_eq!(catalog_prop_count, 2272);
    assert_eq!(oracle_prop_count, catalog_prop_count);

    // Платформенно отклоняемые/особые свойства должны быть явно помечены,
    // а не молча потеряны или помечены как noop.
    for prop in [
        "ContextMenu",
        "ExtendedTooltip",
        "SearchStringAddition",
        "SearchControlAddition",
        "ViewStatusAddition",
    ] {
        assert_eq!(
            oracle["contexts"]["Form"][prop]["codec"], "platform_rejected",
            "Form.{prop} должен быть помечен platform_rejected"
        );
    }
    for ctx in [
        "SearchStringAddition",
        "ViewStatusAddition",
        "SearchControlAddition",
    ] {
        assert_eq!(
            oracle["contexts"][ctx]["Source"]["codec"],
            "platform_rejected"
        );
    }
    assert_eq!(
        oracle["contexts"]["Button"]["Parameter"]["codec"],
        "typed_str"
    );
    assert_eq!(
        oracle["contexts"]["Button"]["Parameter"]["paths"],
        serde_json::json!([[33]])
    );
    assert_eq!(
        oracle["contexts"]["Button"]["CommandName"]["codec"],
        "command_ref"
    );
}
