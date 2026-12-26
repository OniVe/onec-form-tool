//! Сборка EPF из исходников Designer XML (`src/epf/<Имя>.xml` + каталог `<Имя>/`).

use crate::brace::{self, Node};
use crate::bundle::{CompiledBundle, PlatformProfile};
use crate::container::{self, Entry};
use crate::form::{self, FormBuilt, FormDescriptor, FormType, UsePurpose};
use crate::xml::{self, XNode};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const CLASS_TS: &str = "2bcef0d1-0981-11d6-b9b8-0050bae0a95d";
const CLASS_TS_ATTR: &str = "5d24a9d1-098e-11d6-b9b8-0050bae0a95d";
const CLASS_TEMPLATE: &str = "3daea016-69b7-4ed4-9453-127911372fe6";
const CLASS_FORM: &str = "d5b0e5ed-256d-401c-9c36-f630cafd8a62";
const CLASS_ATTR: &str = "ec6bb5e5-b7a8-4d75-bec9-658107a699cf";
const CLASS_EXTDP: &str = "c3831ec8-d8d5-4f93-8a22-f9bfae07327f";
const CLASS_EXTREPORT: &str = "e41aff26-25cf-4bb6-b6c1-3f478a75f374";
const CLASS_REPORT_FORM: &str = "a3b368c0-29e2-11d6-a3c7-0050bae0a776";
const CLASS_REPORT_ATTR: &str = "7e7123e0-29e2-11d6-a3c7-0050bae0a776";
const CLASS_REPORT_TS: &str = "b077d780-29e2-11d6-a3c7-0050bae0a776";
const CLASS_REPORT_TS_ATTR: &str = "c339c860-29e2-11d6-a3c7-0050bae0a776";
const CLASS_VALUE_TABLE: &str = "acf6192e-81ca-46ef-93a6-5a6968b78663";
const ZERO_UUID: &str = "00000000-0000-0000-0000-000000000000";
const DESIGN_TIME_REF_UUID: &str = "5c14e26f-099b-4d37-84a6-b433d87400da";

const TYPE_CLSID_STRING: &str = "9b6abf8b-0173-48e5-b0a0-83b21fcf63c5";
const TYPE_CLSID_BOOLEAN: &str = "5d4125ad-f6e7-4313-be32-f71d0ab60915";
const TYPE_CLSID_DECIMAL: &str = "b0be78f2-0ee6-4d31-a3bb-77dd32ba5bec";
const TYPE_CLSID_DATETIME: &str = "aae38c48-a877-411c-a6d3-fbaa1f83c4bd";

enum FormPayload {
    Managed(Node),
    Ordinary(Vec<u8>),
}

struct FormDef {
    uuid: String,
    name: String,
    header: Node,
    payload: FormPayload,
    columns: Vec<String>,
    value_list_columns: Vec<String>,
    linked_columns: Vec<(String, String)>,
    metadata_refs: Vec<form::MetadataRef>,
    type_refs: Vec<(String, String, String)>,
}

impl FormDef {
    fn from_built(uuid: String, name: String, built: FormBuilt) -> Self {
        let FormBuilt {
            header,
            form0,
            columns,
            value_list_columns,
            linked_columns,
            metadata_refs,
            type_refs,
        } = built;
        Self {
            uuid,
            name,
            header,
            payload: FormPayload::Managed(form0),
            columns,
            value_list_columns,
            linked_columns,
            metadata_refs,
            type_refs,
        }
    }
}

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

/// Проверяет, что имя из XML является одиночным компонентом пути:
/// непустое, не `.`/`..`, без разделителей пути, диска, управляющих символов
/// и не абсолютный путь.
fn validate_path_name(name: &str, what: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err(format!("{what}: пустое имя"));
    }
    if name == "." || name == ".." {
        return Err(format!("{what}: недопустимое имя '{name}'"));
    }
    if name
        .chars()
        .any(|c| c == '/' || c == '\\' || c == ':' || c.is_control())
    {
        return Err(format!(
            "{what}: имя '{name}' содержит недопустимые символы (разделитель пути/диск/управляющий символ)"
        ));
    }
    if Path::new(name).is_absolute() {
        return Err(format!("{what}: абсолютный путь '{name}' недопустим"));
    }
    Ok(())
}

