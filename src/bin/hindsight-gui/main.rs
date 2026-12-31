//! Oberfläche: Clip-Übersicht, Einstellungen und Editor.
mod editor;
mod library;
mod mpv;
mod service;
mod settings;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use std::path::PathBuf;

const APP_ID: &str = "dev.hindsight.Hindsight";

const CSS: &str = "
.clip-card { padding: 8px; border-radius: 14px; }
.clip-thumb { border-radius: 10px; background: alpha(currentColor, .08); }
.badge { background: rgba(0,0,0,.72); color: white; border-radius: 6px; padding: 1px 7px; margin: 7px; font-size: .85em; }
.video { background: black; border-radius: 12px; }
.strip { border-radius: 8px; background: alpha(currentColor, .1); }
gridview.clips { background: none; padding: 8px; }
gridview.clips > child { border-radius: 14px; padding: 0; margin: 4px; }
.buffer-on image { color: @error_color; }
";

pub fn time(t: f64) -> String {
    let t = t.max(0.0);
    let m = (t / 60.0) as u64;
    format!("{m}:{:04.1}", (t * 10.0).floor() / 10.0 - m as f64 * 60.0).replace('.', ",")
}

/// Legt die Datei in die Zwischenablage, z. B. zum Einfügen in Discord.
pub fn copy_file(window: &impl IsA<gtk::Widget>, path: &std::path::Path) {
    let files = gdk::FileList::from_array(&[gio::File::for_path(path)]);
    let _ = WidgetExt::clipboard(window).set_content(Some(&gdk::ContentProvider::for_value(&files.to_value())));
}

/// Führt blockierende Arbeit im Hintergrund aus und liefert das Ergebnis im GUI-Thread ab.
pub fn background<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) + 'static) {
    glib::spawn_future_local(async move {
        if let Ok(r) = gio::spawn_blocking(work).await {
            done(r);
        }
    });
}

fn main() -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    app.connect_startup(|_| {
        let css = gtk::CssProvider::new();
        css.load_from_string(CSS);
        gtk::style_context_add_provider_for_display(
            &gdk::Display::default().expect("keine Anzeige"),
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        gtk::Window::set_default_icon_name("hindsight");
    });
    app.connect_command_line(|app, cmd| {
        let args = cmd.arguments();
        let edit = args
            .iter()
            .position(|a| a == "--edit")
            .and_then(|i| args.get(i + 1))
            .map(PathBuf::from);
        library::show(app, edit);
        glib::ExitCode::SUCCESS
    });
    app.run()
}
