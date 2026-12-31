//! Niri lädt die Clip-Taste über einen optionalen Include. Die Hauptdatei bleibt unverändert.
use crate::{hypr, ipc};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const INCLUDE: &str = r#"include optional=true "hindsight-clip.kdl""#;
const HEADER: &str = "// Von Hindsight verwaltet\n";

pub fn active() -> bool {
    std::env::var_os("NIRI_SOCKET").is_some()
}

fn config() -> PathBuf {
    std::env::var_os("NIRI_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::config_dir().with_file_name("niri").join("config.kdl"))
}

fn binding(key: &str, exe: &Path) -> Result<String, String> {
    let (mask, name) = hypr::split_key(key)?;
    let mut parts = Vec::new();
    for (bit, modifier) in [(64, "Super"), (4, "Ctrl"), (8, "Alt"), (1, "Shift")] {
        if mask & bit != 0 {
            parts.push(modifier);
        }
    }
    parts.push(&name);
    let key = parts.join("+");
    let path = exe
        .to_str()
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or("Ungültiger Programmpfad")?;
    let path = path.replace('\\', "\\\\").replace('"', "\\\"");
    Ok(format!(
        r#"{HEADER}binds {{
    "{key}" repeat=false hotkey-overlay-title="Hindsight: Clip speichern" {{ spawn "{path}" "save"; }}
}}
"#
    ))
}

fn install(main: &Path, contents: &str) -> Result<(), String> {
    let source = fs::read_to_string(main).map_err(|e| format!("{}: {e}", main.display()))?;
    if !source.lines().any(|line| line.trim() == INCLUDE) {
        return Err(format!("In {} ergänzen: {INCLUDE}", main.display()));
    }
    let file = main.with_file_name("hindsight-clip.kdl");
    match fs::read_to_string(&file) {
        Ok(old) if old == contents => return Ok(()),
        Ok(old) if !old.starts_with(HEADER) => return Err(format!("{} gehört nicht zu Hindsight", file.display())),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
        _ => {}
    }
    // Erst prüfen, dann atomar ersetzen, damit Niri nie eine halbe Bindung lädt.
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    let mut out = fs::File::create_new(&tmp).map_err(|e| e.to_string())?;
    let result = (|| {
        use std::io::Write;
        out.write_all(contents.as_bytes()).map_err(|e| e.to_string())?;
        let check = Command::new("niri")
            .args(["validate", "-c"])
            .arg(&tmp)
            .output()
            .map_err(|e| format!("niri validate: {e}"))?;
        if !check.status.success() {
            return Err("Niri akzeptiert die Clip-Taste nicht".into());
        }
        fs::rename(&tmp, &file).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub fn bind(key: &str, exe: &Path) -> Result<(), String> {
    install(&config(), &binding(key, exe)?)
}

pub fn unbind() {
    let file = config().with_file_name("hindsight-clip.kdl");
    if fs::read_to_string(&file).is_ok_and(|s| s.starts_with(HEADER)) {
        let _ = fs::remove_file(file);
    }
}

pub fn active_window() -> hypr::Window {
    let Some(socket) = std::env::var_os("NIRI_SOCKET") else {
        return hypr::Window::default();
    };
    let Ok(reply) = ipc::exchange::<serde_json::Value>(Path::new(&socket), r#""FocusedWindow""#, Duration::from_millis(300)) else {
        return hypr::Window::default();
    };
    let window = &reply["Ok"]["FocusedWindow"];
    hypr::Window {
        class: window["app_id"].as_str().unwrap_or_default().into(),
        title: window["title"].as_str().unwrap_or_default().into(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_and_spawn_arguments() {
        let text = binding("ALT + SUPER + CTRL + SHIFT + F7", Path::new("/my dir/a\"b")).unwrap();
        assert!(text.contains(r#""Super+Ctrl+Alt+Shift+F7" repeat=false"#));
        assert!(text.contains(r#"spawn "/my dir/a\"b" "save""#));
        assert!(binding("F7; spawn", Path::new("/bin/test")).is_err());
    }

    #[test]
    fn requires_opt_in_and_preserves_existing_files() {
        let dir = std::env::temp_dir().join(format!("hindsight-niri-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let main = dir.join("config.kdl");
        let file = dir.join("hindsight-clip.kdl");
        fs::write(&main, format!("// {INCLUDE}")).unwrap();
        assert!(install(&main, "test").is_err());
        assert!(!file.exists());
        fs::write(&main, INCLUDE).unwrap();
        fs::write(&file, "user").unwrap();
        assert!(install(&main, "test").is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "user");
        fs::remove_dir_all(dir).unwrap();
    }
}
