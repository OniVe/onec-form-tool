//! Сборка EPF из исходников Designer XML (`src/epf/<Имя>.xml` + каталог `<Имя>/`).

use crate::brace::{self, Node};
use crate::bundle::{CompiledBundle, PlatformProfile};
use crate::container::{self, Entry};
use crate::form::{self, FormBuilt, FormDescriptor};
use crate::xml;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const CLASS_ATTR: &str = "2bcef0d1-0981-11d6-b9b8-0050bae0a95d";
const CLASS_TEMPLATE: &str = "3daea016-69b7-4ed4-9453-127911372fe6";
const CLASS_FORM: &str = "d5b0e5ed-256d-401c-9c36-f630cafd8a62";
const CLASS_OTHER: &str = "ec6bb5e5-b7a8-4d75-bec9-658107a699cf";
const CLASS_EXTDP: &str = "c3831ec8-d8d5-4f93-8a22-f9bfae07327f";
const CLASS_EXTREPORT: &str = "e41aff26-25cf-4bb6-b6c1-3f478a75f374";
const CLASS_REPORT_FORM: &str = "a3b368c0-29e2-11d6-a3c7-0050bae0a776";
const CLASS_REPORT_ATTR: &str = "7e7123e0-29e2-11d6-a3c7-0050bae0a776";
const CLASS_REPORT_OTHER: &str = "b077d780-29e2-11d6-a3c7-0050bae0a776";
const CLASS_VALUE_TABLE: &str = "acf6192e-81ca-46ef-93a6-5a6968b78663";
const ZERO_UUID: &str = "00000000-0000-0000-0000-000000000000";

/// Источник профиля платформы: загруженный `.v8fb` бандл или уже выбранный
/// `PlatformProfile`.
pub trait ProfileSource {
    fn resolve_profile(&self) -> Result<&PlatformProfile, String>;
}

impl ProfileSource for CompiledBundle {
    fn resolve_profile(&self) -> Result<&PlatformProfile, String> {
        self.resolve_default()
    }
}

impl ProfileSource for PlatformProfile {
    fn resolve_profile(&self) -> Result<&PlatformProfile, String> {
        Ok(self)
    }
}

pub fn build_epf<P: ProfileSource + ?Sized>(
    source_xml: &Path,
    output: &Path,
    profile: &P,
) -> Result<(), String> {
    build_epf_with_config(source_xml, output, None, profile)
}

pub fn build_epf_with_config<P: ProfileSource + ?Sized>(
    source_xml: &Path,
    output: &Path,
    config_dir: Option<&Path>,
    profile: &P,
) -> Result<(), String> {
    let config = resolve_config_root(source_xml, config_dir);
    let bytes = build_epf_bytes_with_config(source_xml, config.as_deref(), profile)?;
    write_output_atomic(output, &bytes)?;
    Ok(())
}

static OUTPUT_TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Атомарная запись результата: временный файл в каталоге результата,
/// запись+fsync, затем rename поверх существующего файла (на Windows
/// `fs::rename` заменяет существующий файл). При ошибке временный файл
/// удаляется, старый output не изменяется.
fn write_output_atomic(output: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = output.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(parent) = parent {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let dir = parent.unwrap_or_else(|| Path::new("."));
    let file_name = output
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("output");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp = dir.join(format!(
        ".{file_name}.tmp-{}-{}-{nanos}",
        std::process::id(),
        OUTPUT_TEMP_COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let write_result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("{}: {error}", output.display()));
    }
    if let Err(error) = std::fs::rename(&temp, output) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("{}: {error}", output.display()));
    }
    Ok(())
}

pub fn build_epf_bytes<P: ProfileSource + ?Sized>(
    source_xml: &Path,
    profile: &P,
) -> Result<Vec<u8>, String> {
    let config = resolve_config_root(source_xml, None);
    build_epf_bytes_with_config(source_xml, config.as_deref(), profile)
}

fn resolve_config_root(source_xml: &Path, explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = explicit {
        return Some(dir.to_path_buf());
    }
    let src_dir = source_xml.parent()?.parent()?;
    let cf = src_dir.join("cf");
    cf.is_dir().then_some(cf)
}