/// Собирает путь из проверенных компонентов и убеждается, что итог остаётся
/// внутри `root` (fail-closed до чтения файла).
fn checked_join(root: &Path, components: &[&str], what: &str) -> Result<PathBuf, String> {
    let mut path = root.to_path_buf();
    for component in components {
        validate_path_name(component, what)?;
        path.push(component);
    }
    if !path.starts_with(root) {
        return Err(format!(
            "{what}: путь '{}' выходит за пределы '{}' (fail-closed)",
            path.display(),
            root.display()
        ));
    }
    Ok(path)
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
    let kind_name = if is_report {
        "ExternalReport"
    } else {
        "ExternalDataProcessor"
    };
    let mut object_gens = info
        .children
        .iter()
        .filter(|c| c.local == "GeneratedType" && c.attr("category") == Some("Object"));
    let first_gen = object_gens.next();
    if object_gens.next().is_some() {
        return Err("InternalInfo: дублирующийся GeneratedType category=Object".into());
    }
    // Отсутствие Object GeneratedType платформа принимает и генерирует
    // случайные TypeId/ValueId; у нас они тоже случайные (gen_uuid).
    let (type_id, value_id) = match first_gen {
        Some(gen_node) => (
            gen_node
                .child("TypeId")
                .ok_or("нет GeneratedType.TypeId")?
                .deep_text_trim()
                .to_string(),
            gen_node
                .child("ValueId")
                .ok_or("нет GeneratedType.ValueId")?
                .deep_text_trim()
                .to_string(),
        ),
        None => (gen_uuid(), gen_uuid()),
    };

    let mut seen_containers = std::collections::HashSet::new();
    for c in &obj.children {
        if !matches!(
            c.local.as_str(),
            "InternalInfo" | "Properties" | "ChildObjects"
        ) {
            return Err(format!("{kind_name}: элемент <{}> не поддержан", c.local));
        }
        if !seen_containers.insert(c.local.clone()) {
            return Err(format!(
                "{kind_name}: контейнер <{}> указан дважды (fail-closed)",
                c.local
            ));
        }
    }
    let props = obj.child("Properties").ok_or("нет Properties")?;
    let mut obj_name = String::new();
    let mut obj_synonym = Vec::new();
    let mut obj_comment = String::new();
    let mut default_form_ref = String::new();
    let mut aux_form_ref = String::new();
    let mut dcs_ref = String::new();
    let mut seen_root_props = std::collections::HashSet::new();
    for c in &props.children {
        if !seen_root_props.insert(c.local.clone()) {
            return Err(format!("Properties.{}: свойство указано дважды", c.local));
        }
        match c.local.as_str() {
            "Name" => obj_name = c.deep_text_trim(),
            "Synonym" => obj_synonym = form::parse_lstr(Some(c)),
            "Comment" => obj_comment = c.deep_text_trim(),
            "DefaultForm" => default_form_ref = c.deep_text_trim(),
            "AuxiliaryForm" => aux_form_ref = c.deep_text_trim(),
            "MainDataCompositionSchema" => dcs_ref = c.deep_text_trim(),
            "DefaultSettingsForm"
            | "AuxiliarySettingsForm"
            | "DefaultVariantForm"
            | "VariantsStorage"
            | "SettingsStorage" => {
                if !is_report || !c.deep_text_trim().is_empty() {
                    return Err(format!(
                        "Properties.{}: непустое значение не поддержано (проверено только пустое у ExternalReport)",
                        c.local
                    ));
                }
            }
            tag @ ("IncludeHelpInContents"
            | "ExtendedPresentation"
            | "Explanation"
            | "UsePurposes"
            | "UseStandardCommands") => {
                return Err(format!(
                    "Properties.{tag}: свойство не входит в состав объекта метаданных {kind_name} (отвергается платформой 1С)"
                ));
            }
            other => {
                return Err(format!(
                    "Properties.{other}: свойство не поддержано (fail-closed)"
                ));
            }
        }
    }
    if obj_name.is_empty() {
        return Err("нет Properties.Name".into());
    }
    let mut form_names = Vec::new();
    let mut raw_attrs = Vec::new();
    let mut raw_ts = Vec::new();
    let mut template_names = Vec::new();
    if let Some(children) = obj.child("ChildObjects") {
        for c in &children.children {
            match c.local.as_str() {
                "Form" => form_names.push(c.deep_text_trim().to_string()),
                "Attribute" => raw_attrs.push(c.clone()),
                "TabularSection" => raw_ts.push(c.clone()),
                "Template" => template_names.push(c.deep_text_trim().to_string()),
                "Command" | "StandardCommand" => {
                    return Err(format!(
                        "ChildObjects: объект метаданных {} не был загружен, поскольку не является подчинённым для объекта {kind_name}",
                        c.local
                    ));
                }
                other => {
                    return Err(format!(
                        "ChildObjects: тип '{other}' не поддержан (fail-closed)"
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
    let mut forms: Vec<FormDef> = Vec::new();
    for fname in &form_names {
        validate_path_name(fname, "ChildObjects.Form")?;
        let desc_file = format!("{fname}.xml");
        let desc_path = checked_join(
            &base_dir,
            &["Forms", &desc_file],
            &format!("ChildObjects.Form '{fname}'"),
        )?;
        let desc_text = read_xml_text(&desc_path)?;
        let desc_doc = xml::parse(&desc_text)?;
        if desc_doc.local != "MetaDataObject" {
            return Err(format!("{}: ожидался MetaDataObject", desc_path.display()));
        }
        crate::bundle::validate_source_xml_version(
            desc_doc.attr("version"),
            profile,
            &desc_path.display().to_string(),
        )?;
        let fnode = desc_doc
            .child("Form")
            .ok_or_else(|| format!("{}: нет Form", desc_path.display()))?;
        let mut seen_form_props = false;
        for c in &fnode.children {
            if c.local != "Properties" {
                return Err(format!(
                    "{}: Form: элемент <{}> не поддержан",
                    desc_path.display(),
                    c.local
                ));
            }
            if seen_form_props {
                return Err(format!(
                    "{}: Form: контейнер <Properties> указан дважды (fail-closed)",
                    desc_path.display()
                ));
            }
            seen_form_props = true;
        }
        let fuuid = fnode.attr("uuid").ok_or("Form: нет uuid")?.to_string();
        let fprops = fnode.child("Properties").ok_or("Form: нет Properties")?;
        let mut fname_xml = String::new();
        let mut synonym = Vec::new();
        let mut comment = String::new();
        let mut form_type: Option<FormType> = None;
        let mut include_help = false;
        let mut use_purposes = Vec::new();
        let mut extended_presentation = Vec::new();
        let mut seen_fprops = std::collections::HashSet::new();
        for c in &fprops.children {
            if !seen_fprops.insert(c.local.clone()) {
                return Err(format!(
                    "{}: Form.Properties.{} указано дважды",
                    desc_path.display(),
                    c.local
                ));
            }
            match c.local.as_str() {
                "Name" => fname_xml = c.deep_text_trim(),
                "Synonym" => synonym = form::parse_lstr(Some(c)),
                "Comment" => comment = c.deep_text_trim(),
                "FormType" => {
                    let v = c.deep_text_trim();
                    form_type = Some(match v.as_str() {
                        "Managed" => FormType::Managed,
                        "Ordinary" => FormType::Ordinary,
                        other => {
                            return Err(format!(
                                "{}: форма {fname}: FormType '{other}' не поддержан (поддержаны Managed и Ordinary)",
                                desc_path.display()
                            ));
                        }
                    });
                }
                "IncludeHelpInContents" => {
                    include_help = parse_bool_strict(
                        c,
                        &format!("{}: IncludeHelpInContents", desc_path.display()),
                    )?;
                }
                "UsePurposes" => {
                    use_purposes =
                        parse_use_purposes(c, &format!("{}: UsePurposes", desc_path.display()))?;
                }
                "ExtendedPresentation" => {
                    extended_presentation = form::parse_lstr_strict(
                        c,
                        &format!("{}: ExtendedPresentation", desc_path.display()),
                    )?;
                }
                other => {
                    return Err(format!(
                        "{}: Form.Properties.{other} не поддержано (fail-closed)",
                        desc_path.display()
                    ));
                }
            }
        }
        if fname_xml.is_empty() {
            return Err(format!("{}: Form: нет Name", desc_path.display()));
        }
        if fname_xml != *fname {
            return Err(format!(
                "{}: Name '{fname_xml}' не совпадает с именем файла/ChildObjects '{fname}'",
                desc_path.display()
            ));
        }
        let form_type = form_type.ok_or_else(|| {
            format!(
                "{}: форма {fname}: нет FormType (поддержаны Managed и Ordinary)",
                desc_path.display()
            )
        })?;
        let desc = FormDescriptor {
            uuid: fuuid.clone(),
            name: fname.clone(),
            synonym,
            comment,
            form_type,
            include_help_in_contents: include_help,
            use_purposes,
            extended_presentation,
        };
        match form_type {
            FormType::Managed => {
                let layout_path = checked_join(
                    &base_dir,
                    &["Forms", fname, "Ext", "Form.xml"],
                    &format!("форма '{fname}'"),
                )?;
                let layout = read_xml_text(&layout_path)?;
                let module_path = checked_join(
                    &base_dir,
                    &["Forms", fname, "Ext", "Form", "Module.bsl"],
                    &format!("форма '{fname}'"),
                )?;
                let module = read_text_lossy(&module_path)?;
                let built = form::build_form(
                    profile, &desc, &obj_name, &type_id, &layout, &module, config_dir, is_report,
                    &file_uuid,
                )?;
                forms.push(FormDef::from_built(fuuid.clone(), fname.clone(), built));
            }
            FormType::Ordinary => {
                let ext_dir = checked_join(
                    &base_dir,
                    &["Forms", fname, "Ext"],
                    &format!("форма '{fname}'"),
                )?;
                let layout_xml = ext_dir.join("Form.xml");
                if layout_xml.exists() {
                    return Err(format!(
                        "{}: обычная форма: Ext/Form.xml не поддержан (раскладка обычной формы хранится в Ext/Form.bin)",
                        layout_xml.display()
                    ));
                }
                let module_bsl = ext_dir.join("Form").join("Module.bsl");
                if module_bsl.exists() {
                    return Err(format!(
                        "{}: обычная форма: Ext/Form/Module.bsl не поддержан (модуль обычной формы хранится внутри Ext/Form.bin)",
                        module_bsl.display()
                    ));
                }
                let bin_path = ext_dir.join("Form.bin");
                let bin_bytes = std::fs::read(&bin_path).map_err(|e| {
                    format!(
                        "{}: обычная форма: не удалось прочитать Form.bin: {e}",
                        bin_path.display()
                    )
                })?;
                validate_ordinary_form_bin(&bin_path, &bin_bytes)?;
                let header = form::build_form_descriptor_header(profile, &desc)?;
                forms.push(FormDef {
                    uuid: fuuid.clone(),
                    name: fname.clone(),
                    header,
                    payload: FormPayload::Ordinary(bin_bytes),
                    columns: Vec::new(),
                    value_list_columns: Vec::new(),
                    linked_columns: Vec::new(),
                    metadata_refs: Vec::new(),
                    type_refs: Vec::new(),
                });
            }
        }
    }

    let mut meta_ctx = MetaCtx {
        config_dir,
        forms: &forms,
        obj_name: &obj_name,
        is_report,
        metadata_refs: Vec::new(),
        type_refs: Vec::new(),
    };
    let mut attributes = Vec::new();
    for a in &raw_attrs {
        attributes.push(parse_attribute(a, &mut meta_ctx)?);
    }
    let mut tabular_sections = Vec::new();
    for t in &raw_ts {
        tabular_sections.push(parse_tabular_section(t, &mut meta_ctx)?);
    }
    let mut templates = Vec::new();
    for tname in &template_names {
        templates.push(parse_template(tname, &base_dir, profile)?);
    }

    let default_form_uuid =
        resolve_form_ref(&default_form_ref, &forms, Some((kind_name, &obj_name)))
            .ok_or_else(|| format!("не удалось разрешить DefaultForm '{default_form_ref}'"))?;
    let aux_form_uuid = if aux_form_ref.is_empty() {
        ZERO_UUID.to_string()
    } else {
        resolve_form_ref(&aux_form_ref, &forms, Some((kind_name, &obj_name)))
            .ok_or_else(|| format!("не удалось разрешить AuxiliaryForm '{aux_form_ref}'"))?
    };
    let dcs_template: Option<&TemplateDef> = if dcs_ref.is_empty() {
        None
    } else {
        if !is_report {
            return Err(
                "MainDataCompositionSchema: свойство поддерживается только для ExternalReport"
                    .into(),
            );
        }
        let parts: Vec<&str> = dcs_ref.split('.').collect();
        if parts.len() != 4
            || parts[0] != "ExternalReport"
            || parts[1] != obj_name
            || parts[2] != "Template"
        {
            return Err(format!(
                "ExternalReport.MainDataCompositionSchema: ожидалась ссылка ExternalReport.<Имя>.Template.<Макет> на Template вида DataCompositionSchema; вариант Ext/MainDataCompositionSchema.xml не поддержан (получено '{dcs_ref}')"
            ));
        }
        let tpl = templates
            .iter()
            .find(|t| t.name == parts[3])
            .ok_or_else(|| {
                format!(
                    "ExternalReport.MainDataCompositionSchema: макет '{}' не найден среди ChildObjects.Template",
                    parts[3]
                )
            })?;
        if tpl.kind != TemplateKind::DataCompositionSchema {
            return Err(format!(
                "ExternalReport.MainDataCompositionSchema: макет '{}' имеет тип {:?}, ожидался DataCompositionSchema",
                tpl.name, tpl.kind
            ));
        }
        Some(tpl)
    };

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
                &default_form_uuid,
                &aux_form_uuid,
                &forms,
                is_report,
                dcs_template,
                &templates,
                &meta_ctx,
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
                &aux_form_uuid,
                dcs_template,
                &forms,
                &attributes,
                &tabular_sections,
                &templates,
                is_report,
                profile,
            ),
        ),
    ];

    // Формы.
    for f in &forms {
        entries.push(brace_entry(&f.uuid, f.header.clone()));
        match &f.payload {
            FormPayload::Managed(form0) => {
                entries.push(brace_entry(&format!("{}.0", f.uuid), form0.clone()));
            }
            FormPayload::Ordinary(bytes) => entries.push(Entry {
                name: format!("{}.0", f.uuid),
                data: bytes.clone(),
            }),
        }
    }

    // Макеты: <uuid> (заголовок) + <uuid>.0 (содержимое).
    for tpl in &templates {
        entries.push(brace_entry(&tpl.uuid, template_header_node(tpl)));
        entries.push(Entry {
            name: format!("{}.0", tpl.uuid),
            data: tpl.payload.clone(),
        });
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

fn parse_bool_strict(node: &XNode, what: &str) -> Result<bool, String> {
    if !node.children.is_empty() {
        return Err(format!("{what}: вложенные элементы не поддержаны"));
    }
    if !node.attrs.is_empty() {
        return Err(format!("{what}: атрибуты не поддержаны"));
    }
    match node.deep_text_trim().as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(format!(
            "{what}: значение '{other}' не булево (ожидалось true/false)"
        )),
    }
}

fn parse_use_purposes(node: &XNode, what: &str) -> Result<Vec<UsePurpose>, String> {
    if !node.attrs.is_empty() {
        return Err(format!("{what}: атрибуты не поддержаны"));
    }
    if !node.text.trim().is_empty() {
        return Err(format!("{what}: неожиданный текст вне v8:Value"));
    }
    let mut out = Vec::new();
    for c in &node.children {
        if c.local != "Value" {
            return Err(format!(
                "{what}: элемент <{}> не поддержан (ожидался v8:Value)",
                c.local
            ));
        }
        if !c.children.is_empty() {
            return Err(format!(
                "{what}: v8:Value: вложенные элементы не поддержаны"
            ));
        }
        let mut has_type = false;
        for a in &c.attrs {
            if a.ns == xml::NS_XSI && a.local == "type" {
                has_type = true;
                if a.value != "app:ApplicationUsePurpose" {
                    return Err(format!(
                        "{what}: xsi:type '{}' не поддержан (ожидался app:ApplicationUsePurpose)",
                        a.value
                    ));
                }
            } else {
                return Err(format!(
                    "{what}: атрибут '{}' у v8:Value не поддержан",
                    a.local
                ));
            }
        }
        if !has_type {
            return Err(format!(
                "{what}: у v8:Value нет xsi:type=\"app:ApplicationUsePurpose\""
            ));
        }
        let value = c.deep_text_trim();
        let purpose = match value.as_str() {
            "PlatformApplication" => UsePurpose::PlatformApplication,
            "MobilePlatformApplication" => UsePurpose::MobilePlatformApplication,
            other => {
                return Err(format!(
                    "{what}: значение ApplicationUsePurpose '{other}' не поддержано (PlatformApplication/MobilePlatformApplication)"
                ));
            }
        };
        out.push(purpose);
    }
    Ok(out)
}

fn validate_ordinary_form_bin(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() {
        return Err(format!(
            "{}: обычная форма: пустой Form.bin",
            path.display()
        ));
    }
    let entries = container::read_raw_container(bytes)
        .map_err(|e| format!("{}: обычная форма: битый Form.bin: {e}", path.display()))?;
    if entries.len() != 2 || entries[0].name != "form" || entries[1].name != "module" {
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        return Err(format!(
            "{}: обычная форма: Form.bin должен быть вложенным контейнером [form,module], получено [{}]",
            path.display(),
            names.join(",")
        ));
    }
    let form_text = std::str::from_utf8(&entries[0].data).map_err(|e| {
        format!(
            "{}: обычная форма: Form.bin/form не UTF-8: {e}",
            path.display()
        )
    })?;
    let body = form_text.strip_prefix('\u{feff}').unwrap_or(form_text);
    if !body.trim_start().starts_with('{') {
        return Err(format!(
            "{}: обычная форма: Form.bin/form не является скобочным документом",
            path.display()
        ));
    }
    std::str::from_utf8(&entries[1].data).map_err(|e| {
        format!(
            "{}: обычная форма: Form.bin/module не UTF-8: {e}",
            path.display()
        )
    })?;
    Ok(())
}

fn resolve_form_ref(
    reference: &str,
    forms: &[FormDef],
    expected: Option<(&str, &str)>,
) -> Option<String> {
    let reference = reference.trim();
    if reference.is_empty() {
        return Some(ZERO_UUID.to_string());
    }
    let parts: Vec<&str> = reference.split('.').collect();
    if parts.len() != 4 || parts[2] != "Form" {
        return None;
    }
    if !matches!(parts[0], "ExternalDataProcessor" | "ExternalReport") {
        return None;
    }
    if let Some((kind, obj_name)) = expected
        && (parts[0] != kind || parts[1] != obj_name)
    {
        return None;
    }
    if parts[1].is_empty() || parts[3].is_empty() {
        return None;
    }
    forms
        .iter()
        .find(|f| f.name == parts[3])
        .map(|f| f.uuid.clone())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TemplateKind {
    SpreadsheetDocument,
    BinaryData,
    HtmlDocument,
    TextDocument,
    DataCompositionSchema,
    DataCompositionAppearanceTemplate,
    AddIn,
}

impl TemplateKind {
    fn code(self) -> &'static str {
        match self {
            TemplateKind::SpreadsheetDocument => "0",
            TemplateKind::BinaryData => "1",
            TemplateKind::HtmlDocument => "3",
            TemplateKind::TextDocument => "4",
            TemplateKind::DataCompositionSchema => "6",
            TemplateKind::DataCompositionAppearanceTemplate => "7",
            TemplateKind::AddIn => "9",
        }
    }
}

struct AttributeDef {
    uuid: String,
    name: String,
    synonym: Vec<(String, String)>,
    comment: String,
    type_node: Node,
    password_mode: bool,
    format: Vec<(String, String)>,
    tooltip: Vec<(String, String)>,
    mark_negatives: bool,
    mask: String,
    multiline: bool,
    min_value: Node,
    max_value: Node,
    choice_folders_and_items: String,
    choice_form: String,
    quick_choice: String,
    fill_checking: String,
    choice_parameters: Node,
    extended_edit: bool,
    edit_format: Vec<(String, String)>,
    create_on_input: String,
    choice_history_on_input: String,
}

struct TabularSectionDef {
    uuid: String,
    name: String,
    synonym: Vec<(String, String)>,
    comment: String,
    tooltip: Vec<(String, String)>,
    fill_checking: String,
    type_id: String,
    value_id: String,
    row_type_id: String,
    row_value_id: String,
    attributes: Vec<AttributeDef>,
}

struct TemplateDef {
    uuid: String,
    name: String,
    synonym: Vec<(String, String)>,
    comment: String,
    kind: TemplateKind,
    payload: Vec<u8>,
}

fn meta_name_block(uuid: &str, name: &str, synonym: &[(String, String)], comment: &str) -> Node {
    Node::List(vec![
        Node::atom("3"),
        Node::List(vec![Node::atom("1"), Node::atom("0"), Node::atom(uuid)]),
        Node::string(name),
        form::lstr_meta(synonym),
        Node::string(comment),
        Node::atom("0"),
        Node::atom("0"),
        Node::atom(ZERO_UUID),
        Node::atom("0"),
    ])
}

struct MetaCtx<'a> {
    config_dir: Option<&'a Path>,
    forms: &'a [FormDef],
    obj_name: &'a str,
    is_report: bool,
    metadata_refs: Vec<form::MetadataRef>,
    type_refs: Vec<(String, String, String)>,
}

impl MetaCtx<'_> {
    fn add_metadata_ref(&mut self, uuid: String, kind: &str, blocks: Vec<(String, String)>) {
        if !self.metadata_refs.iter().any(|r| r.uuid == uuid) {
            self.metadata_refs.push(form::MetadataRef {
                uuid,
                kind: kind.to_string(),
                blocks,
            });
        }
    }

    fn add_type_ref(&mut self, type_id: String, object_id: String, flag: String) {
        if !self.type_refs.iter().any(|(tid, _, _)| tid == &type_id) {
            self.type_refs.push((type_id, object_id, flag));
        }
    }

    fn resolve_ref_type(&mut self, type_name: &str, what: &str) -> Result<String, String> {
        let (prefix, name) = type_name
            .split_once('.')
            .ok_or_else(|| format!("{what}: некорректное имя ссылочного типа '{type_name}'"))?;
        let (kind, folder, class_id) = match prefix {
            "CatalogRef" => (
                "Catalog",
                "Catalogs",
                "cf4abea6-37b2-11d4-940f-008048da11f9",
            ),
            "DocumentRef" => (
                "Document",
                "Documents",
                "061d872a-5787-460e-95ac-ed74ea3a3e84",
            ),
            "EnumRef" => ("Enum", "Enums", "f6a80749-5ad7-400b-8519-39dc5dff2542"),
            _ => {
                return Err(format!(
                    "{what}: ссылочный тип '{type_name}' не поддержан (поддержаны CatalogRef/DocumentRef/EnumRef)"
                ));
            }
        };
        let root = self.config_dir.ok_or_else(|| {
            format!(
                "{what}: для ссылочного типа '{type_name}' нужен каталог конфигурации (--config src/cf)"
            )
        })?;
        validate_path_name(name, &format!("{what}: имя ссылочного типа '{type_name}'"))?;
        let type_file = format!("{name}.xml");
        let path = checked_join(
            root,
            &[folder, &type_file],
            &format!("{what}: ссылочный тип '{type_name}'"),
        )?;
        let text = read_xml_text(&path)?;
        let doc = xml::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let obj = doc
            .children
            .iter()
            .find(|c| c.attr("uuid").is_some())
            .ok_or_else(|| format!("{}: нет корневого объекта", path.display()))?;
        let object_uuid = obj.attr("uuid").unwrap_or_default().to_string();
        let internal = obj
            .child("InternalInfo")
            .ok_or_else(|| format!("{}: нет InternalInfo", path.display()))?;
        let mut found: Option<(String, usize)> = None;
        for (rank, gt) in internal
            .children
            .iter()
            .filter(|c| c.local == "GeneratedType")
            .enumerate()
        {
            if gt.attr("name") == Some(type_name) {
                if found.is_some() {
                    return Err(format!(
                        "{}: дублирующийся GeneratedType '{type_name}' (fail-closed)",
                        path.display()
                    ));
                }
                if gt.attr("category") != Some("Ref") {
                    return Err(format!(
                        "{}: GeneratedType '{type_name}' имеет category '{}', ожидался Ref",
                        path.display(),
                        gt.attr("category").unwrap_or("")
                    ));
                }
                let type_id = gt
                    .child("TypeId")
                    .map(|n| n.deep_text_trim())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| format!("{}: нет TypeId для '{type_name}'", path.display()))?;
                found = Some((type_id, rank));
            }
        }
        let (type_id, rank) = found.ok_or_else(|| {
            format!(
                "{}: GeneratedType '{type_name}' (category=Ref) не найден",
                path.display()
            )
        })?;
        let _ = kind;
        self.add_metadata_ref(
            object_uuid.clone(),
            "1",
            vec![(class_id.to_string(), name.to_string())],
        );
        self.add_type_ref(type_id.clone(), object_uuid, rank.to_string());
        Ok(type_id)
    }

    fn resolve_choice_form(&mut self, reference: &str, what: &str) -> Result<String, String> {
        let reference = reference.trim();
        if reference.is_empty() {
            return Ok(ZERO_UUID.to_string());
        }
        if reference.starts_with("ExternalDataProcessor.")
            || reference.starts_with("ExternalReport.")
        {
            let kind = if self.is_report {
                "ExternalReport"
            } else {
                "ExternalDataProcessor"
            };
            return resolve_form_ref(reference, self.forms, Some((kind, self.obj_name)))
                .ok_or_else(|| {
                    format!("{what}: форма '{reference}' не найдена среди ChildObjects.Form")
                });
        }
        let parts: Vec<&str> = reference.split('.').collect();
        if parts.len() != 4 || parts[2] != "Form" {
            return Err(format!(
                "{what}: ссылка ChoiceForm '{reference}' не поддержана (ожидалось ExternalDataProcessor.<Имя>.Form.<Форма> или <Вид>.<Имя>.Form.<Форма>)"
            ));
        }
        let (kind, name, form) = (parts[0], parts[1], parts[3]);
        let folder = form::metadata_folder(kind).ok_or_else(|| {
            format!("{what}: ссылка ChoiceForm '{reference}': вид '{kind}' не поддержан")
        })?;
        let owner_class = form::metadata_class_id(kind).ok_or_else(|| {
            format!("{what}: ссылка ChoiceForm '{reference}': вид '{kind}' не поддержан")
        })?;
        let form_class = form::metadata_form_class_id(kind).ok_or_else(|| {
            format!("{what}: ссылка ChoiceForm '{reference}': вид '{kind}' не имеет форм")
        })?;
        let root = self.config_dir.ok_or_else(|| {
            format!(
                "{what}: для ссылки ChoiceForm '{reference}' нужен каталог конфигурации (--config src/cf)"
            )
        })?;
        validate_path_name(name, &format!("{what}: ссылка ChoiceForm '{reference}'"))?;
        validate_path_name(form, &format!("{what}: ссылка ChoiceForm '{reference}'"))?;
        let form_file = format!("{form}.xml");
        let path = checked_join(
            root,
            &[folder, name, "Forms", &form_file],
            &format!("{what}: ссылка ChoiceForm '{reference}'"),
        )?;
        let text = read_xml_text(&path)?;
        let doc = xml::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let form_uuid = doc
            .children
            .iter()
            .find_map(|c| c.attr("uuid"))
            .map(str::to_string)
            .ok_or_else(|| format!("{}: нет uuid формы", path.display()))?;
        self.add_metadata_ref(
            form_uuid.clone(),
            "2",
            vec![
                (owner_class.to_string(), name.to_string()),
                (form_class.to_string(), form.to_string()),
            ],
        );
        Ok(form_uuid)
    }

    fn resolve_design_time_ref(&mut self, value: &str, what: &str) -> Result<Node, String> {
        let parts: Vec<&str> = value.trim().split('.').collect();
        if parts.len() != 3 || parts[2] != "EmptyRef" {
            return Err(format!(
                "{what}: DesignTimeRef '{value}' не поддержан (поддержаны Catalog/Document/Enum .<Имя>.EmptyRef)"
            ));
        }
        let type_name = match parts[0] {
            "Catalog" => format!("CatalogRef.{}", parts[1]),
            "Document" => format!("DocumentRef.{}", parts[1]),
            "Enum" => format!("EnumRef.{}", parts[1]),
            other => {
                return Err(format!(
                    "{what}: DesignTimeRef '{value}': вид '{other}' не поддержан"
                ));
            }
        };
        let type_id = self.resolve_ref_type(&type_name, what)?;
        Ok(Node::List(vec![
            Node::string("#"),
            Node::atom(DESIGN_TIME_REF_UUID),
            Node::List(vec![
                Node::atom("0"),
                Node::atom(type_id),
                Node::atom(ZERO_UUID),
            ]),
        ]))
    }
}

fn leaf_prop(node: &XNode, what: &str) -> Result<String, String> {
    if !node.children.is_empty() {
        return Err(format!("{what}: вложенные элементы не поддержаны"));
    }
    if !node.attrs.is_empty() {
        return Err(format!("{what}: атрибуты не поддержаны"));
    }
    Ok(node.deep_text_trim())
}

fn ensure_empty_prop(node: &XNode, what: &str) -> Result<(), String> {
    if node.children.is_empty() && node.attrs.is_empty() && node.deep_text_trim().is_empty() {
        Ok(())
    } else {
        Err(format!("{what}: непустое значение не поддержано"))
    }
}

fn parse_qualifier_map(
    q: &XNode,
    allowed: &[&str],
    what: &str,
) -> Result<Vec<(String, String)>, String> {
    if !q.attrs.is_empty() {
        return Err(format!("{what}: атрибуты не поддержаны"));
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for c in &q.children {
        if !allowed.contains(&c.local.as_str()) {
            return Err(format!("{what}: свойство <{}> не поддержано", c.local));
        }
        if out.iter().any(|(k, _)| k == &c.local) {
            return Err(format!("{what}.{}: указано дважды", c.local));
        }
        let v = leaf_prop(c, &format!("{what}.{}", c.local))?;
        out.push((c.local.clone(), v));
    }
    Ok(out)
}

fn qual_value<'a>(map: &'a [(String, String)], tag: &str, what: &str) -> Result<&'a str, String> {
    map.iter()
        .find(|(k, _)| k == tag)
        .map(|(_, v)| v.as_str())
        .ok_or_else(|| format!("{what}: нет {tag}"))
}

