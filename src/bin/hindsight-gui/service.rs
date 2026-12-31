//! Dienst starten und beim Anmelden mitstarten lassen (systemd-Benutzerdienst).
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const UNIT: &str = "hindsight.service";

fn daemon_exe() -> PathBuf {
    std::env::current_exe()
        .ok()
        .map(|e| e.with_file_name("hindsight"))
        .filter(|p| p.exists())
        .unwrap_or_else(|| "hindsight".into())
}

fn systemctl(args: &[&str]) -> Result<(), String> {
    let o = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
    }
}

pub fn autostart() -> bool {
    systemctl(&["is-enabled", "--quiet", UNIT]).is_ok()
}

pub fn set_autostart(on: bool) -> Result<(), String> {
    if !on {
        return systemctl(&["disable", UNIT]);
    }
    let dir = hindsight::config_dir().with_file_name("systemd").join("user");
    let unit = format!(
        "[Unit]\nDescription=Hindsight Replay-Puffer\nPartOf=graphical-session.target\nAfter=graphical-session.target\n\n\
         [Service]\nExecStart=\"{}\" daemon\nRestart=on-failure\nRestartSec=3\n\n\
         [Install]\nWantedBy=graphical-session.target\n",
        daemon_exe().display()
    );
    std::fs::create_dir_all(&dir)
        .and_then(|_| std::fs::write(dir.join(UNIT), unit))
        .map_err(|e| e.to_string())?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", UNIT])
}

pub fn start() -> Result<(), String> {
    if autostart() {
        return systemctl(&["start", UNIT]);
    }
    let mut c = Command::new(daemon_exe());
    c.arg("daemon").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // Eigene Sitzung, damit der Dienst das Schließen des Fensters überlebt.
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = c.spawn().map_err(|e| format!("Dienst: {e}"))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}