pub fn build_epf_bytes_with_config<P: ProfileSource + ?Sized>(
    source_xml: &Path,
    config_dir: Option<&Path>,
    profile: &P,
) -> Result<Vec<u8>, String> {
    let profile = profile.resolve_profile()?;
    // Валидация метаданных/раскладки профиля до любой сборки.
    let _codec = profile.validate()?;
    let text = read_xml_text(source_xml)?;
    let root = xml::parse(&text)?;
    if root.local != "MetaDataObject" {
        return Err(format!("{}: ожидался MetaDataObject", source_xml.display()));
    }
    crate::bundle::validate_source_xml_version(
        root.attr("version"),
        profile,
        &source_xml.display().to_string(),
    )?;
    let (obj, is_report) = if let Some(obj) = root.child("ExternalDataProcessor") {
        (obj, false)
    } else if let Some(obj) = root.child("ExternalReport") {
        (obj, true)
    } else {
        return Err(format!(
            "{}: поддержаны только ExternalDataProcessor (EPF) и ExternalReport (ERF)",
            source_xml.display()
        ));
    };
    let file_uuid = obj
        .attr("uuid")
        .ok_or("корневой объект: нет uuid")?
        .to_string();
    let info = obj.child("InternalInfo").ok_or("нет InternalInfo")?;
    let contained = info.child("ContainedObject").ok_or("нет ContainedObject")?;
    let class_id = contained
        .child("ClassId")
        .ok_or("нет ClassId")?
        .deep_text_trim();
    let expected_class = if is_report {
        CLASS_EXTREPORT
    } else {
        CLASS_EXTDP
    };
    if class_id != expected_class {
        return Err(format!(
            "InternalInfo.ClassId: ожидался {expected_class}, получен {class_id}"
        ));
    }
    let object_id = contained
        .child("ObjectId")
        .ok_or("нет ObjectId")?
        .deep_text_trim()
        .to_string();
    let gen_node = info
        .children
        .iter()
        .find(|c| c.local == "GeneratedType" && c.attr("category") == Some("Object"))
        .ok_or("нет GeneratedType category=Object")?;
    let type_id = gen_node
        .child("TypeId")
        .ok_or("нет GeneratedType.TypeId")?
        .deep_text_trim()
        .to_string();
    let value_id = gen_node
        .child("ValueId")
        .ok_or("нет GeneratedType.ValueId")?
        .deep_text_trim()
        .to_string();

    let props = obj.child("Properties").ok_or("нет Properties")?;
    let obj_name = props
        .child("Name")
        .ok_or("нет Properties.Name")?
        .deep_text_trim()
        .to_string();
    let obj_synonym = form::parse_lstr(props.child("Synonym"));
    let obj_comment = props
        .child("Comment")
        .map(|n| n.deep_text_trim())
        .unwrap_or_default();
    let default_form_ref = props
        .child("DefaultForm")
        .map(|n| n.deep_text_trim())
        .unwrap_or_default();
    let aux_form_ref = props
        .child("AuxiliaryForm")
        .map(|n| n.deep_text_trim())
        .unwrap_or_default();
    if !aux_form_ref.is_empty() {
        return Err("AuxiliaryForm пока не поддержана".into());
    }
    if is_report {
        if let Some(schema) = props.child("MainDataCompositionSchema") {
            if !schema.deep_text_trim().is_empty() {
                return Err("ExternalReport.MainDataCompositionSchema пока не поддержан".into());
            }
        }
    }
    let mut form_names = Vec::new();
    if let Some(children) = obj.child("ChildObjects") {
        for c in &children.children {
            match c.local.as_str() {
                "Form" => form_names.push(c.deep_text_trim().to_string()),
                other => {
                    return Err(format!(
                        "ChildObjects: тип '{other}' у внешней обработки пока не поддержан (только Form)"
                    ));
                }
            }
        }
    }
    let parent_dir = source_xml
        .parent()
        .ok_or("у корневого XML нет родительского каталога")?;
    let stem = source_xml
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("у корневого XML нет имени файла")?;
    let base_dir = parent_dir.join(stem);

    // Формы.
    let mut forms = Vec::new();
    for fname in &form_names {
        let desc_path = base_dir.join("Forms").join(format!("{fname}.xml"));
        let desc_text = read_xml_text(&desc_path)?;
        let desc_doc = xml::parse(&desc_text)?;
        crate::bundle::validate_source_xml_version(
            desc_doc.attr("version"),
            profile,
            &desc_path.display().to_string(),
        )?;
        let fnode = desc_doc
            .child("Form")
            .ok_or_else(|| format!("{}: нет Form", desc_path.display()))?;
        let fuuid = fnode.attr("uuid").ok_or("Form: нет uuid")?.to_string();
        let fprops = fnode.child("Properties").ok_or("Form: нет Properties")?;
        let fname_xml = fprops
            .child("Name")
            .ok_or("Form: нет Name")?
            .deep_text_trim()
            .to_string();
        if fname_xml != *fname {
            return Err(format!(
                "{}: Name '{fname_xml}' не совпадает с именем файла/ChildObjects '{fname}'",
                desc_path.display()
            ));
        }
        if let Some(ft) = fprops.child("FormType") {
            if ft.deep_text_trim() != "Managed" {
                return Err(format!(
                    "форма {fname}: поддержаны только управляемые формы"
                ));
            }
        }
        let desc = FormDescriptor {
            uuid: fuuid.clone(),
            name: fname.clone(),
            synonym: form::parse_lstr(fprops.child("Synonym")),
            comment: fprops
                .child("Comment")
                .map(|n| n.deep_text_trim())
                .unwrap_or_default(),
        };
        let layout_path = base_dir
            .join("Forms")
            .join(fname)
            .join("Ext")
            .join("Form.xml");
        let layout = read_xml_text(&layout_path)?;
        let module_path = base_dir
            .join("Forms")
            .join(fname)
            .join("Ext")
            .join("Form")
            .join("Module.bsl");
        let module = read_text_lossy(&module_path)?;
        let built = form::build_form(
            profile, &desc, &obj_name, &type_id, &layout, &module, config_dir, is_report,
            &file_uuid,
        )?;
        forms.push((fuuid, fname.clone(), built));
    }

    let default_form_uuid = resolve_form_ref(&default_form_ref, &forms)
        .ok_or_else(|| format!("не удалось разрешить DefaultForm '{default_form_ref}'"))?;

    // Модуль объекта.
    let obj_module_path = base_dir.join("Ext").join("ObjectModule.bsl");
    let obj_module_text = read_text_lossy(&obj_module_path)?;

    // Записи внешнего контейнера: root, version, copyinfo и заголовок объекта.
    let mut entries: Vec<Entry> = vec![
        brace_entry(
            "root",
            Node::List(vec![
                Node::atom("2"),
                Node::atom(file_uuid.clone()),
                Node::atom(""),
            ]),
        ),
        brace_entry(
            "version",
            Node::List(vec![Node::List(vec![
                Node::atom(profile.layout.binary_version_major.to_string()),
                Node::atom(profile.layout.binary_version_minor.to_string()),
                Node::List(vec![
                    Node::atom(profile.layout.platform_version.clone()),
                    Node::atom(profile.layout.platform_version_patch.clone()),
                ]),
            ])]),
        ),
        brace_entry(
            "copyinfo",
            build_copyinfo(
                &object_id,
                &obj_name,
                &type_id,
                &forms,
                &default_form_uuid,
                is_report,
            ),
        ),
        brace_entry(
            &file_uuid,
            build_root_header(
                &file_uuid,
                &object_id,
                &obj_name,
                &obj_synonym,
                &obj_comment,
                &type_id,
                &value_id,
                &default_form_uuid,
                &forms,
                is_report,
            ),
        ),
    ];

    // Формы.
    for (fuuid, _, built) in &forms {
        entries.push(brace_entry(fuuid, built.header.clone()));
        entries.push(brace_entry(&format!("{fuuid}.0"), built.form0.clone()));
    }

    // Модуль объекта — вложенный контейнер `{object_uuid}.0` с info/text.
    let info_bytes = brace::write_file(&Node::List(vec![
        Node::atom("3"),
        Node::atom("1"),
        Node::atom("0"),
        Node::string(""),
        Node::atom("0"),
    ]));
    let text_bytes = module_text_bytes(&obj_module_text);
    let inner = container::write_module_container(&[
        Entry {
            name: "info".into(),
            data: info_bytes,
        },
        Entry {
            name: "text".into(),
            data: text_bytes,
        },
    ]);
    entries.push(Entry {
        name: format!("{object_id}.0"),
        data: inner,
    });

    // versions — по всем именам записей, включая сам versions.
    let mut names: Vec<String> = entries.iter().map(|e| e.name.clone()).collect();
    names.push("versions".into());
    names.sort();
    let mut vlist = vec![
        Node::atom("1"),
        Node::atom((names.len() + 1).to_string()),
        Node::string(""),
        Node::atom(gen_uuid()),
    ];
    for n in &names {
        vlist.push(Node::string(n.clone()));
        vlist.push(Node::atom(gen_uuid()));
    }
    entries.push(brace_entry("versions", Node::List(vlist)));

    container::write_epf(&mut entries)
}

