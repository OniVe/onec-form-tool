//! Безопасная склейка путей из имён, приходящих из XML.

use std::path::{Path, PathBuf};

/// Проверяет, что имя из XML является одиночным компонентом пути:
/// непустое, не `.`/`..`, без разделителей пути, диска, управляющих символов
/// и не абсолютный путь.
pub(crate) fn validate_path_name(name: &str, what: &str) -> Result<(), String> {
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
pub(crate) fn checked_join(
    root: &Path,
    components: &[&str],
    what: &str,
) -> Result<PathBuf, String> {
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
