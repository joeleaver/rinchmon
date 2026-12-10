//! An app's name from its desktop entry: what the launcher shows.

use std::path::{Path, PathBuf};

use crate::source::Source;

/// The folders desktop entries are looked up in, in order: each data
/// folder's `applications/`, then each config folder's `autostart/`, by
/// the XDG base directory rules.
#[must_use]
pub fn desktop_dirs(source: &Source) -> Vec<PathBuf> {
    let var = |name| {
        std::env::var(name)
            .ok()
            .filter(|value: &String| !value.is_empty())
    };
    let home = var("HOME");
    let in_home = |rest: &str| home.as_ref().map(|home| format!("{home}/{rest}"));
    let data_home = var("XDG_DATA_HOME").or_else(|| in_home(".local/share"));
    let data_dirs = var("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let config_home = var("XDG_CONFIG_HOME").or_else(|| in_home(".config"));
    let config_dirs = var("XDG_CONFIG_DIRS").unwrap_or_else(|| "/etc/xdg".into());
    let data = data_home
        .iter()
        .map(String::as_str)
        .chain(data_dirs.split(':'))
        .map(|dir| (dir, "applications"));
    let config = config_home
        .iter()
        .map(String::as_str)
        .chain(config_dirs.split(':'))
        .map(|dir| (dir, "autostart"));
    data.chain(config)
        .filter(|(dir, _)| dir.starts_with('/'))
        .map(|(dir, sub)| source.host_path(dir).join(sub))
        .collect()
}

/// The name in the desktop entry `id` (`<id>.desktop`) in the first of
/// `dirs` that has one. Read once, when an app appears.
#[must_use]
pub fn lookup_name(dirs: &[PathBuf], id: &str) -> Option<String> {
    let file = format!("{id}.desktop");
    dirs.iter()
        .map(|dir| dir.join(&file))
        .find_map(|path| read_name(&path))
}

fn read_name(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    entry_name(&text).map(str::to_owned)
}

/// The untranslated `Name` of a desktop entry's `[Desktop Entry]` group.
#[must_use]
pub fn entry_name(text: &str) -> Option<&str> {
    let mut in_entry = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if in_entry
            && let Some(name) = line.strip_prefix("Name")
            && let Some(name) = name.trim_start().strip_prefix('=')
        {
            let name = name.trim();
            return (!name.is_empty()).then_some(name);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_is_the_entry_groups_untranslated_one() {
        let text = "[Desktop Action new]\nName=New Window\n\n[Desktop Entry]\n\
                    Name[de]=Konsole DE\nName=Konsole\nGenericName=Terminal\n";
        assert_eq!(entry_name(text), Some("Konsole"));
        assert_eq!(entry_name("[Desktop Entry]\nExec=x\n"), None);
        assert_eq!(entry_name("Name=Outside\n"), None);
    }

    #[test]
    fn entries_are_looked_up_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("a");
        let second = dir.path().join("b");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        std::fs::write(
            second.join("org.kde.dolphin.desktop"),
            "[Desktop Entry]\nName=Dolphin\n",
        )
        .unwrap();
        let dirs = [first, second];
        assert_eq!(
            lookup_name(&dirs, "org.kde.dolphin").as_deref(),
            Some("Dolphin")
        );
        assert_eq!(lookup_name(&dirs, "missing"), None);
    }
}