fn parse_u32_qual(value: &str, what: &str) -> Result<u32, String> {
    value
        .parse::<u32>()
        .map_err(|_| format!("{what}: '{value}' не число"))
}

fn parse_attribute_type(node: &XNode, ctx: &mut MetaCtx, attr_name: &str) -> Result<Node, String> {
    let what = if attr_name.is_empty() {
        "Attribute.Type".to_string()
    } else {
        format!("Attribute '{attr_name}'.Type")
    };
    let mut types: Vec<String> = Vec::new();
    let mut string_q: Option<&XNode> = None;
    let mut number_q: Option<&XNode> = None;
    let mut date_q: Option<&XNode> = None;
    for ch in &node.children {
        match ch.local.as_str() {
            "Type" => {
                let ty = leaf_prop(ch, &format!("{what}.Type"))?;
                if ty.is_empty() {
                    return Err(format!("{what}: пустой v8:Type"));
                }
                if types.contains(&ty) {
                    return Err(format!("{what}: тип '{ty}' указан дважды"));
                }
                types.push(ty);
            }
            "StringQualifiers" => {
                if string_q.is_some() {
                    return Err(format!("{what}: StringQualifiers указан дважды"));
                }
                string_q = Some(ch);
            }
            "NumberQualifiers" => {
                if number_q.is_some() {
                    return Err(format!("{what}: NumberQualifiers указан дважды"));
                }
                number_q = Some(ch);
            }
            "DateQualifiers" => {
                if date_q.is_some() {
                    return Err(format!("{what}: DateQualifiers указан дважды"));
                }
                date_q = Some(ch);
            }
            other => {
                return Err(format!("{what}: квалификатор <{other}> не поддержан"));
            }
        }
    }
    if types.is_empty() {
        return Err(format!("{what}: нет v8:Type"));
    }
    let mut uses_string = false;
    let mut uses_number = false;
    let mut uses_date = false;
    let mut patterns: Vec<(String, Node)> = Vec::new();
    for ty in &types {
        match ty.as_str() {
            "xs:string" => {
                uses_string = true;
                let q = string_q
                    .ok_or_else(|| format!("{what}: для xs:string нет StringQualifiers"))?;
                let qwhat = format!("{what}.StringQualifiers");
                let map = parse_qualifier_map(q, &["Length", "AllowedLength"], &qwhat)?;
                let len = qual_value(&map, "Length", &qwhat)?;
                let len_num = parse_u32_qual(len, &format!("{qwhat}.Length"))?;
                let allowed = qual_value(&map, "AllowedLength", &qwhat)?;
                let allowed_code = match allowed {
                    "Variable" => "1",
                    "Fixed" => "0",
                    other => {
                        return Err(format!(
                            "{what}: StringQualifiers.AllowedLength: '{other}' не поддержано (Variable/Fixed)"
                        ));
                    }
                };
                let pattern = if len_num == 0 {
                    Node::List(vec![Node::string("S")])
                } else {
                    Node::List(vec![
                        Node::string("S"),
                        Node::atom(len_num.to_string()),
                        Node::atom(allowed_code),
                    ])
                };
                patterns.push((TYPE_CLSID_STRING.to_string(), pattern));
            }
            "xs:decimal" => {
                uses_number = true;
                let q = number_q
                    .ok_or_else(|| format!("{what}: для xs:decimal нет NumberQualifiers"))?;
                let qwhat = format!("{what}.NumberQualifiers");
                let map =
                    parse_qualifier_map(q, &["Digits", "FractionDigits", "AllowedSign"], &qwhat)?;
                let digits = qual_value(&map, "Digits", &qwhat)?;
                let digits = parse_u32_qual(digits, &format!("{qwhat}.Digits"))?;
                let frac = qual_value(&map, "FractionDigits", &qwhat)?;
                let frac = parse_u32_qual(frac, &format!("{qwhat}.FractionDigits"))?;
                let sign = qual_value(&map, "AllowedSign", &qwhat)?;
                let sign_code = match sign {
                    "Any" => "0",
                    "Nonnegative" => "1",
                    other => {
                        return Err(format!(
                            "{what}: NumberQualifiers.AllowedSign: '{other}' не поддержано (Any/Nonnegative)"
                        ));
                    }
                };
                patterns.push((
                    TYPE_CLSID_DECIMAL.to_string(),
                    Node::List(vec![
                        Node::string("N"),
                        Node::atom(digits.to_string()),
                        Node::atom(frac.to_string()),
                        Node::atom(sign_code),
                    ]),
                ));
            }
            "xs:dateTime" => {
                uses_date = true;
                let q =
                    date_q.ok_or_else(|| format!("{what}: для xs:dateTime нет DateQualifiers"))?;
                let qwhat = format!("{what}.DateQualifiers");
                let map = parse_qualifier_map(q, &["DateFractions"], &qwhat)?;
                let frac = qual_value(&map, "DateFractions", &qwhat)?;
                let pattern = match frac {
                    "DateTime" => Node::List(vec![Node::string("D")]),
                    "Date" => Node::List(vec![Node::string("D"), Node::string("D")]),
                    "Time" => Node::List(vec![Node::string("D"), Node::string("T")]),
                    other => {
                        return Err(format!(
                            "{what}: DateQualifiers.DateFractions: '{other}' не поддержано (DateTime/Date/Time)"
                        ));
                    }
                };
                patterns.push((TYPE_CLSID_DATETIME.to_string(), pattern));
            }
            "xs:boolean" => {
                patterns.push((
                    TYPE_CLSID_BOOLEAN.to_string(),
                    Node::List(vec![Node::string("B")]),
                ));
            }
            other if other.starts_with("cfg:") => {
                let ref_name = &other["cfg:".len()..];
                let prefix = ref_name.split_once('.').map(|(p, _)| p).unwrap_or("");
                if !matches!(prefix, "CatalogRef" | "DocumentRef" | "EnumRef") {
                    return Err(format!(
                        "{what}: тип '{other}' не поддержан (поддержаны xs:string/xs:decimal/xs:dateTime/xs:boolean и cfg:CatalogRef/DocumentRef/EnumRef)"
                    ));
                }
                let type_id = ctx.resolve_ref_type(ref_name, &what)?;
                patterns.push((
                    type_id.clone(),
                    Node::List(vec![Node::string("#"), Node::atom(type_id)]),
                ));
            }
            other => {
                return Err(format!(
                    "{what}: тип '{other}' не поддержан (поддержаны xs:string/xs:decimal/xs:dateTime/xs:boolean и cfg:CatalogRef/DocumentRef/EnumRef)"
                ));
            }
        }
    }
    if string_q.is_some() && !uses_string {
        return Err(format!("{what}: лишний StringQualifiers"));
    }
    if number_q.is_some() && !uses_number {
        return Err(format!("{what}: лишний NumberQualifiers"));
    }
    if date_q.is_some() && !uses_date {
        return Err(format!("{what}: лишний DateQualifiers"));
    }
    patterns.sort_by_key(|(key, _)| key.to_ascii_lowercase());
    let mut out = vec![Node::string("Pattern")];
    for (_, p) in patterns {
        out.push(p);
    }
    Ok(Node::List(out))
}

