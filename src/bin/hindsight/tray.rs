//! Das Tray gehört zum Dienst und bleibt auch ohne GTK-Fenster erreichbar.
use super::{Daemon, open_gui};
use hindsight::ipc::{self, Request, Status};
use ksni::{Icon, MenuItem, ToolTip, Tray, blocking::TrayMethods, menu::StandardItem};
use std::{thread, time::Duration};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Indicator {
    Recording,
    Off,
    Starting,
    Error,
}

impl Indicator {
    fn from_status(s: &Status) -> Self {
        if s.recording {
            Self::Recording
        } else if !s.wanted {
            Self::Off
        } else if s.error.is_some() {
            Self::Error
        } else {
            Self::Starting
        }
    }

    // Dasselbe SVG wie im Startmenü. Die Plakette unten rechts bleibt auch bei 16 px sichtbar.
    fn icon(self, size: i32) -> Icon {
        use resvg::{tiny_skia, usvg};
        let logo = usvg::Tree::from_data(include_bytes!("../../../assets/hindsight.svg"), &usvg::Options::default()).unwrap();
        let mut pixels = tiny_skia::Pixmap::new(size as u32, size as u32).unwrap();
        let scale = size as f32 / logo.size().width();
        resvg::render(&logo, tiny_skia::Transform::from_scale(scale, scale), &mut pixels.as_mut());
        let mut data = Vec::with_capacity((size * size * 4) as usize);
        for (i, pixel) in pixels.pixels().iter().enumerate() {
            let x = (i as i32 % size) as f32;
            let y = (i as i32 / size) as f32;
            let x = (x + 0.5) * 32.0 / size as f32 - 24.0;
            let y = (y + 0.5) * 32.0 / size as f32 - 24.0;
            let p = pixel.demultiply();
            let color = if x * x + y * y > 64.0 {
                [p.alpha(), p.red(), p.green(), p.blue()]
            } else {
                match self {
                    Self::Recording if x * x + y * y <= 32.0 => [255, 255, 65, 65],
                    Self::Off if (1.0..4.0).contains(&x.abs()) && y.abs() <= 4.0 => [255, 215, 218, 228],
                    Self::Starting if y.abs() < 2.0 && (x.abs() < 2.0 || x.abs() >= 4.0) => [255, 96, 182, 255],
                    Self::Error if x.abs() < 2.0 && ((-6.0..2.0).contains(&y) || (3.0..6.0).contains(&y)) => [255, 255, 188, 54],
                    _ => [255, 23, 18, 38],
                }
            };
            data.extend_from_slice(&color);
    // Weiße Schnittmarken wie im App-Symbol. Die Mitte zeigt auch ohne Farbe den Zustand.
    fn icon(self, size: i32) -> Icon {
        let mut data = Vec::with_capacity((size * size * 4) as usize);
        for y in 0..size {
            for x in 0..size {
                let x = ((x as f32 + 0.5) * 32.0 / size as f32 - 16.0).abs();
                let y = (y as f32 + 0.5) * 32.0 / size as f32 - 16.0;
                let pixel = if (x - 9.0).max(0.0).powi(2) + (y.abs() - 9.0).max(0.0).powi(2) > 49.0 {
                    [0, 0, 0, 0]
                } else if (10.0..13.0).contains(&x) && y.abs() < 10.0 {
                    [255, 242, 245, 255]
                } else {
                    match self {
                        Self::Recording if x * x + y * y <= 56.0 => [255, 255, 82, 82],
                        Self::Off if (2.0..6.0).contains(&x) && y.abs() < 7.0 => [255, 179, 185, 202],
                        Self::Starting if y.abs() < 2.0 && (x < 2.0 || (4.0..8.0).contains(&x)) => [255, 96, 182, 255],
                        Self::Error if x < 2.5 && ((-9.0..3.0).contains(&y) || (5.0..9.0).contains(&y)) => [255, 255, 188, 54],
                        _ => [255, 38, 38, 50],
                    }
                };
                data.extend_from_slice(&pixel);
            }
        }
        Icon {
            width: size,
            height: size,
            data,
        }
    }
}

#[derive(Clone, PartialEq)]
struct RecorderTray {
    indicator: Indicator,
    wanted: bool,
    label: String,
    detail: String,
}

impl RecorderTray {
    fn new(s: Status) -> Self {
        let indicator = Indicator::from_status(&s);
        let label = match indicator {
            Indicator::Recording => format!("Puffer an · {} s gefüllt", s.filled_seconds),
            Indicator::Off => "Puffer aus".into(),
            Indicator::Starting => "Aufnahme startet …".into(),
            Indicator::Error => "Aufnahmefehler".into(),
        };
        let detail = s
            .error
            .or_else(|| s.key_error.map(|e| format!("Clip-Taste: {e}")))
            .unwrap_or_default();
        Self {
            indicator,
            wanted: s.wanted,
            label,
            detail,
        }
    }
}

fn open(token: Option<String>) {
    thread::spawn(move || open_gui(None, token));
}

fn send(request: Request) {
    // Das Speichern eines Clips darf die D-Bus-Ereignisschleife nicht blockieren.
    thread::spawn(move || {
        ipc::send(&request);
    });
}

impl Tray for RecorderTray {
    fn id(&self) -> String {
        "dev.hindsight.Hindsight".into()
    }

    fn title(&self) -> String {
        format!("Hindsight – {}", self.label)
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        static ICONS: [std::sync::OnceLock<Vec<Icon>>; 4] = [const { std::sync::OnceLock::new() }; 4];
        ICONS[self.indicator as usize]
            .get_or_init(|| [16, 24, 32, 48].map(|size| self.indicator.icon(size)).into())
            .clone()
        [16, 24, 32, 48].map(|size| self.indicator.icon(size)).into()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: self.title(),
            description: self.detail.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"),
            ..Default::default()
        }
    }

    fn activate(&mut self, _: i32, _: i32, token: Option<String>) {
        open(token);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem {
                label: self.label.clone(),
                enabled: false,
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Hindsight öffnen".into(),
                activate: Box::new(|_, token| open(token)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Clip speichern".into(),
                enabled: self.indicator == Indicator::Recording,
                activate: Box::new(|_, _| send(Request::Save { seconds: None })),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: if self.wanted { "Puffer ausschalten" } else { "Puffer einschalten" }.into(),
                activate: Box::new(|tray: &mut Self, _| send(if tray.wanted { Request::Stop } else { Request::Start })),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Dienst beenden".into(),
                activate: Box::new(|_, _| send(Request::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

pub(super) fn run(daemon: &Daemon) {
    let mut last = RecorderTray::new(daemon.status());
    let handle = match last.clone().assume_sni_available(true).spawn() {
        Ok(handle) => handle,
        Err(e) => return eprintln!("Tray nicht verfügbar: {e}"),
    };
    loop {
        let next = RecorderTray::new(daemon.status());
        if last != next {
            if handle.update(|tray| *tray = next.clone()).is_none() {
                return;
            }
            last = next;
        }
        thread::sleep(Duration::from_millis(500));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_wanted_from_recording() {
        let mut s = Status::default();
        assert_eq!(Indicator::from_status(&s), Indicator::Off);
        s.wanted = true;
        assert_eq!(Indicator::from_status(&s), Indicator::Starting);
        s.error = Some("Fehler".into());
        assert_eq!(Indicator::from_status(&s), Indicator::Error);
        s.recording = true;
        s.filled_seconds = 17;
        let tray = RecorderTray::new(s);
        assert_eq!(tray.indicator, Indicator::Recording);
        assert!(tray.title().contains("17 s"));
    }

    #[test]
    fn shortcut_error_does_not_hide_recording() {
        let tray = RecorderTray::new(Status {
            wanted: true,
            recording: true,
            key_error: Some("A & B".into()),
            ..Default::default()
        });
        assert_eq!(tray.indicator, Indicator::Recording);
        assert!(tray.tool_tip().description.contains("A &amp; B"));
        for icon in tray.icon_pixmap() {
            assert_eq!(icon.data.len(), (icon.width * icon.height * 4) as usize);
            assert_ne!(icon.data, Indicator::Off.icon(icon.width).data);
        }
    }
}
