//! Eine JSON-Zeile hin, eine zurück, über einen Unix-Socket.
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "cmd", rename_all = "lowercase")]
pub enum Request {
    Save {
        seconds: Option<u32>,
    },
    Status,
    /// Konfiguration neu einlesen.
    Reload,
    ConfigureShortcut,
    Start,
    Stop,
    Quit,
}

#[derive(Serialize, Deserialize, Debug, Default, Clone)]
pub struct Reply {
    pub ok: bool,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub path: Option<PathBuf>,
    #[serde(default)]
    pub status: Option<Status>,
}

#[derive(Serialize, Deserialize, Debug, Default, Clone)]
pub struct Status {
    pub recording: bool,
    /// Puffer ist eingeschaltet, auch wenn er gerade nicht läuft.
    pub wanted: bool,
    pub filled_seconds: u32,
    pub error: Option<String>,
    pub key_error: Option<String>,
}

pub fn socket_path() -> PathBuf {
    crate::runtime_dir().join("daemon.sock")
}

pub fn exchange<T: DeserializeOwned>(sock: &Path, line: &str, timeout: Duration) -> Result<T, String> {
    let mut s = UnixStream::connect(sock).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(timeout)).ok();
    s.write_all(format!("{line}\n").as_bytes()).map_err(|e| e.to_string())?;
    let mut out = String::new();
    BufReader::new(s).read_line(&mut out).map_err(|e| e.to_string())?;
    serde_json::from_str(&out).map_err(|e| format!("Unlesbare Antwort: {e}"))
}

/// `None`, wenn der Dienst nicht läuft.
pub fn send(req: &Request) -> Option<Reply> {
    if UnixStream::connect(socket_path()).is_err() {
        return None;
    }
    let line = serde_json::to_string(req).expect("Request ist immer JSON");
    Some(
        exchange(&socket_path(), &line, Duration::from_secs(90)).unwrap_or_else(|message| Reply {
            message,
            ..Reply::default()
        }),
    )
}