fn parse_attribute(el: &XNode, ctx: &mut MetaCtx) -> Result<AttributeDef, String> {
    let uuid = el.attr("uuid").ok_or("Attribute: нет uuid")?.to_string();
    let mut seen_properties = false;
    for c in &el.children {
        if c.local != "Properties" {
            return Err(format!("Attribute: элемент <{}> не поддержан", c.local));
        }
        if seen_properties {
            return Err("Attribute: контейнер <Properties> указан дважды (fail-closed)".into());
        }
        seen_properties = true;
    }
    let props = el.child("Properties").ok_or("Attribute: нет Properties")?;
    let mut name = String::new();
    let mut synonym = Vec::new();
    let mut comment = String::new();
    let mut type_node: Option<Node> = None;
    let mut password_mode = false;
    let mut format = Vec::new();
    let mut tooltip = Vec::new();
    let mut mark_negatives = false;
    let mut mask = String::new();
    let mut multiline = false;
    let mut min_value = Node::List(vec![Node::string("U")]);
    let mut max_value = Node::List(vec![Node::string("U")]);
    let mut choice_folders_and_items = "0".to_string();
    let mut choice_form = ZERO_UUID.to_string();
    let mut quick_choice = "2".to_string();
    let mut fill_checking = "0".to_string();
    let mut choice_parameters = Node::List(vec![Node::atom("0"), Node::atom("0")]);
    let mut extended_edit = false;
    let mut edit_format = Vec::new();
    let mut create_on_input = "0".to_string();
    let mut choice_history_on_input = "0".to_string();
    let mut seen = std::collections::HashSet::new();
    for c in &props.children {
        if !seen.insert(c.local.clone()) {
            return Err(format!(
                "Attribute.Properties.{}: свойство указано дважды",
                c.local
            ));
        }
        match c.local.as_str() {
            "Name" => name = c.deep_text_trim(),
            "Synonym" => {
                synonym = form::parse_lstr_strict(c, &format!("Attribute '{name}': Synonym"))?
            }
            "Comment" => comment = c.deep_text_trim(),
            "Type" => type_node = Some(parse_attribute_type(c, ctx, &name)?),
            "PasswordMode" => {
                password_mode = parse_bool_strict(c, &format!("Attribute '{name}': PasswordMode"))?
            }
            "Format" => {
                format = form::parse_lstr_strict(c, &format!("Attribute '{name}': Format"))?
            }
            "EditFormat" => {
                edit_format =
                    form::parse_lstr_strict(c, &format!("Attribute '{name}': EditFormat"))?
            }
            "ToolTip" => {
                tooltip = form::parse_lstr_strict(c, &format!("Attribute '{name}': ToolTip"))?
            }
            "MarkNegatives" => {
                mark_negatives =
                    parse_bool_strict(c, &format!("Attribute '{name}': MarkNegatives"))?
            }
            "Mask" => mask = leaf_prop(c, &format!("Attribute '{name}': Mask"))?,
            "MultiLine" => {
                multiline = parse_bool_strict(c, &format!("Attribute '{name}': MultiLine"))?
            }
            "ExtendedEdit" => {
                extended_edit = parse_bool_strict(c, &format!("Attribute '{name}': ExtendedEdit"))?
            }
            "MinValue" => {
                min_value = parse_min_max_value(c, &format!("Attribute '{name}': MinValue"))?
            }
            "MaxValue" => {
                max_value = parse_min_max_value(c, &format!("Attribute '{name}': MaxValue"))?
            }
            "FillChecking" => {
                let v = c.deep_text_trim();
                fill_checking = match v.as_str() {
                    "DontCheck" => "0",
                    "ShowError" => "1",
                    other => {
                        return Err(format!(
                            "Attribute '{name}': FillChecking='{other}' не поддержано (DontCheck/ShowError)"
                        ));
                    }
                }
                .to_string();
            }
            "ChoiceFoldersAndItems" => {
                let v = c.deep_text_trim();
                choice_folders_and_items = match v.as_str() {
                    "Items" => "0",
                    "FoldersAndItems" => "2",
                    "Folders" => {
                        return Err(format!(
                            "Attribute '{name}': ChoiceFoldersAndItems='Folders' не проверено (fail-closed; проверены Items и FoldersAndItems)"
                        ));
                    }
                    other => {
                        return Err(format!(
                            "Attribute '{name}': ChoiceFoldersAndItems='{other}' не поддержано (Items/FoldersAndItems)"
                        ));
                    }
                }
                .to_string();
            }
            "QuickChoice" => {
                let v = c.deep_text_trim();
                quick_choice = match v.as_str() {
                    "DontUse" => "0",
                    "Use" => "1",
                    "Auto" => "2",
                    other => {
                        return Err(format!(
                            "Attribute '{name}': QuickChoice='{other}' не поддержано (DontUse/Use/Auto; булево значение отвергается)"
                        ));
                    }
                }
                .to_string();
            }
            "CreateOnInput" => {
                let v = c.deep_text_trim();
                create_on_input = match v.as_str() {
                    "Auto" => "0",
                    "Use" => "2",
                    other => {
                        return Err(format!(
                            "Attribute '{name}': CreateOnInput='{other}' не проверено (поддержаны Auto/Use)"
                        ));
                    }
                }
                .to_string();
            }
            "ChoiceHistoryOnInput" => {
                let v = c.deep_text_trim();
                choice_history_on_input = match v.as_str() {
                    "Auto" => "0",
                    "DontUse" => "1",
                    other => {
                        return Err(format!(
                            "Attribute '{name}': ChoiceHistoryOnInput='{other}' не проверено (поддержаны Auto/DontUse)"
                        ));
                    }
                }
                .to_string();
            }
            "ChoiceParameterLinks" => {
                if !c.children.is_empty() || !c.deep_text_trim().is_empty() || !c.attrs.is_empty() {
                    return Err(format!(
                        "Attribute '{name}': ChoiceParameterLinks: синтаксис не установлен (fail-closed)"
                    ));
                }
            }
            "ChoiceParameters" => {
                if c.children.is_empty() && c.deep_text_trim().is_empty() && c.attrs.is_empty() {
                    choice_parameters = Node::List(vec![Node::atom("0"), Node::atom("0")]);
                } else {
                    choice_parameters = parse_choice_parameters(c, ctx, &name)?;
                }
            }
            "ChoiceForm" => {
                let v = leaf_prop(c, &format!("Attribute '{name}': ChoiceForm"))?;
                choice_form =
                    ctx.resolve_choice_form(&v, &format!("Attribute '{name}': ChoiceForm"))?;
            }
            "LinkByType" => {
                ensure_empty_prop(c, &format!("Attribute '{name}': LinkByType"))?;
            }
            "FillFromFillingValue" => {
                return Err(format!(
                    "Attribute '{name}': свойство FillFromFillingValue не входит в состав объекта метаданных Attribute (отвергается платформой 1С)"
                ));
            }
            "FillValue" => {
                return Err(format!(
                    "Attribute '{name}': свойство FillValue не входит в состав объекта метаданных Attribute (отвергается платформой 1С)"
                ));
            }
            "Use" => {
                return Err(format!(
                    "Attribute '{name}': свойство Use не входит в состав объекта метаданных Attribute (отвергается платформой 1С)"
                ));
            }
            "Indexing" | "FullTextSearch" | "DataHistory" => {
                // Платформа 1С пишет предупреждение «не входит в состав объекта
                // метаданных Attribute», но сборку продолжает и свойство не
                // сохраняет. Принимаем и игнорируем (см. docs/development.md).
                let _ = leaf_prop(c, &format!("Attribute '{name}': {}", c.local))?;
            }
            other => {
                return Err(format!(
                    "Attribute '{name}': свойство '{other}' не поддержано (fail-closed)"
                ));
            }
        }
    }
    if name.is_empty() {
        return Err("Attribute: пустое Name".into());
    }
    let type_node = type_node.ok_or_else(|| format!("Attribute '{name}': нет Type"))?;
    Ok(AttributeDef {
        uuid,
        name,
        synonym,
        comment,
        type_node,
        password_mode,
        format,
        tooltip,
        mark_negatives,
        mask,
        multiline,
        min_value,
        max_value,
        choice_folders_and_items,
        choice_form,
        quick_choice,
        fill_checking,
        choice_parameters,
        extended_edit,
        edit_format,
        create_on_input,
        choice_history_on_input,
    })
}

fn parse_choice_parameters(
    node: &XNode,
    ctx: &mut MetaCtx,
    attr_name: &str,
) -> Result<Node, String> {
    let what = format!("Attribute '{attr_name}': ChoiceParameters");
    if !node.attrs.is_empty() {
        return Err(format!("{what}: атрибуты не поддержаны"));
    }
    if !node.text.trim().is_empty() {
        return Err(format!("{what}: неожиданный текст вне app:item"));
    }
    let mut pairs: Vec<(String, Node)> = Vec::new();
    let mut seen_names = std::collections::HashSet::new();
    for item in &node.children {
        if item.local != "item" {
            return Err(format!(
                "{what}: элемент <{}> не поддержан (ожидался app:item)",
                item.local
            ));
        }
        if item.attrs.len() != 1 || item.attrs[0].local != "name" || !item.attrs[0].ns.is_empty() {
            return Err(format!(
                "{what}: у app:item поддержан только атрибут name без пространства имён"
            ));
        }
        let param_name = item.attrs[0].value.clone();
        if param_name.is_empty() {
            return Err(format!("{what}: пустое имя параметра"));
        }
        if !seen_names.insert(param_name.clone()) {
            return Err(format!(
                "{what}: параметр '{param_name}' указан дважды (fail-closed)"
            ));
        }
        if !item.text.trim().is_empty() || item.children.len() != 1 {
            return Err(format!(
                "{what}: app:item '{param_name}' должен содержать ровно один app:value"
            ));
        }
        let value = &item.children[0];
        if value.local != "value" || !value.children.is_empty() {
            return Err(format!(
                "{what}: элемент <{}> не поддержан (ожидался app:value)",
                value.local
            ));
        }
        let mut xsi_type: Option<&str> = None;
        for a in &value.attrs {
            if a.ns == xml::NS_XSI && a.local == "type" {
                xsi_type = Some(a.value.as_str());
            } else {
                return Err(format!(
                    "{what}: атрибут '{}' у app:value не поддержан",
                    a.local
                ));
            }
        }
        let xsi_type = xsi_type.ok_or_else(|| format!("{what}: у app:value нет xsi:type"))?;
        if xsi_type != "xr:DesignTimeRef" {
            return Err(format!(
                "{what}: xsi:type '{xsi_type}' не поддержан (поддержан xr:DesignTimeRef)"
            ));
        }
        let design_ref = ctx.resolve_design_time_ref(&value.deep_text_trim(), &what)?;
        pairs.push((param_name, design_ref));
    }
    let mut out = vec![Node::atom("0"), Node::atom(pairs.len().to_string())];
    for (param_name, design_ref) in pairs {
        out.push(Node::string(param_name));
        out.push(design_ref);
    }
    Ok(Node::List(out))
}

