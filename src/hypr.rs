//! Hyprland: Clip-Taste zur Laufzeit anmelden und das aktive Fenster lesen.
//! Die Config-Dateien des Benutzers bleiben unberührt.
use serde::Deserialize;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

fn dir() -> Option<PathBuf> {
    let sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("hypr").join(sig))
}

pub fn request(cmd: &str) -> Result<String, String> {
    let dir = dir().ok_or("Hyprland läuft nicht")?;
    let mut s = UnixStream::connect(dir.join(".socket.sock")).map_err(|e| format!("Hyprland: {e}"))?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok();
    s.write_all(cmd.as_bytes()).map_err(|e| e.to_string())?;
    let mut out = String::new();
    s.read_to_string(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

pub fn events() -> Option<UnixStream> {
    UnixStream::connect(dir()?.join(".socket2.sock")).ok()
}

#[derive(Deserialize, Default, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct Window {
    pub class: String,
    pub title: String,
    pub fullscreen: i32,
    pub content_type: String,
}

pub fn active_window() -> Window {
    request("j/activewindow")
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

impl Window {
    pub fn is_game(&self) -> bool {
        self.class.starts_with("steam_app_") || self.class == "gamescope" || self.content_type == "game" || self.fullscreen >= 2
    }
}

/// "ALT + F8" -> (Modmaske, "F8")
pub(crate) fn split_key(key: &str) -> Result<(u32, String), String> {
    let mut mask = 0;
    let mut parts: Vec<&str> = key.split('+').map(str::trim).collect();
    let last = parts.pop().unwrap_or_default();
    for p in parts {
        mask |= match p.to_uppercase().as_str() {
            "SHIFT" => 1,
            "CTRL" | "CONTROL" => 4,
            "ALT" => 8,
            "SUPER" => 64,
            _ => return Err(format!("Unbekannte Zusatztaste „{p}“")),
        };
    }
    if last.is_empty() || !last.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':') {
        return Err(format!("Ungültige Taste „{key}“"));
    }
    Ok((mask, last.to_string()))
}

#[derive(Deserialize)]
struct Bind {
    modmask: u32,
    key: String,
    #[serde(default)]
    description: String,
}

const DESC: &str = "Hindsight: Clip speichern";

pub fn unbind() {
    let _ = request("eval if HINDSIGHT_BIND then pcall(function() HINDSIGHT_BIND:unbind() end) HINDSIGHT_BIND = nil end");
}

pub fn bind(key: &str, command: &str) -> Result<(), String> {
    let (mask, name) = split_key(key)?;
    unbind();
    let binds: Vec<Bind> = serde_json::from_str(&request("j/binds")?).map_err(|e| format!("Hyprland-Tasten: {e}"))?;
    if binds
        .iter()
        .any(|b| b.modmask == mask && b.key.eq_ignore_ascii_case(&name) && b.description != DESC)
    {
        return Err(format!("{key} ist in Hyprland schon belegt"));
    }
    if command.contains("]==]") {
        return Err("Programmpfad nicht verwendbar".into());
    }
    let r = request(&format!(
        "eval HINDSIGHT_BIND = hl.bind(\"{key}\", hl.dsp.exec_cmd([==[{command}]==]), {{ locked = true, description = \"{DESC}\" }})"
    ))?;
    if r.trim() == "ok" {
        Ok(())
    } else {
        Err(format!("Hyprland: {}", r.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        assert_eq!(split_key("F8").unwrap(), (0, "F8".into()));
        assert_eq!(split_key("SUPER + ALT + F8").unwrap(), (72, "F8".into()));
        assert!(split_key("F8\") os.execute(\"x").is_err());
        assert!(split_key("").is_err());
        assert!(split_key("FOO + F8").is_err());
    }

    #[test]
    fn games() {
        let w = |class: &str, fullscreen| Window {
            class: class.into(),
            fullscreen,
            ..Window::default()
        };
        assert!(w("steam_app_230410", 0).is_game());
        assert!(w("minecraft", 2).is_game());
        assert!(!w("firefox", 1).is_game());
    }
}
