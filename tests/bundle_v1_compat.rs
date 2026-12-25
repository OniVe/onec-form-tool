use onec_form_tool::brace::{self, Node};
use onec_form_tool::bundle::{CompiledBundle, ProfileSelector};
use onec_form_tool::container::{self, Entry};
use onec_form_tool::epf;
use std::collections::HashMap;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture(name: &str) -> PathBuf {
    root().join("tests").join("fixtures").join(name)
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

#[test]
fn v1_bundle_loads_resolves_validates_and_matches_v2_build() {
    let v1_bytes = std::fs::read(fixture("platform-8.3.20-v1.v8fb")).unwrap();
    assert_eq!(
        u16::from_le_bytes(v1_bytes[4..6].try_into().unwrap()),
        1,
        "сохранённая фикстура должна оставаться форматом v1"
    );
    assert_eq!(
        onec_form_tool::bundle::sha256_hex(&v1_bytes),
        "2ab9c97674e554f439fb0817555106716a41417f10828b426380992ce0313b5d"
    );

    let v1 = CompiledBundle::from_bytes(&v1_bytes).unwrap();
    v1.validate_all().unwrap();
    assert_eq!(v1.to_bytes().unwrap(), v1_bytes);

    let lazy = CompiledBundle::from_bytes_lazy(&v1_bytes).unwrap();
    let sel = ProfileSelector::new()
        .platform("8.3.20")
        .format("4/49")
        .xml_schema("2.13")
        .compat("8.3.20");
    let p_v1 = v1.resolve(&sel).unwrap();
    let p_lazy = lazy.resolve(&sel).unwrap();
    assert_eq!(p_v1, p_lazy);
    assert_eq!(p_v1.id, "platform-8.3.20");
    assert_eq!(p_v1.layout.platform_version, "80320");

    let v2_bytes = std::fs::read(fixture("platform-8.3.20.v8fb")).unwrap();
    assert_eq!(
        u16::from_le_bytes(v2_bytes[4..6].try_into().unwrap()),
        2,
        "пересобранная фикстура должна быть форматом v2"
    );
    let v2 = CompiledBundle::from_bytes(&v2_bytes).unwrap();
    assert_eq!(
        v1.profiles().unwrap(),
        v2.profiles().unwrap(),
        "v1 и v2 декодируют одинаковые профили"
    );
    let p_v2 = v2.resolve(&sel).unwrap();

    for (src, golden) in [
        ("Oracle449Nested.xml", "Oracle449Nested.epf"),
        ("Oracle449Report.xml", "Oracle449Report.erf"),
    ] {
        let built_v1 = epf::build_epf_bytes(&fixture(src), p_v1).unwrap();
        let built_v2 = epf::build_epf_bytes(&fixture(src), p_v2).unwrap();
        let ours_v1 = container::read_container(&built_v1).unwrap();
        let ours_v2 = container::read_container(&built_v2).unwrap();
        let gold = container::read_epf(&fixture(golden)).unwrap();
        assert_equivalent(&ours_v1, &gold);
        assert_equivalent(&ours_v2, &gold);
    }
}