fn parse_min_max_value(node: &XNode, what: &str) -> Result<Node, String> {
    if !node.children.is_empty() {
        return Err(format!("{what}: вложенные элементы не поддержаны"));
    }
    let mut nil = false;
    let mut xsi_type: Option<&str> = None;
    for a in &node.attrs {
        if a.ns == xml::NS_XSI && a.local == "nil" && a.value == "true" {
            nil = true;
        } else if a.ns == xml::NS_XSI && a.local == "type" {
            xsi_type = Some(a.value.as_str());
        } else {
            return Err(format!("{what}: атрибут '{}' не поддержан", a.local));
        }
    }
    let raw = node.deep_text_trim();
    if nil {
        if xsi_type.is_some() || !raw.is_empty() {
            return Err(format!(
                "{what}: xsi:nil=\"true\" не сочетается с типом или значением"
            ));
        }
        return Ok(Node::List(vec![Node::string("U")]));
    }
    let ty = xsi_type.ok_or_else(|| {
        format!("{what}: ожидался xsi:nil=\"true\" или xsi:type xs:decimal/xs:dateTime")
    })?;
    match ty {
        "xs:decimal" => {
            if raw.is_empty() {
                return Err(format!("{what}: пустое значение xs:decimal"));
            }
            let value = if let Ok(i) = raw.parse::<i64>() {
                i.to_string()
            } else if let Ok(f) = raw.parse::<f64>() {
                if !f.is_finite() {
                    return Err(format!("{what}: '{raw}' не число (не конечное значение)"));
                }
                raw.clone()
            } else {
                return Err(format!("{what}: '{raw}' не число"));
            };
            Ok(Node::List(vec![Node::string("N"), Node::atom(value)]))
        }
        "xs:dateTime" => {
            let digits = parse_datetime_digits(&raw, what)?;
            Ok(Node::List(vec![Node::string("D"), Node::atom(digits)]))
        }
        other => Err(format!(
            "{what}: xsi:type '{other}' не поддержан (xs:decimal/xs:dateTime)"
        )),
    }
}

fn parse_datetime_digits(raw: &str, what: &str) -> Result<String, String> {
    let b = raw.as_bytes();
    if b.len() != 19
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b.iter()
            .enumerate()
            .any(|(i, c)| !matches!(i, 4 | 7 | 10 | 13 | 16) && !c.is_ascii_digit())
    {
        return Err(format!("{what}: '{raw}' не в формате ГГГГ-ММ-ДДTЧЧ:ММ:СС"));
    }
    let num = |from: usize, to: usize| -> u32 {
        raw[from..to]
            .parse::<u32>()
            .expect("проверено: только ASCII-цифры")
    };
    let year = num(0, 4);
    let month = num(5, 7);
    let day = num(8, 10);
    let hour = num(11, 13);
    let minute = num(14, 16);
    let second = num(17, 19);
    if year == 0 || !(1..=12).contains(&month) {
        return Err(format!(
            "{what}: '{raw}' содержит недопустимую дату (год/месяц)"
        ));
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days_in_month = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ][(month - 1) as usize];
    if day == 0 || day > days_in_month || hour > 23 || minute > 59 || second > 59 {
        return Err(format!(
            "{what}: '{raw}' содержит недопустимую дату/время (диапазон)"
        ));
    }
    Ok(raw.chars().filter(|c| c.is_ascii_digit()).collect())
}

fn attribute_item(attr: &AttributeDef) -> Node {
    let inner = Node::List(vec![
        Node::atom("27"),
        Node::List(vec![
            Node::atom("2"),
            meta_name_block(&attr.uuid, &attr.name, &attr.synonym, &attr.comment),
            attr.type_node.clone(),
        ]),
        Node::atom(if attr.password_mode { "1" } else { "0" }),
        form::lstr_meta(&attr.format),
        form::lstr_meta(&attr.tooltip),
        Node::atom(if attr.mark_negatives { "1" } else { "0" }),
        Node::string(attr.mask.clone()),
        Node::atom(if attr.multiline { "1" } else { "0" }),
        attr.min_value.clone(),
        attr.max_value.clone(),
        Node::atom(attr.choice_folders_and_items.clone()),
        Node::atom(attr.choice_form.clone()),
        Node::atom(attr.quick_choice.clone()),
        Node::atom(attr.fill_checking.clone()),
        Node::List(vec![Node::atom("5006"), Node::atom("0")]),
        Node::List(vec![Node::atom("3"), Node::atom("0"), Node::atom("0")]),
        attr.choice_parameters.clone(),
        Node::atom(if attr.extended_edit { "1" } else { "0" }),
        form::lstr_meta(&attr.edit_format),
        Node::List(vec![Node::string("S"), Node::string("")]),
        Node::atom("0"),
        Node::atom(attr.create_on_input.clone()),
        Node::atom(attr.choice_history_on_input.clone()),
    ]);
    Node::List(vec![
        Node::List(vec![Node::atom("0"), inner]),
        Node::atom("0"),
    ])
}

fn parse_tabular_section(el: &XNode, ctx: &mut MetaCtx) -> Result<TabularSectionDef, String> {
    let uuid = el
        .attr("uuid")
        .ok_or("TabularSection: нет uuid")?
        .to_string();
    let mut internal_info: Option<&XNode> = None;
    let mut props: Option<&XNode> = None;
    let mut children: Option<&XNode> = None;
    for c in &el.children {
        match c.local.as_str() {
            "InternalInfo" => {
                if internal_info.is_some() {
                    return Err(
                        "TabularSection: контейнер <InternalInfo> указан дважды (fail-closed)"
                            .into(),
                    );
                }
                internal_info = Some(c);
            }
            "Properties" => {
                if props.is_some() {
                    return Err(
                        "TabularSection: контейнер <Properties> указан дважды (fail-closed)".into(),
                    );
                }
                props = Some(c);
            }
            "ChildObjects" => {
                if children.is_some() {
                    return Err(
                        "TabularSection: контейнер <ChildObjects> указан дважды (fail-closed)"
                            .into(),
                    );
                }
                children = Some(c);
            }
            other => {
                return Err(format!(
                    "TabularSection: элемент <{other}> не поддержан (fail-closed)"
                ));
            }
        }
    }
    let props = props.ok_or("TabularSection: нет Properties")?;
    let mut name = String::new();
    let mut synonym = Vec::new();
    let mut comment = String::new();
    let mut tooltip = Vec::new();
    let mut fill_checking = "0".to_string();
    let mut seen = std::collections::HashSet::new();
    for c in &props.children {
        if !seen.insert(c.local.clone()) {
            return Err(format!(
                "TabularSection.Properties.{}: свойство указано дважды",
                c.local
            ));
        }
        match c.local.as_str() {
            "Name" => name = c.deep_text_trim(),
            "Synonym" => {
                synonym = form::parse_lstr_strict(c, &format!("TabularSection '{name}': Synonym"))?
            }
            "Comment" => comment = c.deep_text_trim(),
            "ToolTip" => {
                tooltip = form::parse_lstr_strict(c, &format!("TabularSection '{name}': ToolTip"))?
            }
            "FillChecking" => {
                let v = c.deep_text_trim();
                fill_checking = match v.as_str() {
                    "DontCheck" => "0",
                    "ShowError" => "1",
                    other => {
                        return Err(format!(
                            "TabularSection '{name}': FillChecking='{other}' не поддержано (DontCheck/ShowError)"
                        ));
                    }
                }
                .to_string();
            }
            "Use" => {
                return Err(format!(
                    "TabularSection '{name}': свойство Use не допускается платформой 1С (не входит в состав объекта метаданных TabularSection)"
                ));
            }
            other => {
                return Err(format!(
                    "TabularSection '{name}': свойство '{other}' не поддержано (fail-closed)"
                ));
            }
        }
    }
    if name.is_empty() {
        return Err("TabularSection: пустое Name".into());
    }
    let info = internal_info.ok_or_else(|| {
        format!(
            "TabularSection '{name}': отсутствует InternalInfo (нужны GeneratedType TabularSection и TabularSectionRow)"
        )
    })?;
    let read_gen = |category: &str| -> Result<(String, String), String> {
        let mut found = info
            .children
            .iter()
            .filter(|c| c.local == "GeneratedType" && c.attr("category") == Some(category));
        let first = found.next().ok_or_else(|| {
            format!("TabularSection '{name}': нет GeneratedType category={category}")
        })?;
        if found.next().is_some() {
            return Err(format!(
                "TabularSection '{name}': дублирующийся GeneratedType category={category}"
            ));
        }
        Ok((
            first
                .child("TypeId")
                .ok_or_else(|| format!("TabularSection '{name}': нет {category}.TypeId"))?
                .deep_text_trim(),
            first
                .child("ValueId")
                .ok_or_else(|| format!("TabularSection '{name}': нет {category}.ValueId"))?
                .deep_text_trim(),
        ))
    };
    let (type_id, value_id) = read_gen("TabularSection")?;
    let (row_type_id, row_value_id) = read_gen("TabularSectionRow")?;
    let mut attributes = Vec::new();
    if let Some(ch) = children {
        for c in &ch.children {
            match c.local.as_str() {
                "Attribute" => attributes.push(parse_attribute(c, ctx)?),
                other => {
                    return Err(format!(
                        "TabularSection '{name}': дочерний объект '{other}' не поддержан"
                    ));
                }
            }
        }
    }
    Ok(TabularSectionDef {
        uuid,
        name,
        synonym,
        comment,
        tooltip,
        fill_checking,
        type_id,
        value_id,
        row_type_id,
        row_value_id,
        attributes,
    })
}

fn parse_template(
    name: &str,
    base_dir: &Path,
    profile: &PlatformProfile,
) -> Result<TemplateDef, String> {
    validate_path_name(name, "ChildObjects.Template")?;
    let desc_file = format!("{name}.xml");
    let desc_path = checked_join(
        base_dir,
        &["Templates", &desc_file],
        &format!("ChildObjects.Template '{name}'"),
    )?;
    let desc_text = read_xml_text(&desc_path)?;
    let desc_doc = xml::parse(&desc_text)?;
    crate::bundle::validate_source_xml_version(
        desc_doc.attr("version"),
        profile,
        &desc_path.display().to_string(),
    )?;
    if desc_doc.local != "MetaDataObject" {
        return Err(format!("{}: ожидался MetaDataObject", desc_path.display()));
    }
    let node = desc_doc
        .child("Template")
        .ok_or_else(|| format!("{}: нет Template", desc_path.display()))?;
    let uuid = node
        .attr("uuid")
        .ok_or_else(|| format!("{}: Template: нет uuid", desc_path.display()))?
        .to_string();
    let mut seen_properties = false;
    for c in &node.children {
        if c.local != "Properties" {
            return Err(format!(
                "{}: Template: элемент <{}> не поддержан",
                desc_path.display(),
                c.local
            ));
        }
        if seen_properties {
            return Err(format!(
                "{}: Template: контейнер <Properties> указан дважды (fail-closed)",
                desc_path.display()
            ));
        }
        seen_properties = true;
    }
    let props = node
        .child("Properties")
        .ok_or_else(|| format!("{}: Template: нет Properties", desc_path.display()))?;
    let mut tname = String::new();
    let mut synonym = Vec::new();
    let mut comment = String::new();
    let mut ttype: Option<String> = None;
    let mut seen = std::collections::HashSet::new();
    for c in &props.children {
        if !seen.insert(c.local.clone()) {
            return Err(format!(
                "{}: Template.Properties.{} указано дважды",
                desc_path.display(),
                c.local
            ));
        }
        match c.local.as_str() {
            "Name" => tname = c.deep_text_trim(),
            "Synonym" => synonym = form::parse_lstr(Some(c)),
            "Comment" => comment = c.deep_text_trim(),
            "TemplateType" => ttype = Some(c.deep_text_trim()),
            other => {
                return Err(format!(
                    "{}: Template.Properties '{}' не поддержано (fail-closed)",
                    desc_path.display(),
                    other
                ));
            }
        }
    }
    if tname != name {
        return Err(format!(
            "{}: Name '{tname}' не совпадает с именем файла/ChildObjects '{name}'",
            desc_path.display()
        ));
    }
    let kind = match ttype.as_deref() {
        Some("SpreadsheetDocument") => TemplateKind::SpreadsheetDocument,
        Some("BinaryData") => TemplateKind::BinaryData,
        Some("HTMLDocument") => TemplateKind::HtmlDocument,
        Some("TextDocument") => TemplateKind::TextDocument,
        Some("DataCompositionSchema") => TemplateKind::DataCompositionSchema,
        Some("DataCompositionAppearanceTemplate") => {
            TemplateKind::DataCompositionAppearanceTemplate
        }
        Some("AddIn") => TemplateKind::AddIn,
        Some("GeographicalMap") => {
            return Err(format!(
                "Template '{name}': TemplateType 'GeographicalMap' не поддержан (платформа отвергает значение)"
            ));
        }
        Some(other) => {
            return Err(format!(
                "Template '{name}': TemplateType '{other}' не поддержан (SpreadsheetDocument/BinaryData/HTMLDocument/TextDocument/DataCompositionSchema/DataCompositionAppearanceTemplate/AddIn)"
            ));
        }
        None => return Err(format!("Template '{name}': нет TemplateType")),
    };
    let tpl_ext_dir = checked_join(
        base_dir,
        &["Templates", name, "Ext"],
        &format!("Template '{name}'"),
    )?;
    let payload = match kind {
        TemplateKind::TextDocument => {
            let payload_path = tpl_ext_dir.join("Template.txt");
            std::fs::read(&payload_path).map_err(|e| format!("{}: {e}", payload_path.display()))?
        }
        TemplateKind::BinaryData | TemplateKind::AddIn => {
            let payload_path = tpl_ext_dir.join("Template.bin");
            let bytes = std::fs::read(&payload_path)
                .map_err(|e| format!("{}: {e}", payload_path.display()))?;
            let node = Node::List(vec![
                Node::atom("1"),
                Node::List(vec![Node::atom(format!(
                    "#base64:{}",
                    base64_encode(&bytes)
                ))]),
            ]);
            brace::write_file(&node)
        }
        TemplateKind::HtmlDocument => {
            let help_path = tpl_ext_dir.join("Template.xml");
            if !help_path.is_file() {
                let alt = tpl_ext_dir.join("Template.html");
                if alt.is_file() {
                    return Err(format!(
                        "Template '{name}': HTMLDocument: найден только Ext/Template.html без Ext/Template.xml — вариант не поддержан (платформа игнорирует содержимое без списка страниц; fail-closed)"
                    ));
                }
                return Err(format!(
                    "Template '{name}': HTMLDocument: отсутствует {}",
                    help_path.display()
                ));
            }
            let help_text = read_xml_text(&help_path)?;
            let help =
                xml::parse(&help_text).map_err(|e| format!("{}: {e}", help_path.display()))?;
            if help.local != "Help" {
                return Err(format!(
                    "{}: ожидался корень <Help>, получен <{}>",
                    help_path.display(),
                    help.local
                ));
            }
            let mut pages = Vec::new();
            for ch in &help.children {
                if ch.local != "Page" || !ch.children.is_empty() {
                    return Err(format!(
                        "{}: элемент <{}> не поддержан (ожидались <Page>lang</Page>)",
                        help_path.display(),
                        ch.local
                    ));
                }
                let lang = ch.deep_text_trim();
                if lang.is_empty() {
                    return Err(format!("{}: пустой <Page>", help_path.display()));
                }
                validate_path_name(&lang, &format!("{}: <Page>", help_path.display()))?;
                pages.push(lang);
            }
            if pages.len() != 1 {
                return Err(format!(
                    "Template '{name}': HTMLDocument: поддержана ровно одна страница (<Page>), получено {}",
                    pages.len()
                ));
            }
            let lang = &pages[0];
            let html_file = format!("{lang}.html");
            let html_path = checked_join(
                &tpl_ext_dir,
                &["Template", &html_file],
                &format!("Template '{name}': HTMLDocument"),
            )?;
            let html =
                std::fs::read(&html_path).map_err(|e| format!("{}: {e}", html_path.display()))?;
            let with_bom = canonicalize_html_document(&html)
                .map_err(|e| format!("{}: {e}", html_path.display()))?;
            let node = vec![
                Node::atom("5"),
                Node::atom("1"),
                Node::string(lang.clone()),
                Node::List(vec![Node::atom(format!(
                    "#base64:{}",
                    base64_encode(&with_bom)
                ))]),
                Node::atom("0"),
            ];
            brace::write_file(&Node::List(node))
        }
        TemplateKind::SpreadsheetDocument => {
            let payload_path = tpl_ext_dir.join("Template.xml");
            let text = read_xml_text(&payload_path)?;
            let platform_code = profile.layout.platform_version.parse::<u32>().unwrap_or(0);
            crate::mxl::build_mxl_bytes_with_platform(&text, platform_code)
                .map_err(|e| format!("{}: {e}", payload_path.display()))?
        }
        TemplateKind::DataCompositionSchema => {
            let payload_path = tpl_ext_dir.join("Template.xml");
            let mut bytes = std::fs::read(&payload_path)
                .map_err(|e| format!("{}: {e}", payload_path.display()))?;
            if !bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
                let mut with_bom = vec![0xef, 0xbb, 0xbf];
                with_bom.append(&mut bytes);
                bytes = with_bom;
            }
            bytes
        }
        TemplateKind::DataCompositionAppearanceTemplate => {
            let payload_path = tpl_ext_dir.join("Template.xml");
            let bytes = std::fs::read(&payload_path)
                .map_err(|e| format!("{}: {e}", payload_path.display()))?;
            let text = String::from_utf8(bytes)
                .map_err(|e| format!("{}: не UTF-8: {e}", payload_path.display()))?;
            let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
            let mut normalized = text
                .replace("\r\n", "\n")
                .replace('\r', "\n")
                .replace('\n', "\r\n");
            let platform_code = profile.layout.platform_version.parse::<u32>().unwrap_or(0);
            if platform_code >= 80501 {
                const PAL: &str = "xmlns:pal=\"http://v8.1c.ru/8.1/data/ui/colors/palette\" ";
                if !normalized.contains("xmlns:pal=")
                    && let Some(pos) = normalized.find("xmlns:style=\"")
                {
                    normalized.insert_str(pos, PAL);
                }
            }
            let mut out = Vec::with_capacity(normalized.len() + 3);
            out.extend_from_slice(&[0xef, 0xbb, 0xbf]);
            out.extend_from_slice(normalized.as_bytes());
            out
        }
    };
    Ok(TemplateDef {
        uuid,
        name: tname,
        synonym,
        comment,
        kind,
        payload,
    })
}