fn resolve_form_ref(reference: &str, forms: &[(String, String, FormBuilt)]) -> Option<String> {
    let reference = reference.trim();
    if reference.is_empty() {
        return Some(ZERO_UUID.to_string());
    }
    let form_name = reference.rsplit('.').next().unwrap_or(reference);
    forms
        .iter()
        .find(|(_, name, _)| name == form_name || name.eq_ignore_ascii_case(form_name))
        .map(|(uuid, _, _)| uuid.clone())
}

// Параметры соответствуют полям заголовка внешнего объекта 1С и передаются
// явно из единственной точки вызова.
#[allow(clippy::too_many_arguments)]
fn build_root_header(
    file_uuid: &str,
    object_id: &str,
    name: &str,
    synonym: &[(String, String)],
    comment: &str,
    type_id: &str,
    value_id: &str,
    default_form_uuid: &str,
    forms: &[(String, String, FormBuilt)],
    is_report: bool,
) -> Node {
    let name_block = Node::List(vec![
        Node::atom("3"),
        Node::List(vec![
            Node::atom("1"),
            Node::atom("0"),
            Node::atom(object_id.to_string()),
        ]),
        Node::string(name.to_string()),
        form::lstr_meta(synonym),
        Node::string(comment.to_string()),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom(ZERO_UUID),
        Node::atom("0"),
    ]);
    let mut inner4 = vec![
        Node::atom("4"),
        Node::atom(type_id.to_string()),
        Node::atom(value_id.to_string()),
        Node::List(vec![Node::atom("0"), name_block]),
        Node::atom(default_form_uuid.to_string()),
    ];
    if is_report {
        for _ in 0..5 {
            inner4.push(Node::atom(ZERO_UUID));
        }
        inner4.push(Node::string(""));
        inner4.push(Node::atom(ZERO_UUID));
        inner4.push(Node::atom(ZERO_UUID));
    } else {
        inner4.push(Node::string(""));
        inner4.push(Node::atom(ZERO_UUID));
    }
    let inner4 = Node::List(inner4);
    let form_class = if is_report {
        CLASS_REPORT_FORM
    } else {
        CLASS_FORM
    };
    let mut form_group = vec![Node::atom(form_class), Node::atom(forms.len().to_string())];
    for (uuid, _, _) in forms {
        form_group.push(Node::atom(uuid.clone()));
    }
    let inner = if is_report {
        Node::List(vec![
            Node::atom("1"),
            inner4,
            Node::atom("4"),
            Node::List(vec![Node::atom(CLASS_TEMPLATE), Node::atom("0")]),
            Node::List(vec![Node::atom(CLASS_REPORT_ATTR), Node::atom("0")]),
            Node::List(form_group),
            Node::List(vec![Node::atom(CLASS_REPORT_OTHER), Node::atom("0")]),
        ])
    } else {
        Node::List(vec![
            Node::atom("1"),
            inner4,
            Node::atom("4"),
            Node::List(vec![Node::atom(CLASS_ATTR), Node::atom("0")]),
            Node::List(vec![Node::atom(CLASS_TEMPLATE), Node::atom("0")]),
            Node::List(form_group),
            Node::List(vec![Node::atom(CLASS_OTHER), Node::atom("0")]),
        ])
    };
    let root_class = if is_report {
        CLASS_EXTREPORT
    } else {
        CLASS_EXTDP
    };
    Node::List(vec![
        Node::atom("1"),
        Node::List(vec![Node::atom(file_uuid.to_string())]),
        Node::atom("1"),
        Node::List(vec![Node::atom(root_class), inner]),
    ])
}

