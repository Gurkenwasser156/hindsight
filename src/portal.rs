//! Globale Clip-Taste für KDE Plasma und GNOME. Die Sitzung gehört dem Dienst.
use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut, Shortcut};
use futures_util::StreamExt;
use std::error::Error;

const SAVE: &str = "save-clip";

fn supported(desktop: &str) -> bool {
    desktop
        .split(':')
        .any(|name| ["KDE", "GNOME", "Plasma"].iter().any(|d| d.eq_ignore_ascii_case(name)))
}

pub fn active() -> bool {
    !crate::niri::active() && std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| supported(&desktop))
}

fn trigger(key: &str) -> Option<String> {
    let (mask, name) = crate::hypr::split_key(key).ok()?;
    if name.contains(':') {
        return None;
    }
    let mut parts = Vec::new();
    for (bit, modifier) in [(64, "LOGO"), (4, "CTRL"), (8, "ALT"), (1, "SHIFT")] {
        if mask & bit != 0 {
            parts.push(modifier);
        }
    }
    parts.push(&name);
    Some(parts.join("+"))
}

fn binding_error(shortcuts: &[Shortcut]) -> Option<String> {
    (!shortcuts.iter().any(|s| s.id() == SAVE && !s.trigger_description().is_empty()))
        .then(|| "Keine Clip-Taste im Desktop eingerichtet".into())
}

pub type Configure = std::sync::mpsc::Sender<Result<(), String>>;

pub fn run(key: &str, configure: async_channel::Receiver<Configure>, status: impl Fn(Option<String>), save: impl Fn()) {
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => return status(Some(e.to_string())),
    };
    runtime.block_on(async {
        loop {
            let result = listen(key, &configure, &status, &save).await;
            let Err(e) = result else { return };
            status(Some(format!(
                "Desktop-Portal: {e}. Alternativ Tastenkürzel für hindsight save einrichten."
            )));
            // Nach Ablehnung erst auf ausdrücklichen Wunsch erneut anfragen.
            let Ok(reply) = configure.recv().await else { return };
            let _ = reply.send(Ok(()));
        }
    });
}

async fn listen(
    key: &str,
    configure: &async_channel::Receiver<Configure>,
    status: &impl Fn(Option<String>),
    save: &impl Fn(),
) -> Result<(), Box<dyn Error>> {
    // Eigene Verbindung pro Sitzung, damit ein erneuter Versuch keine alten Signale erhält.
    let bus = ashpd::zbus::Connection::session().await?;
    // Ältere Portale kennen die Registrierung für Anwendungen außerhalb einer Sandbox nicht.
    let _ = ashpd::register_host_app_with_connection(bus.clone(), "dev.hindsight.Hindsight".parse()?).await;
    let portal = GlobalShortcuts::with_connection(bus).await?;
    let session = portal.create_session(Default::default()).await?;
    let mut closed = session.receive_closed().await?;
    let mut activated = portal.receive_activated().await?;
    let mut changed = portal.receive_shortcuts_changed().await?;
    let existing = portal.list_shortcuts(&session, Default::default()).await?.response()?;
    if existing.shortcuts().iter().any(|s| s.id() == SAVE) {
        status(binding_error(existing.shortcuts()));
    } else {
        let shortcut = NewShortcut::new(SAVE, "Hindsight: Clip speichern").preferred_trigger(trigger(key).as_deref());
        let bound = portal
            .bind_shortcuts(&session, &[shortcut], None, Default::default())
            .await?
            .response()?;
        status(binding_error(bound.shortcuts()));
    }
    loop {
        tokio::select! {
            _ = closed.next() => return Err("Sitzung beendet".into()),
            event = activated.next() => {
                let Some(event) = event else { return Err("Verbindung beendet".into()) };
                if event.shortcut_id() == SAVE {
                    save();
                }
            }
            event = changed.next() => {
                let Some(event) = event else { return Err("Verbindung beendet".into()) };
                status(binding_error(event.shortcuts()));
            }
            request = configure.recv() => {
                let Ok(reply) = request else { return Ok(()) };
                let result = portal.configure_shortcuts(&session, None, Default::default()).await
                    .map_err(|_| "Bitte die Clip-Taste in den Systemeinstellungen ändern".to_string());
                let _ = reply.send(result);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktops() {
        assert!(supported("ubuntu:GNOME"));
        assert!(supported("KDE"));
        assert!(!supported("niri"));
        assert!(!supported("Hyprland"));
    }

    #[test]
    fn xdg_trigger() {
        assert_eq!(trigger("F7").as_deref(), Some("F7"));
        assert_eq!(trigger("SUPER + CTRL + ALT + SHIFT + a").as_deref(), Some("LOGO+CTRL+ALT+SHIFT+a"));
        assert_eq!(trigger("code:66"), None);
    }
}