fn template_header_node(tpl: &TemplateDef) -> Node {
    Node::List(vec![
        Node::atom("1"),
        Node::List(vec![
            Node::atom("2"),
            Node::atom(tpl.kind.code()),
            meta_name_block(&tpl.uuid, &tpl.name, &tpl.synonym, &tpl.comment),
        ]),
        Node::atom("0"),
    ])
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn canonicalize_html_document(raw: &[u8]) -> Result<Vec<u8>, String> {
    let text = std::str::from_utf8(raw).map_err(|e| format!("HTML не UTF-8: {e}"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out = String::with_capacity(text.len() + 16);
    let mut stack: Vec<String> = Vec::new();
    let mut pos = 0usize;
    let bytes = text.as_bytes();
    while pos < bytes.len() {
        let lt = match text[pos..].find('<') {
            Some(offset) => pos + offset,
            None => {
                let tail = &text[pos..];
                if !(stack.is_empty() && tail.trim().is_empty()) {
                    out.push_str(tail);
                }
                break;
            }
        };
        if lt > pos {
            let chunk = &text[pos..lt];
            if !(stack.is_empty() && chunk.trim().is_empty()) {
                out.push_str(chunk);
            }
        }
        if text[lt..].starts_with("<!--") {
            let end = text[lt + 4..]
                .find("-->")
                .map(|o| lt + 4 + o + 3)
                .ok_or_else(|| "HTML: незакрытый комментарий".to_string())?;
            out.push_str(&text[lt..end]);
            pos = end;
            continue;
        }
        if text[lt..].starts_with("<!") || text[lt..].starts_with("<?") {
            let end = text[lt..]
                .find('>')
                .map(|o| lt + o + 1)
                .ok_or_else(|| "HTML: незакрытая декларация".to_string())?;
            out.push_str(&text[lt..end]);
            pos = end;
            continue;
        }
        if text[lt..].starts_with("</") {
            let end = text[lt..]
                .find('>')
                .map(|o| lt + o + 1)
                .ok_or_else(|| "HTML: незакрытый конечный тег".to_string())?;
            let name = text[lt + 2..end - 1].trim().to_ascii_lowercase();
            if name == "br" {
                pos = end;
                continue;
            }
            if let Some(idx) = stack.iter().rposition(|n| *n == name) {
                while stack.len() > idx {
                    let popped = stack.pop().expect("stack");
                    out.push_str("</");
                    out.push_str(&popped);
                    out.push('>');
                }
            }
            pos = end;
            continue;
        }
        // Начальный тег: ищем '>' с учётом кавычек в атрибутах.
        let mut i = lt + 1;
        let mut quote: Option<u8> = None;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = quote {
                if b == q {
                    quote = None;
                }
            } else if b == b'"' || b == b'\'' {
                quote = Some(b);
            } else if b == b'>' {
                break;
            }
            i += 1;
        }
        if i >= bytes.len() {
            return Err("HTML: незакрытый начальный тег".into());
        }
        let inner = text[lt + 1..i].trim_end();
        let inner = inner.strip_suffix('/').unwrap_or(inner).trim();
        let (name, rest) = split_html_tag_name(inner);
        let name = name.to_ascii_lowercase();
        if name.is_empty() {
            return Err("HTML: пустое имя тега".into());
        }
        let attrs = normalize_html_attrs(rest)?;
        if name == "br" {
            out.push_str("<br>");
            pos = i + 1;
            continue;
        }
        if is_html_void_tag(&name) {
            out.push('<');
            out.push_str(&name);
            out.push_str(&attrs);
            out.push_str("></");
            out.push_str(&name);
            out.push('>');
            pos = i + 1;
            continue;
        }
        out.push('<');
        out.push_str(&name);
        out.push_str(&attrs);
        out.push('>');
        pos = i + 1;
        if matches!(name.as_str(), "script" | "style") {
            let close_pos = find_html_close_tag(text, pos, &name)
                .ok_or_else(|| format!("HTML: незакрытый тег {name}"))?;
            let gt = text[close_pos..]
                .find('>')
                .map(|o| close_pos + o)
                .ok_or_else(|| format!("HTML: незакрытый тег {name}"))?;
            out.push_str(&text[pos..close_pos]);
            out.push_str("</");
            out.push_str(&name);
            out.push('>');
            pos = gt + 1;
            continue;
        }
        stack.push(name);
    }
    while let Some(name) = stack.pop() {
        out.push_str("</");
        out.push_str(&name);
        out.push('>');
    }
    let mut bytes = Vec::with_capacity(out.len() + 3);
    bytes.extend_from_slice(&[0xef, 0xbb, 0xbf]);
    bytes.extend_from_slice(out.as_bytes());
    Ok(bytes)
}

/// Ищет `</{name}` без учёта ASCII-регистра за один проход по байтам,
/// не копируя и не lower-case-я остаток документа.
fn find_html_close_tag(text: &str, from: usize, name: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let name = name.as_bytes();
    if name.is_empty() {
        return None;
    }
    let mut i = from;
    while i + 2 + name.len() <= bytes.len() {
        if bytes[i] == b'<'
            && bytes[i + 1] == b'/'
            && bytes[i + 2..i + 2 + name.len()]
                .iter()
                .zip(name)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
        {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn split_html_tag_name(inner: &str) -> (&str, &str) {
    let end = inner
        .find(|c: char| c.is_whitespace())
        .unwrap_or(inner.len());
    (&inner[..end], &inner[end..])
}

fn is_html_void_tag(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn normalize_html_attrs(rest: &str) -> Result<String, String> {
    let mut out = String::new();
    let bytes = rest.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let start = pos;
        while pos < bytes.len() && !bytes[pos].is_ascii_whitespace() && bytes[pos] != b'=' {
            pos += 1;
        }
        if pos == start {
            return Err(format!("HTML: некорректный атрибут в '{rest}'"));
        }
        let name = rest[start..pos].to_ascii_lowercase();
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        out.push(' ');
        out.push_str(&name);
        if pos < bytes.len() && bytes[pos] == b'=' {
            pos += 1;
            while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if pos >= bytes.len() {
                return Err(format!("HTML: пустое значение атрибута '{name}'"));
            }
            let value = if bytes[pos] == b'"' || bytes[pos] == b'\'' {
                let q = bytes[pos];
                pos += 1;
                let vstart = pos;
                while pos < bytes.len() && bytes[pos] != q {
                    pos += 1;
                }
                if pos >= bytes.len() {
                    return Err(format!("HTML: незакрытая кавычка атрибута '{name}'"));
                }
                let v = &rest[vstart..pos];
                pos += 1;
                v.to_string()
            } else {
                let vstart = pos;
                while pos < bytes.len() && !bytes[pos].is_ascii_whitespace() {
                    pos += 1;
                }
                rest[vstart..pos].to_string()
            };
            let escaped = value.replace('"', "&quot;");
            out.push_str("=\"");
            out.push_str(&escaped);
            out.push('"');
        }
    }
    Ok(out)
}

fn flat_uuid_group(class: &str, uuids: &[String]) -> Node {
    let mut group = vec![Node::atom(class), Node::atom(uuids.len().to_string())];
    for u in uuids {
        group.push(Node::atom(u.clone()));
    }
    Node::List(group)
}

fn item_group(class: &str, items: Vec<Node>) -> Node {
    let mut group = vec![Node::atom(class), Node::atom(items.len().to_string())];
    group.extend(items);
    Node::List(group)
}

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
    aux_form_uuid: &str,
    dcs_template: Option<&TemplateDef>,
    forms: &[FormDef],
    attributes: &[AttributeDef],
    tabular_sections: &[TabularSectionDef],
    templates: &[TemplateDef],
    is_report: bool,
    profile: &PlatformProfile,
) -> Node {
    let name_block = meta_name_block(object_id, name, synonym, comment);
    let platform_code = profile.layout.platform_version.parse::<u32>().unwrap_or(0);
    let report_inner_version = if platform_code >= 80501 { "5" } else { "4" };
    let mut inner4 = vec![
        Node::atom(if is_report { report_inner_version } else { "4" }),
        Node::atom(type_id.to_string()),
        Node::atom(value_id.to_string()),
        Node::List(vec![Node::atom("0"), name_block]),
        Node::atom(default_form_uuid.to_string()),
    ];
    if is_report {
        inner4.push(Node::atom(
            dcs_template
                .map(|t| t.uuid.as_str())
                .unwrap_or(ZERO_UUID)
                .to_string(),
        ));
        for _ in 0..4 {
            inner4.push(Node::atom(ZERO_UUID));
        }
        inner4.push(Node::string(""));
        inner4.push(Node::atom(aux_form_uuid.to_string()));
        inner4.push(Node::atom(ZERO_UUID));
        if platform_code >= 80501 {
            inner4.push(Node::atom(ZERO_UUID));
        }
    } else {
        inner4.push(Node::string(""));
        inner4.push(Node::atom(aux_form_uuid.to_string()));
    }
    let inner4 = Node::List(inner4);
    let form_class = if is_report {
        CLASS_REPORT_FORM
    } else {
        CLASS_FORM
    };
    let form_group = flat_uuid_group(
        form_class,
        &forms.iter().map(|f| f.uuid.clone()).collect::<Vec<_>>(),
    );
    let template_group = flat_uuid_group(
        CLASS_TEMPLATE,
        &templates.iter().map(|t| t.uuid.clone()).collect::<Vec<_>>(),
    );
    let attr_class = if is_report {
        CLASS_REPORT_ATTR
    } else {
        CLASS_ATTR
    };
    let attr_group = item_group(attr_class, attributes.iter().map(attribute_item).collect());
    let ts_class = if is_report { CLASS_REPORT_TS } else { CLASS_TS };
    let ts_attr_class = if is_report {
        CLASS_REPORT_TS_ATTR
    } else {
        CLASS_TS_ATTR
    };
    let ts_items: Vec<Node> = tabular_sections
        .iter()
        .map(|ts| {
            let main = Node::List(vec![
                Node::atom("11"),
                Node::atom(ts.type_id.clone()),
                Node::atom(ts.value_id.clone()),
                Node::atom(ts.row_type_id.clone()),
                Node::atom(ts.row_value_id.clone()),
                Node::List(vec![
                    Node::atom("0"),
                    meta_name_block(&ts.uuid, &ts.name, &ts.synonym, &ts.comment),
                ]),
                Node::atom(ts.fill_checking.clone()),
                Node::List(vec![Node::atom("0")]),
                form::lstr_meta(&ts.tooltip),
            ]);
            let subgroup = item_group(
                ts_attr_class,
                ts.attributes.iter().map(attribute_item).collect(),
            );
            Node::List(vec![
                Node::List(vec![Node::atom("0"), main]),
                Node::atom("1"),
                subgroup,
            ])
        })
        .collect();
    let ts_group = item_group(ts_class, ts_items);
    let inner = if is_report {
        Node::List(vec![
            Node::atom("1"),
            inner4,
            Node::atom("4"),
            template_group,
            attr_group,
            form_group,
            ts_group,
        ])
    } else {
        Node::List(vec![
            Node::atom("1"),
            inner4,
            Node::atom("4"),
            ts_group,
            template_group,
            form_group,
            attr_group,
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

#[allow(clippy::too_many_arguments)]
fn build_copyinfo(
    object_id: &str,
    name: &str,
    type_id: &str,
    default_form_uuid: &str,
    aux_form_uuid: &str,
    forms: &[FormDef],
    is_report: bool,
    dcs_template: Option<&TemplateDef>,
    templates: &[TemplateDef],
    meta: &MetaCtx,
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
    let is_referenced = |f: &FormDef| {
        f.uuid == default_form_uuid || (aux_form_uuid != ZERO_UUID && f.uuid == aux_form_uuid)
    };
    let has_managed = forms
        .iter()
        .any(|f| matches!(f.payload, FormPayload::Managed(_)));
    let mut pairs: Vec<(String, Node)> = Vec::new();
    if has_managed {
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
    }
    for f in forms.iter().filter(|f| is_referenced(f)) {
        let uuid = &f.uuid;
        let fname = &f.name;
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
    if let Some(tpl) = dcs_template {
        pairs.push((
            tpl.uuid.clone(),
            Node::List(vec![
                Node::atom(tpl.uuid.clone()),
                Node::atom(tpl.uuid.clone()),
                Node::atom("1"),
                Node::List(vec![
                    Node::atom(CLASS_TEMPLATE),
                    Node::string(tpl.name.clone()),
                ]),
            ]),
        ));
    }
    for tpl in templates
        .iter()
        .filter(|t| t.kind == TemplateKind::HtmlDocument)
    {
        pairs.push((
            tpl.uuid.clone(),
            Node::List(vec![
                Node::atom(tpl.uuid.clone()),
                Node::atom(tpl.uuid.clone()),
                Node::atom("1"),
                Node::List(vec![
                    Node::atom(CLASS_TEMPLATE),
                    Node::string(tpl.name.clone()),
                ]),
            ]),
        ));
    }
    let mut seen_refs = std::collections::HashSet::new();
    for f in forms.iter().filter(|f| is_referenced(f)) {
        for mr in &f.metadata_refs {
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
    for mr in &meta.metadata_refs {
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
    pairs.sort_by_key(|a| a.0.to_lowercase());
    let mut names = vec![Node::atom(pairs.len().to_string())];
    for (_, p) in pairs {
        names.push(p);
    }
    let mut type_pairs: Vec<(String, String, String)> = Vec::new();
    if has_managed {
        type_pairs.push((type_id.to_string(), object_id.to_string(), "0".to_string()));
    }
    for f in forms.iter().filter(|f| is_referenced(f)) {
        for tr in &f.type_refs {
            if !type_pairs.iter().any(|(tid, _, _)| tid == &tr.0) {
                type_pairs.push(tr.clone());
            }
        }
    }
    for tr in &meta.type_refs {
        if !type_pairs.iter().any(|(tid, _, _)| tid == &tr.0) {
            type_pairs.push(tr.clone());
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
    for f in forms.iter().filter(|f| is_referenced(f)) {
        for cid in &f.columns {
            cols.push(Node::List(vec![
                Node::List(vec![Node::atom(cid.clone())]),
                Node::atom(CLASS_VALUE_TABLE),
                Node::List(vec![Node::atom(cid.clone())]),
            ]));
        }
        for cid in &f.value_list_columns {
            cols.push(Node::List(vec![
                Node::List(vec![Node::atom(cid.clone())]),
                Node::atom("4772b3b4-f4a3-49c0-a1a5-8cb5961511a3"),
                Node::List(vec![Node::atom(cid.clone())]),
            ]));
        }
        for (cid, clsid) in &f.linked_columns {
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
            form_type: FormType::Managed,
            include_help_in_contents: false,
            use_purposes: vec![
                UsePurpose::PlatformApplication,
                UsePurpose::MobilePlatformApplication,
            ],
            extended_presentation: Vec::new(),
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
            form_type: FormType::Managed,
            include_help_in_contents: false,
            use_purposes: vec![
                UsePurpose::PlatformApplication,
                UsePurpose::MobilePlatformApplication,
            ],
            extended_presentation: Vec::new(),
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

    fn build_edited_fixture(
        stem: &str,
        ext: &str,
        edit: impl FnOnce(&str) -> String,
    ) -> Result<Vec<u8>, String> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("onec-epf-meta-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src_dir = fixture(stem);
        let dst_dir = dir.join(stem);
        if src_dir.is_dir() {
            copy_dir_all(&src_dir, &dst_dir);
        }
        let xml = std::fs::read_to_string(fixture(&format!("{stem}.xml"))).unwrap();
        let xml = edit(&xml);
        let has_object_gen = xml.contains("GeneratedType") && xml.contains("category=\"Object\"");
        let xml_path = dir.join(format!("{stem}.xml"));
        std::fs::write(&xml_path, xml).unwrap();
        let bundle = fixture_bundle();
        let res = build_epf_bytes(&xml_path, bundle.as_ref());
        if let Ok(built) = &res {
            let entries = container::read_container(built).unwrap();
            let golden = container::read_epf(&fixture(&format!("{stem}.{ext}"))).unwrap();
            assert_eq!(
                entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
                golden.iter().map(|e| e.name.as_str()).collect::<Vec<_>>()
            );
            if has_object_gen {
                // Запись root-заголовка с фиксированными UUID должна совпасть.
                let root_name = "11111111-1111-4111-8111-111111111111";
                let ours = entries.iter().find(|e| e.name == root_name).unwrap();
                let gold = golden.iter().find(|e| e.name == root_name).unwrap();
                assert_eq!(parse_brace(&ours.data), parse_brace(&gold.data));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        res
    }

    fn build_with_tree_edit(stem: &str, edit_dir: impl FnOnce(&Path)) -> Result<Vec<u8>, String> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "onec-epf-meta-tree-test-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src_dir = fixture(stem);
        let dst_dir = dir.join(stem);
        copy_dir_all(&src_dir, &dst_dir);
        edit_dir(&dst_dir);
        let xml_path = dir.join(format!("{stem}.xml"));
        std::fs::copy(fixture(&format!("{stem}.xml")), &xml_path).unwrap();
        let bundle = fixture_bundle();
        let res = build_epf_bytes(&xml_path, bundle.as_ref());
        let _ = std::fs::remove_dir_all(&dir);
        res
    }

    fn replace_in_file(path: &Path, old: &str, new: &str) {
        let text = std::fs::read_to_string(path).unwrap();
        assert!(
            text.contains(old),
            "{}: нет фрагмента {old}",
            path.display()
        );
        std::fs::write(path, text.replacen(old, new, 1)).unwrap();
    }

    #[test]
    fn rejects_unsupported_ordinary_forms_and_descriptor_props() {
        const ORD: &str = "Forms/СообщениеОбОбычномИнтерфейсе";
        const STEM: &str = "OracleMetaOrdinaryDefaultForm";

        let err = build_with_tree_edit(STEM, |dir| {
            std::fs::remove_file(dir.join(ORD).join("Ext/Form.bin")).unwrap();
        })
        .unwrap_err();
        assert!(
            err.contains("обычная форма") && err.contains("Form.bin"),
            "{err}"
        );

        for bad in [
            b"not a container".to_vec(),
            vec![0xff, 0xff, 0xff, 0x7f, 0, 0, 0, 0],
        ] {
            let err = build_with_tree_edit(STEM, |dir| {
                std::fs::write(dir.join(ORD).join("Ext/Form.bin"), &bad).unwrap();
            })
            .unwrap_err();
            assert!(
                err.contains("обычная форма") && err.contains("битый Form.bin"),
                "{err}"
            );
        }

        let err = build_with_tree_edit(STEM, |dir| {
            let bin = std::fs::read(dir.join(ORD).join("Ext/Form.bin")).unwrap();
            let entries = container::read_raw_container(&bin).unwrap();
            let swapped =
                container::write_module_container(&[entries[1].clone(), entries[0].clone()]);
            std::fs::write(dir.join(ORD).join("Ext/Form.bin"), swapped).unwrap();
        })
        .unwrap_err();
        assert!(err.contains("[form,module]"), "{err}");

        for (rel, what) in [
            (format!("{ORD}/Ext/Form/Module.bsl"), "Module.bsl"),
            (format!("{ORD}/Ext/Form.xml"), "Form.xml"),
        ] {
            let err = build_with_tree_edit(STEM, |dir| {
                let p = dir.join(&rel);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, "").unwrap();
            })
            .unwrap_err();
            assert!(
                err.contains("обычная форма") && err.contains(what),
                "{what}: {err}"
            );
        }

        let desc = format!("{ORD}.xml");
        let cases: Vec<(String, String, Vec<&str>)> = vec![
            (
                "<FormType>Ordinary</FormType>".into(),
                "<FormType>Unknown</FormType>".into(),
                vec!["FormType", "Unknown"],
            ),
            (
                "<FormType>Ordinary</FormType>".into(),
                "".into(),
                vec!["нет FormType"],
            ),
            (
                ">PlatformApplication<".into(),
                ">UnknownPurpose<".into(),
                vec!["UsePurposes", "UnknownPurpose"],
            ),
            (
                r#"<v8:Value xsi:type="app:ApplicationUsePurpose">PlatformApplication</v8:Value>"#
                    .into(),
                "<v8:Value>PlatformApplication</v8:Value>".into(),
                vec!["xsi:type"],
            ),
            (
                "<IncludeHelpInContents>false</IncludeHelpInContents>".into(),
                "<IncludeHelpInContents>maybe</IncludeHelpInContents>".into(),
                vec!["IncludeHelpInContents", "булево"],
            ),
            (
                "<ExtendedPresentation></ExtendedPresentation>".into(),
                "<ExtendedPresentation>текст</ExtendedPresentation>".into(),
                vec!["ExtendedPresentation", "локализованная строка"],
            ),
            (
                "</Properties>".into(),
                "<Unknown/></Properties>".into(),
                vec!["Unknown", "не поддержано"],
            ),
        ];
        for (old, new, expected) in cases {
            let err = build_with_tree_edit(STEM, |dir| {
                replace_in_file(&dir.join(&desc), &old, &new);
            })
            .unwrap_err();
            for needle in expected {
                assert!(err.contains(needle), "{old} -> {new}: {err}");
            }
        }
    }

    #[test]
    fn rejects_command_standard_command_and_unknown_child_objects() {
        for (extra, expected) in [
            (
                r#"<Command uuid="99999999-9999-4999-8999-999999999991"><Properties><Name>К1</Name></Properties></Command>"#,
                "Command",
            ),
            (
                "<StandardCommand>StandardCommand.OpenByValue</StandardCommand>",
                "StandardCommand",
            ),
            ("<SomeUnknown/>", "SomeUnknown"),
        ] {
            let err = build_edited_fixture("Oracle449Nested", "epf", |xml| {
                xml.replacen(
                    "<Form>Форма</Form>",
                    &format!("<Form>Форма</Form>{extra}"),
                    1,
                )
            })
            .unwrap_err();
            assert!(err.contains(expected), "{expected}: {err}");
            if matches!(expected, "Command" | "StandardCommand") {
                assert!(err.contains("не является подчинённым"), "{err}");
            }
        }
    }

    #[test]
    fn rejects_root_properties_rejected_by_platform() {
        for (prop, value) in [
            ("IncludeHelpInContents", "true"),
            ("ExtendedPresentation", ""),
            ("Explanation", ""),
            ("UsePurposes", ""),
            ("UseStandardCommands", "false"),
        ] {
            let err = build_edited_fixture("Oracle449Nested", "epf", |xml| {
                let ins = format!("<{prop}>{value}</{prop}>");
                xml.replacen("</Properties>", &format!("{ins}</Properties>"), 1)
            })
            .unwrap_err();
            assert!(
                err.contains(prop) && err.contains("отвергается платформой"),
                "{prop}: {err}"
            );
        }
    }

    #[test]
    fn rejects_unsupported_attributes_and_tabular_sections() {
        let err = build_edited_fixture("OracleMetaAttr", "epf", |xml| {
            xml.replacen(
                "<v8:Type>xs:string</v8:Type>",
                "<v8:Type>xs:int</v8:Type>",
                1,
            )
        })
        .unwrap_err();
        assert!(
            err.contains("xs:int") && err.contains("не поддержан"),
            "{err}"
        );

        let err = build_edited_fixture("OracleMetaAttr", "epf", |xml| {
            xml.replacen(
                "<Name>РеквизитСтрока</Name>",
                "<Name>РеквизитСтрока</Name><Unknown/>",
                1,
            )
        })
        .unwrap_err();
        assert!(
            err.contains("Unknown") && err.contains("не поддержано"),
            "{err}"
        );

        let err = build_edited_fixture("OracleMetaTabularSection", "epf", |xml| {
            let start = xml.find("<InternalInfo>").unwrap();
            let end = xml.find("</InternalInfo>").unwrap() + "</InternalInfo>".len();
            format!("{}{}", &xml[..start], &xml[end..])
        })
        .unwrap_err();
        assert!(err.contains("InternalInfo"), "{err}");

        let err = build_edited_fixture("OracleMetaTabularSection", "epf", |xml| {
            xml.replacen(
                "<Name>Таблица</Name>",
                "<Name>Таблица</Name><Use>true</Use>",
                1,
            )
        })
        .unwrap_err();
        assert!(
            err.contains("Use") && err.contains("не допускается"),
            "{err}"
        );
    }

    #[test]
    fn rejects_duplicate_object_generated_type_and_supports_missing() {
        let err = build_edited_fixture("Oracle449Nested", "epf", |xml| {
            let start = xml.find("<xr:GeneratedType").unwrap();
            let end = xml.find("</xr:GeneratedType>").unwrap() + "</xr:GeneratedType>".len();
            let generated_type = &xml[start..end];
            format!("{}{}{}", &xml[..end], generated_type, &xml[end..])
        })
        .unwrap_err();
        assert!(err.contains("дублирующийся GeneratedType"), "{err}");

        // Отсутствие Object GeneratedType: платформа генерирует TypeId/ValueId;
        // инструмент делает то же (случайные gen_uuid, как в versions).
        let built = build_edited_fixture("Oracle449Nested", "epf", |xml| {
            let start = xml.find("<xr:GeneratedType").unwrap();
            let end = xml.find("</xr:GeneratedType>").unwrap() + "</xr:GeneratedType>".len();
            format!("{}{}", &xml[..start], &xml[end..])
        })
        .unwrap();
        let entries = container::read_container(&built).unwrap();
        let root = parse_brace(
            &entries
                .iter()
                .find(|e| e.name == "11111111-1111-4111-8111-111111111111")
                .unwrap()
                .data,
        );
        let inner4 = root.as_list().unwrap()[3].as_list().unwrap()[1]
            .as_list()
            .unwrap()[1]
            .as_list()
            .unwrap();
        let type_id = inner4[1].clone();
        let value_id = inner4[2].clone();
        let uuid_like = |n: &Node| matches!(n, Node::Atom(s) if s.len() == 36 && s != ZERO_UUID && s.contains('-'));
        assert!(uuid_like(&type_id), "{type_id:?}");
        assert!(uuid_like(&value_id), "{value_id:?}");
        let copyinfo = parse_brace(&entries.iter().find(|e| e.name == "copyinfo").unwrap().data);
        let gen_type = &copyinfo.as_list().unwrap()[2];
        let first_pair = &gen_type.as_list().unwrap()[1];
        assert_eq!(first_pair.as_list().unwrap()[0], type_id);
    }

    #[test]
    fn rejects_ext_main_dcs_variant_and_bad_dcs_refs() {
        let err = build_edited_fixture("OracleMetaReportDcs", "erf", |xml| {
            xml.replace(
                "ExternalReport.erf_dcs_tpl.Template.ОсновнаяСхемаКомпоновкиДанных",
                "ExternalReport.erf_dcs_tpl.MainDataCompositionSchema",
            )
        })
        .unwrap_err();
        assert!(
            err.contains("Ext/MainDataCompositionSchema.xml") && err.contains("Template"),
            "{err}"
        );
    }

    #[test]
    fn meta_fixtures_build_on_profiles_851_and_854() {
        use crate::bundle::ProfileSelector;
        let combined =
            crate::bundle::load_process(fixture("platform-range-8.3.20-8.5.v8fb")).unwrap();
        for platform in ["8.5.1", "8.5.4"] {
            let profile = combined
                .resolve(&ProfileSelector::new().platform(platform))
                .unwrap();
            for (stem, ext) in [
                ("OracleMetaAttr", "epf"),
                ("OracleMetaAttrTypes", "epf"),
                ("OracleMetaTabularSection", "epf"),
                ("OracleMetaTemplateText", "epf"),
                ("OracleMetaTemplateBin", "epf"),
                ("OracleMetaTemplateMxl", "epf"),
                ("OracleMetaAuxForm", "epf"),
                ("OracleMetaReportAttr", "erf"),
                ("OracleMetaReportTabularSection", "erf"),
                ("OracleMetaReportAuxForm", "erf"),
                ("OracleMetaReportDcs", "erf"),
                ("OracleMetaOrdinaryForm", "epf"),
                ("OracleMetaOrdinaryDefaultForm", "epf"),
                ("OracleMetaOrdinaryReport", "erf"),
            ] {
                let built = build_epf_bytes(&fixture(&format!("{stem}.xml")), profile).unwrap();
                let ours = container::read_container(&built).unwrap();
                let golden = container::read_epf(&fixture(&format!("{stem}.{ext}"))).unwrap();
                assert_eq!(
                    ours.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
                    golden.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
                    "{stem} на {platform}: имена записей"
                );
                let root_name = "11111111-1111-4111-8111-111111111111";
                let o = ours.iter().find(|e| e.name == root_name).unwrap();
                let g = golden.iter().find(|e| e.name == root_name).unwrap();
                let ours_root = parse_brace(&o.data);
                let golden_root = parse_brace(&g.data);
                if ext == "erf" && platform.starts_with("8.5") {
                    // У ERF 8.5 inner4 — версия 5 (14 элементов) вместо
                    // версии 4 (13 элементов) у golden 8.3.20.
                    let mut normalized = ours_root.clone();
                    {
                        let inner4 = normalized.as_list_mut().unwrap()[3].as_list_mut().unwrap()[1]
                            .as_list_mut()
                            .unwrap()[1]
                            .as_list_mut()
                            .unwrap();
                        assert_eq!(inner4.len(), 14, "{stem} на {platform}: inner4");
                        assert_eq!(inner4[0], Node::atom("5"));
                        assert_eq!(inner4[13], Node::atom(ZERO_UUID));
                        inner4[0] = Node::atom("4");
                        inner4.pop();
                    }
                    assert_eq!(
                        normalized, golden_root,
                        "{stem} на {platform}: root-заголовок метаданных (inner4 v5 → v4)"
                    );
                } else {
                    assert_eq!(
                        ours_root, golden_root,
                        "{stem} на {platform}: root-заголовок метаданных"
                    );
                }
            }
        }
    }

    #[test]
    fn builds_meta_fixtures_equivalent_to_golden_8320() {
        let bundle = fixture_bundle();
        for (stem, ext) in [
            ("OracleMetaAttr", "epf"),
            ("OracleMetaAttrTypes", "epf"),
            ("OracleMetaTabularSection", "epf"),
            ("OracleMetaTabularSectionDp", "epf"),
            ("OracleMetaTemplateText", "epf"),
            ("OracleMetaTemplateBin", "epf"),
            ("OracleMetaTemplateMxl", "epf"),
            ("OracleMetaAuxForm", "epf"),
            ("OracleMetaReportAttr", "erf"),
            ("OracleMetaReportTabularSection", "erf"),
            ("OracleMetaReportAuxForm", "erf"),
            ("OracleMetaReportDcs", "erf"),
            ("OracleMetaOrdinaryForm", "epf"),
            ("OracleMetaOrdinaryDefaultForm", "epf"),
            ("OracleMetaOrdinaryReport", "erf"),
        ] {
            let built = build_epf_bytes(&fixture(&format!("{stem}.xml")), bundle.as_ref()).unwrap();
            let ours = container::read_container(&built).unwrap();
            let golden = container::read_epf(&fixture(&format!("{stem}.{ext}"))).unwrap();
            assert_meta_equivalent(stem, &ours, &golden);
        }
    }

    fn assert_meta_equivalent(stem: &str, ours: &[container::Entry], golden: &[container::Entry]) {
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
                assert_eq!(gn.as_list().unwrap().len(), on.as_list().unwrap().len());
                let gl = gn.as_list().unwrap();
                let ol = on.as_list().unwrap();
                for (a, b) in gl.iter().zip(ol) {
                    if matches!(a, Node::Str(_)) {
                        assert_eq!(a, b, "{stem}: versions: строковые имена");
                    }
                }
            } else if g.data.starts_with(&[0xff, 0xff, 0xff, 0x7f]) {
                let gi = container::read_raw_container(&g.data).unwrap();
                let oi = container::read_raw_container(o).unwrap();
                assert_eq!(gi.len(), oi.len(), "{stem}: {}", g.name);
                for (a, b) in gi.iter().zip(oi.iter()) {
                    assert_eq!(a.name, b.name, "{stem}: {}", g.name);
                    assert_eq!(a.data, b.data, "{stem}: {}", g.name);
                }
            } else if g.data.starts_with(b"MOXCEL\0") {
                assert_eq!(o.as_slice(), g.data.as_slice(), "{stem}: MXL {}", g.name);
            } else if o.starts_with(&[0xef, 0xbb, 0xbf]) && o.get(3) == Some(&b'<') {
                // DCS: платформа в golden упаковывает XML во внутренний
                // 3-частный конверт; инструмент пишет исходный DCS XML с BOM.
                let os = std::str::from_utf8(o).unwrap();
                assert!(
                    os.contains("<DataCompositionSchema"),
                    "{stem}: DCS XML в .0"
                );
                let gs = String::from_utf8_lossy(&g.data);
                assert!(gs.contains("SchemaFile") && gs.contains("dataCompositionSchema"));
            } else if g.data.starts_with(&[0xef, 0xbb, 0xbf]) && g.data.get(3) == Some(&b'{') {
                let gn = parse_brace(&g.data);
                let on = parse_brace(o);
                if gn != on {
                    let mut path = String::new();
                    first_node_diff(&gn, &on, &mut path);
                    panic!("{stem}: {} отличается: {path}", g.name);
                }
            } else {
                // Текстовый макет (Template.txt) — raw-байты.
                assert_eq!(o.as_slice(), g.data.as_slice(), "{stem}: {}", g.name);
            }
        }
        let _ = stem;
    }

    fn first_node_diff(golden: &Node, ours: &Node, path: &mut String) {
        match (golden, ours) {
            (Node::List(gl), Node::List(ol)) => {
                if gl.len() != ol.len() {
                    path.push_str(&format!(" len {} vs {}", gl.len(), ol.len()));
                    return;
                }
                for (i, (a, b)) in gl.iter().zip(ol).enumerate() {
                    let before = path.len();
                    path.push_str(&format!("[{i}]"));
                    if a != b {
                        first_node_diff(a, b, path);
                        if path.len() > before + 8 {
                            return;
                        }
                    }
                    path.truncate(before);
                }
            }
            _ => {
                path.push_str(&format!(" golden={golden:?} ours={ours:?}"));
            }
        }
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

    #[test]
    fn html_script_style_canonicalization_is_linear() {
        // M3: поиск закрывающего тега script/style не должен делать
        // O(k*n) lowercase всего остатка документа.
        let mut html = String::from("<html><body>");
        for i in 0..8000 {
            html.push_str(&format!(
                "<SCRIPT>var x{i} = '<b>';</ScRiPt><style>.a{i} {{ color: #fff; }}</STYLE>"
            ));
        }
        html.push_str("</body></html>");
        let start = std::time::Instant::now();
        let out = canonicalize_html_document(html.as_bytes()).unwrap();
        let elapsed = start.elapsed();
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "HTML-канонизация квадратична: {elapsed:?}"
        );
        let text = std::str::from_utf8(&out[3..]).unwrap();
        assert!(text.starts_with("<html><body>"), "{text:.80}");
        assert!(!text.contains("<SCRIPT"), "<SCRIPT должен быть lower-case");
        assert!(
            !text.contains("</ScRiPt"),
            "закрывающий тег должен быть lower-case"
        );
        assert!(text.contains("<script>var x0 = '<b>';</script>"));
        assert!(text.contains("<style>.a0 { color: #fff; }</style>"));
        assert!(text.ends_with("</body></html>"));
        // Контроль: незакрытый script — ошибка fail-closed.
        let err = canonicalize_html_document(b"<script>x").unwrap_err();
        assert!(err.contains("незакрытый тег script"), "{err}");
        // Контроль: обычный документ с комментарием и декларацией не изменился.
        let basic =
            canonicalize_html_document(b"<!DOCTYPE html><!-- c --><p class=\"A\">x</p>").unwrap();
        assert_eq!(
            std::str::from_utf8(&basic[3..]).unwrap(),
            "<!DOCTYPE html><!-- c --><p class=\"A\">x</p>"
        );
    }
}