fn build_copyinfo(
    object_id: &str,
    name: &str,
    type_id: &str,
    forms: &[(String, String, FormBuilt)],
    default_form_uuid: &str,
    is_report: bool,
) -> Node {
    let object_class = if is_report {
        CLASS_EXTREPORT
    } else {
        CLASS_EXTDP
    };
    let form_class = if is_report {
        CLASS_REPORT_FORM
    } else {
        CLASS_FORM
    };
    let mut pairs: Vec<(String, Node)> = Vec::new();
    pairs.push((
        object_id.to_string(),
        Node::List(vec![
            Node::atom(object_id.to_string()),
            Node::atom(object_id.to_string()),
            Node::atom("1"),
            Node::List(vec![
                Node::atom(object_class),
                Node::string(name.to_string()),
            ]),
        ]),
    ));
    for (uuid, fname, _) in forms {
        if uuid != default_form_uuid {
            continue;
        }
        pairs.push((
            uuid.clone(),
            Node::List(vec![
                Node::atom(uuid.clone()),
                Node::atom(uuid.clone()),
                Node::atom("1"),
                Node::List(vec![Node::atom(form_class), Node::string(fname.clone())]),
            ]),
        ));
    }
    let mut seen_refs = std::collections::HashSet::new();
    for (_, _, built) in forms {
        for mr in &built.metadata_refs {
            if seen_refs.insert(mr.uuid.clone()) {
                let mut pair = vec![
                    Node::atom(mr.uuid.clone()),
                    Node::atom(mr.uuid.clone()),
                    Node::atom(mr.kind.clone()),
                ];
                for (class_id, name) in &mr.blocks {
                    pair.push(Node::List(vec![
                        Node::atom(class_id.clone()),
                        Node::string(name.clone()),
                    ]));
                }
                pairs.push((mr.uuid.clone(), Node::List(pair)));
            }
        }
    }
    pairs.sort_by_key(|a| a.0.to_lowercase());
    let mut names = vec![Node::atom(pairs.len().to_string())];
    for (_, p) in pairs {
        names.push(p);
    }
    let mut type_pairs: Vec<(String, String, String)> =
        vec![(type_id.to_string(), object_id.to_string(), "0".to_string())];
    for (_, _, built) in forms {
        for tr in &built.type_refs {
            if !type_pairs.iter().any(|(tid, _, _)| tid == &tr.0) {
                type_pairs.push(tr.clone());
            }
        }
    }
    type_pairs.sort_by_key(|a| a.0.to_lowercase());
    let mut gen_type = vec![Node::atom(type_pairs.len().to_string())];
    for (tid, oid, flag) in type_pairs {
        gen_type.push(Node::List(vec![
            Node::atom(tid),
            Node::atom(oid),
            Node::atom(flag),
        ]));
    }
    let gen_type = Node::List(gen_type);
    let mut cols = Vec::new();
    for (_, _, built) in forms {
        for cid in &built.columns {
            cols.push(Node::List(vec![
                Node::List(vec![Node::atom(cid.clone())]),
                Node::atom(CLASS_VALUE_TABLE),
                Node::List(vec![Node::atom(cid.clone())]),
            ]));
        }
        for cid in &built.value_list_columns {
            cols.push(Node::List(vec![
                Node::List(vec![Node::atom(cid.clone())]),
                Node::atom("4772b3b4-f4a3-49c0-a1a5-8cb5961511a3"),
                Node::List(vec![Node::atom(cid.clone())]),
            ]));
        }
        for (cid, clsid) in &built.linked_columns {
            cols.push(Node::List(vec![
                Node::List(vec![Node::atom(cid.clone())]),
                Node::atom(clsid.clone()),
                Node::List(vec![Node::atom(cid.clone())]),
            ]));
        }
    }
    let cols_section = if cols.is_empty() {
        Node::List(vec![Node::atom("0")])
    } else {
        let mut v = vec![Node::atom(cols.len().to_string())];
        v.extend(cols);
        Node::List(v)
    };
    Node::List(vec![
        Node::atom("4"),
        Node::List(names),
        gen_type,
        cols_section,
        Node::List(vec![Node::atom("0"), Node::atom("0")]),
        Node::List(vec![Node::atom("0")]),
    ])
}

fn brace_entry(name: &str, node: Node) -> Entry {
    Entry {
        name: name.to_string(),
        data: brace::write_file(&node),
    }
}

fn read_xml_text(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text =
        String::from_utf8(bytes).map_err(|e| format!("{}: не UTF-8: {e}", path.display()))?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
}

fn read_text_lossy(path: &Path) -> Result<String, String> {
    match std::fs::read(path) {
        Ok(bytes) => {
            let text = String::from_utf8(bytes)
                .map_err(|e| format!("{}: не UTF-8: {e}", path.display()))?;
            Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn module_text_bytes(text: &str) -> Vec<u8> {
    let s = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n");
    let mut out = vec![0xef, 0xbb, 0xbf];
    out.extend_from_slice(s.as_bytes());
    out
}

fn gen_uuid() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0x9e37_79b9_7f4a_7c15);
    let mut x = COUNTER.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    x ^= now.rotate_left(17);
    let mut next = || {
        x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    let a = next();
    let b = next();
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&a.to_le_bytes());
    bytes[8..].copy_from_slice(&b.to_le_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::container;
    use std::collections::HashMap;

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join(name)
    }

    fn fixture_bundle() -> std::sync::Arc<CompiledBundle> {
        crate::bundle::load_process(fixture("platform-8.3.20.v8fb")).unwrap()
    }

    fn parse_brace(data: &[u8]) -> Node {
        let text = std::str::from_utf8(data).unwrap();
        brace::parse(text).unwrap()
    }

    fn assert_fixture_builds(name: &str) {
        let bundle = fixture_bundle();
        let built = build_epf_bytes(&fixture(&format!("{name}.xml")), bundle.as_ref()).unwrap();
        let ours = container::read_container(&built).unwrap();
        let golden = container::read_epf(&fixture(&format!("{name}.epf"))).unwrap();
        assert_equivalent(&ours, &golden);
    }

    #[test]
    fn builds_oracle449_nested_equivalent_to_golden() {
        assert_fixture_builds("Oracle449Nested");
    }

    #[test]
    fn builds_oracle449_types_equivalent_to_golden() {
        assert_fixture_builds("Oracle449Types");
    }

    #[test]
    fn builds_oracle449_form_equivalent_to_golden() {
        let root = fixture("Oracle449Form.xml");
        let config = fixture("cf");
        let bundle = fixture_bundle();
        let built = build_epf_bytes_with_config(&root, Some(&config), bundle.as_ref()).unwrap();
        let ours = container::read_container(&built).unwrap();
        let golden = container::read_epf(&fixture("Oracle449Form.epf")).unwrap();
        assert_equivalent(&ours, &golden);
    }

    #[test]
    fn builds_oracle449_base_form_equivalent_to_golden() {
        assert_fixture_builds("Oracle449BaseForm");
    }

    #[test]
    fn builds_oracle449_features_equivalent_to_golden() {
        let root = fixture("Oracle449Features.xml");
        let config = fixture("cf");
        let bundle = fixture_bundle();
        let built = build_epf_bytes_with_config(&root, Some(&config), bundle.as_ref()).unwrap();
        let ours = container::read_container(&built).unwrap();
        let golden = container::read_epf(&fixture("Oracle449Features.epf")).unwrap();
        assert_equivalent(&ours, &golden);
    }

    #[test]
    fn builds_oracle449_dynamic_list_equivalent_to_golden() {
        let root = fixture("Oracle449DynamicList.xml");
        let config = fixture("cf");
        let bundle = fixture_bundle();
        let built = build_epf_bytes_with_config(&root, Some(&config), bundle.as_ref()).unwrap();
        let ours = container::read_container(&built).unwrap();
        let golden = container::read_epf(&fixture("Oracle449DynamicList.epf")).unwrap();
        assert_equivalent(&ours, &golden);
    }

    #[test]
    fn builds_oracle449_form_kinds_equivalent_to_golden() {
        let root = fixture("Oracle449FormKinds.xml");
        let config = fixture("cf");
        let bundle = fixture_bundle();
        let built = build_epf_bytes_with_config(&root, Some(&config), bundle.as_ref()).unwrap();
        let ours = container::read_container(&built).unwrap();
        let golden = container::read_epf(&fixture("Oracle449FormKinds.epf")).unwrap();
        assert_equivalent(&ours, &golden);
    }

    #[test]
    fn builds_oracle449_form_kinds_reg_equivalent_to_golden() {
        let root = fixture("Oracle449FormKindsReg.xml");
        let config = fixture("cf_reg");
        let bundle = fixture_bundle();
        let built = build_epf_bytes_with_config(&root, Some(&config), bundle.as_ref()).unwrap();
        let ours = container::read_container(&built).unwrap();
        let golden = container::read_epf(&fixture("Oracle449FormKindsReg.epf")).unwrap();
        assert_equivalent(&ours, &golden);
    }

    #[test]
    fn builds_oracle449_report_equivalent_to_golden() {
        let bundle = fixture_bundle();
        let built = build_epf_bytes(&fixture("Oracle449Report.xml"), bundle.as_ref()).unwrap();
        let ours = container::read_container(&built).unwrap();
        let golden = container::read_epf(&fixture("Oracle449Report.erf")).unwrap();
        assert_equivalent(&ours, &golden);
    }

    #[test]
    fn builds_oracle449_button_param_equivalent_to_golden() {
        assert_fixture_builds("Oracle449ButtonParam");
    }

    #[test]
    fn builds_oracle449_table_extras_equivalent_to_golden() {
        assert_fixture_builds("Oracle449TableExtras");
    }

    fn minimal_form_xml(extra: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<Form xmlns="http://v8.1c.ru/8.3/xcf/logform" xmlns:app="http://v8.1c.ru/8.2/managed-application/core" xmlns:cfg="http://v8.1c.ru/8.1/data/enterprise/current-config" xmlns:dcsset="http://v8.1c.ru/8.1/data-composition-system/settings" xmlns:ent="http://v8.1c.ru/8.1/data/enterprise" xmlns:lf="http://v8.1c.ru/8.2/managed-application/logform" xmlns:style="http://v8.1c.ru/8.1/data/ui/style" xmlns:sys="http://v8.1c.ru/8.1/data/ui/fonts/system" xmlns:v8="http://v8.1c.ru/8.1/data/core" xmlns:v8ui="http://v8.1c.ru/8.1/data/ui" xmlns:web="http://v8.1c.ru/8.1/data/ui/colors/web" xmlns:win="http://v8.1c.ru/8.1/data/ui/colors/windows" xmlns:xr="http://v8.1c.ru/8.3/xcf/readable" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" version="2.13">
<AutoCommandBar name="ФормаКоманднаяПанель" id="-1"/>
<Events><Event name="OnCreateAtServer">ПриСозданииНаСервере</Event></Events>
<ChildItems/>
<Attributes>
<Attribute name="Объект" id="1"><Type><v8:Type>cfg:ExternalDataProcessorObject.ProbeAll</v8:Type></Type><MainAttribute>true</MainAttribute></Attribute>
</Attributes>
<Commands/>
{extra}
</Form>"#
        )
    }

    fn build_minimal_form(extra: &str) -> Result<String, String> {
        let desc = form::FormDescriptor {
            uuid: "55555555-5555-4555-8555-555555555555".into(),
            name: "Форма".into(),
            synonym: Vec::new(),
            comment: String::new(),
        };
        let bundle = fixture_bundle();
        let profile = bundle.resolve_default().unwrap();
        form::build_form(
            profile,
            &desc,
            "ProbeAll",
            "33333333-3333-4333-8333-333333333333",
            &minimal_form_xml(extra),
            "",
            None,
            false,
            "11111111-1111-4111-8111-111111111111",
        )
        .map(|_| String::new())
    }

    #[test]
    fn rejects_form_level_structural_props_rejected_by_platform() {
        for tag in [
            r#"<ContextMenu name="ФормаКонтекстноеМеню" id="2001"/>"#,
            r#"<ExtendedTooltip name="ФормаРасширеннаяПодсказка" id="2002"/>"#,
            r#"<SearchStringAddition name="ФормаПоиск" id="2003"/>"#,
            r#"<SearchControlAddition name="ФормаПоискУправление" id="2004"/>"#,
            r#"<ViewStatusAddition name="ФормаСостояние" id="2005"/>"#,
        ] {
            let err = build_minimal_form(tag).unwrap_err();
            assert!(
                err.contains("не поддерживается платформой 1С"),
                "неожиданная ошибка для {tag}: {err}"
            );
        }
    }

    #[test]
    fn rejects_metadata_standard_commands_rejected_by_platform() {
        let ci = r#"<CommandInterface><NavigationPanel><Item><Command>Catalog.Бригады.StandardCommand.OpenByValue</Command><Type>Auto</Type></Item></NavigationPanel></CommandInterface>"#;
        let err = build_minimal_form(ci).unwrap_err();
        assert!(
            err.contains("StandardCommand метаданных")
                && err.contains("не поддерживается платформой"),
            "неожиданная ошибка CommandInterface: {err}"
        );
        let form = minimal_form_xml("").replace(
            "<ChildItems/>",
            r#"<ChildItems><Button name="B1" id="101"><CommandName>Catalog.Бригады.StandardCommand.OpenByValue</CommandName></Button></ChildItems>"#,
        );
        let desc = form::FormDescriptor {
            uuid: "55555555-5555-4555-8555-555555555555".into(),
            name: "Форма".into(),
            synonym: Vec::new(),
            comment: String::new(),
        };
        let bundle = fixture_bundle();
        let profile = bundle.resolve_default().unwrap();
        let err = form::build_form(
            profile,
            &desc,
            "ProbeAll",
            "33333333-3333-4333-8333-333333333333",
            &form,
            "",
            None,
            false,
            "11111111-1111-4111-8111-111111111111",
        )
        .err()
        .expect("должна быть ошибка CommandName");
        assert!(
            err.contains("StandardCommand метаданных")
                && err.contains("не поддерживается платформой"),
            "неожиданная ошибка Button.CommandName: {err}"
        );
    }

    #[test]
    fn rejects_unsupported_or_mismatched_profile_layout_on_build() {
        let bundle = fixture_bundle();
        let profile = bundle.resolve_default().unwrap();
        for (format, form_format, form_layout, expected) in [
            ("4/50", 4u32, 50u32, "4/50"),
            ("5/49", 5, 49, "5/49"),
            ("4/49", 4, 50, "рассогласование"),
        ] {
            let mut bad = profile.clone();
            bad.format = format.into();
            bad.layout.form_format = form_format;
            bad.layout.form_layout = form_layout;
            let err = build_epf_bytes(&fixture("Oracle449Nested.xml"), &bad).unwrap_err();
            assert!(err.contains(expected), "format={format}: {err}");
        }

        // Неподдерживаемый (5/*) формат не должен попасть в form0.
        let mut bad = profile.clone();
        bad.format = "5/49".into();
        bad.layout.form_format = 5;
        let err = build_epf_bytes(&fixture("Oracle449Form.xml"), &bad).unwrap_err();
        assert!(err.contains("5/49"), "{err}");

        // Версия контейнера и patch ограничены поддерживаемым профилем 8.3.20/4/49.
        let mut bad = profile.clone();
        bad.layout.binary_version_major = 999;
        let err = build_epf_bytes(&fixture("Oracle449Nested.xml"), &bad).unwrap_err();
        assert!(err.contains("версия контейнера"), "{err}");
        let mut bad = profile.clone();
        bad.layout.platform_version_patch = "1".into();
        let err = build_epf_bytes(&fixture("Oracle449Nested.xml"), &bad).unwrap_err();
        assert!(err.contains("platform_version_patch"), "{err}");
        let bad = profile.clone();
        assert!(bad.validate().is_ok());
        let built = build_epf_bytes(&fixture("Oracle449Nested.xml"), &bad).unwrap();
        assert!(!built.is_empty());
    }

    fn assert_equivalent(ours: &[container::Entry], golden: &[container::Entry]) {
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
                assert_eq!(gn.as_list().unwrap().len(), on.as_list().unwrap().len());
                let gl = gn.as_list().unwrap();
                let ol = on.as_list().unwrap();
                for (a, b) in gl.iter().zip(ol) {
                    if matches!(a, Node::Str(_)) {
                        assert_eq!(a, b, "versions: строковые имена должны совпадать");
                    }
                }
            } else if g.data.starts_with(&[0xff, 0xff, 0xff, 0x7f]) {
                // Вложенный контейнер модуля: сравнить info/text, не сравнивая
                // временные метки в описаниях файлов.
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
}
