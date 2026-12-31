//! Editor: Anfang und Ende setzen, Tonspuren mischen, neuen Clip speichern.
use crate::library::Library;
use crate::mpv::Player;
use crate::{background, time};
use adw::prelude::*;
use gtk::{gdk, glib};
use hindsight::media::{self, Export, Info, Mode, Selected};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Kürzer darf ein Ausschnitt nicht werden.
const MIN_LEN: f64 = 0.5;
/// Breite der Griffe in der Zeitleiste.
const GRIP: f64 = 12.0;
const DISCORD_MB: u32 = 10;

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    Start,
    End,
    Seek,
}

struct TrackUi {
    name: String,
    on: gtk::CheckButton,
    volume: gtk::Scale,
}

struct Editor {
    lib: Rc<Library>,
    path: PathBuf,
    info: Info,
    player: Rc<Player>,
    start: Cell<f64>,
    end: Cell<f64>,
    pos: Cell<f64>,
    drag: Cell<Drag>,
    timeline: gtk::DrawingArea,
    play: gtk::Button,
    clock: gtk::Label,
    length: gtk::Label,
    tracks: RefCell<Vec<TrackUi>>,
    /// Die erste Spur enthält schon alle anderen.
    has_mix: bool,
    mix_timer: RefCell<Option<glib::SourceId>>,
    mode: adw::ComboRow,
    merge: adw::SwitchRow,
    save: gtk::Button,
    progress: gtk::ProgressBar,
    cancel: Arc<AtomicBool>,
    exporting: Cell<bool>,
    closed: Cell<bool>,
}

pub fn open(lib: &Rc<Library>, path: PathBuf, info: Info) {
    let player = match Player::new() {
        Ok(p) => p,
        Err(e) => return lib.toast(&e),
    };
    let mix_names: Vec<String> = hindsight::config::Config::load()
        .map(|c| {
            c.tracks
                .into_iter()
                .filter(|t| t.source == hindsight::config::Source::Mix)
                .map(|t| t.name)
                .collect()
        })
        .unwrap_or_default();
    let has_mix = info.tracks.len() > 1 && (info.tracks[0] == "Alles" || mix_names.contains(&info.tracks[0]));

    let ed = Rc::new(Editor {
        lib: lib.clone(),
        end: Cell::new(info.duration),
        start: Cell::new(0.0),
        pos: Cell::new(0.0),
        drag: Cell::new(Drag::None),
        timeline: gtk::DrawingArea::builder().hexpand(true).build(),
        play: gtk::Button::builder()
            .icon_name("media-playback-start-symbolic")
            .tooltip_text("Abspielen (Leertaste)")
            .css_classes(["circular", "suggested-action"])
            .build(),
        clock: gtk::Label::builder().css_classes(["numeric"]).build(),
        length: gtk::Label::builder().css_classes(["numeric", "dim-label"]).build(),
        tracks: RefCell::default(),
        has_mix,
        mix_timer: RefCell::default(),
        mode: adw::ComboRow::builder()
            .title("Format")
            .model(&gtk::StringList::new(&[
                "Sofort",
                "Ohne Qualitätsverlust",
                &format!("Klein ({DISCORD_MB} MB)"),
            ]))
            .build(),
        merge: adw::SwitchRow::builder()
            .title("Spuren zusammenmischen")
            .subtitle("Damit man überall alles hört")
            .active(true)
            .visible(info.tracks.len() > 1)
            .build(),
        save: gtk::Button::builder()
            .label("Neuen Clip speichern")
            .css_classes(["suggested-action", "pill"])
            .build(),
        progress: gtk::ProgressBar::builder().visible(false).build(),
        cancel: Arc::default(),
        exporting: Cell::new(false),
        closed: Cell::new(false),
        path,
        info,
        player,
    });
    ed.build();
}

impl Editor {
    fn build(self: &Rc<Self>) {
        let ed = self;
        let title = ed.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();

        let video = adw::Bin::builder()
            .child(&ed.player.area)
            .css_classes(["video"])
            .hexpand(true)
            .vexpand(true)
            .build();
        video.set_overflow(gtk::Overflow::Hidden);

        let strip = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Fill)
            .css_classes(["strip"])
            .margin_start(GRIP as i32)
            .margin_end(GRIP as i32)
            .build();
        strip.set_overflow(gtk::Overflow::Hidden);
        let bar = gtk::Overlay::builder().child(&strip).height_request(64).build();
        bar.add_overlay(&ed.timeline);
        let (p, d) = (ed.path.clone(), ed.info.duration);
        background(
            move || media::filmstrip(&p, d),
            glib::clone!(
                #[weak]
                strip,
                move |f| strip.set_filename(f)
            ),
        );

        let small = |icon: &str, tip: &str| {
            gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(tip)
                .css_classes(["flat"])
                .build()
        };
        let back = small("media-skip-backward-symbolic", "Zum Anfang des Ausschnitts");
        let mark_in = gtk::Button::builder().label("Anfang hier").tooltip_text("Taste I").build();
        let mark_out = gtk::Button::builder().label("Ende hier").tooltip_text("Taste O").build();
        let controls = gtk::Box::builder().spacing(8).build();
        controls.append(&back);
        controls.append(&ed.play);
        controls.append(&ed.clock);
        let spacer = gtk::Box::builder().hexpand(true).build();
        controls.append(&spacer);
        controls.append(&ed.length);
        controls.append(&mark_in);
        controls.append(&mark_out);

        let left = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .hexpand(true)
            .build();
        left.append(&video);
        left.append(&bar);
        left.append(&controls);

        let side = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(18)
            .width_request(310)
            .build();
        if !ed.info.tracks.is_empty() {
            side.append(&ed.track_list());
        }
        let out = adw::PreferencesGroup::builder().title("Speichern").build();
        out.add(&ed.mode);
        out.add(&ed.merge);
        side.append(&out);
        side.append(&ed.save);
        side.append(&ed.progress);
        side.append(
            &gtk::Label::builder()
                .label("Das Original bleibt erhalten.")
                .css_classes(["caption", "dim-label"])
                .build(),
        );
        let side = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&side)
            .build();

        let body = gtk::Box::builder()
            .spacing(18)
            .margin_start(18)
            .margin_end(18)
            .margin_bottom(18)
            .margin_top(6)
            .build();
        body.append(&left);
        body.append(&side);
        let view = adw::ToolbarView::builder().content(&body).build();
        view.add_top_bar(&adw::HeaderBar::new());
        let page = adw::NavigationPage::builder().title(&title).child(&view).build();

        ed.play.connect_clicked(glib::clone!(
            #[weak]
            ed,
            move |_| ed.toggle_play()
        ));
        back.connect_clicked(glib::clone!(
            #[weak]
            ed,
            move |_| ed.seek(ed.start.get())
        ));
        mark_in.connect_clicked(glib::clone!(
            #[weak]
            ed,
            move |_| ed.set_start(ed.pos.get())
        ));
        mark_out.connect_clicked(glib::clone!(
            #[weak]
            ed,
            move |_| ed.set_end(ed.pos.get())
        ));
        ed.save.connect_clicked(glib::clone!(
            #[weak]
            ed,
            move |_| ed.export()
        ));
        ed.mode.connect_selected_notify(glib::clone!(
            #[weak]
            ed,
            move |_| ed.show_mode()
        ));
        ed.show_mode();
        ed.connect_timeline();
        ed.connect_keys(&page);

        // Dieser Rückruf hält den Editor am Leben, bis die Seite geschlossen ist.
        let own = RefCell::new(Some(ed.clone()));
        page.connect_hidden(move |_| {
            if let Some(ed) = own.take() {
                ed.close();
            }
        });
        ed.lib.nav.push(&page);
        ed.apply_mix();
        ed.player.load(&ed.path);
        ed.range_changed();
        glib::timeout_add_local(
            Duration::from_millis(33),
            glib::clone!(
                #[weak]
                ed,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || ed.tick()
            ),
        );
    }

    fn close(&self) {
        self.closed.set(true);
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(t) = self.mix_timer.take() {
            t.remove();
        }
        self.player.close();
    }

    // --- Wiedergabe -----------------------------------------------------

    fn tick(&self) -> glib::ControlFlow {
        if self.closed.get() {
            return glib::ControlFlow::Break;
        }
        if self.drag.get() == Drag::None
            && let Some(t) = self.player.position()
            && (t - self.pos.get()).abs() > 0.001
        {
            self.pos.set(t);
            self.timeline.queue_draw();
        }
        let icon = if self.player.paused() {
            "media-playback-start-symbolic"
        } else {
            "media-playback-pause-symbolic"
        };
        if self.play.icon_name().as_deref() != Some(icon) {
            self.play.set_icon_name(icon);
        }
        let text = format!("{} / {}", time(self.pos.get()), time(self.info.duration));
        if self.clock.text() != text {
            self.clock.set_text(&text);
        }
        glib::ControlFlow::Continue
    }

    fn toggle_play(&self) {
        let paused = self.player.paused();
        // Abspielen zeigt immer den Ausschnitt.
        if paused && (self.pos.get() >= self.end.get() - 0.05 || self.pos.get() < self.start.get() - 0.05) {
            self.seek(self.start.get());
        }
        self.player.set("pause", if paused { "no" } else { "yes" });
    }

    fn seek(&self, t: f64) {
        let t = t.clamp(0.0, self.info.duration);
        self.pos.set(t);
        self.player.seek(t);
        self.timeline.queue_draw();
    }

    fn set_start(&self, t: f64) {
        self.start.set(t.clamp(0.0, (self.end.get() - MIN_LEN).max(0.0)));
        self.range_changed();
    }

    fn set_end(&self, t: f64) {
        self.end
            .set(t.clamp((self.start.get() + MIN_LEN).min(self.info.duration), self.info.duration));
        self.range_changed();
    }

    fn range_changed(&self) {
        self.length
            .set_text(&format!("Ausschnitt {}", time(self.end.get() - self.start.get())));
        self.player.set("ab-loop-a", &format!("{:.4}", self.start.get()));
        self.player.set("ab-loop-b", &format!("{:.4}", self.end.get()));
        self.timeline.queue_draw();
    }

    fn connect_keys(self: &Rc<Self>, page: &adw::NavigationPage) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = ed)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, mods| {
                if mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK) {
                    return glib::Propagation::Proceed;
                }
                match key {
                    gdk::Key::space => ed.toggle_play(),
                    gdk::Key::i => ed.set_start(ed.pos.get()),
                    gdk::Key::o => ed.set_end(ed.pos.get()),
                    gdk::Key::Left => ed.seek(ed.pos.get() - 1.0),
                    gdk::Key::Right => ed.seek(ed.pos.get() + 1.0),
                    gdk::Key::comma => ed.player.command(&["frame-back-step"]),
                    gdk::Key::period => ed.player.command(&["frame-step"]),
                    _ => return glib::Propagation::Proceed,
                }
                glib::Propagation::Stop
            }
        ));
        page.add_controller(keys);
    }

    // --- Zeitleiste -----------------------------------------------------

    fn connect_timeline(self: &Rc<Self>) {
        let ed = self;
        let x_of = |w: f64, dur: f64, t: f64| GRIP + (w - 2.0 * GRIP) * t / dur;
        ed.timeline.set_draw_func(glib::clone!(
            #[weak]
            ed,
            move |_, cr, w, h| {
                let (w, h, dur) = (w as f64, h as f64, ed.info.duration);
                let (a, b, p) = (x_of(w, dur, ed.start.get()), x_of(w, dur, ed.end.get()), x_of(w, dur, ed.pos.get()));
                let accent = adw::StyleManager::default().accent_color_rgba();
                // Abdunkeln, was wegfällt.
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.62);
                cr.rectangle(GRIP, 0.0, a - GRIP, h);
                cr.rectangle(b, 0.0, w - GRIP - b, h);
                let _ = cr.fill();
                cr.set_source_rgb(accent.red() as f64, accent.green() as f64, accent.blue() as f64);
                cr.rectangle(a, 0.0, b - a, 3.0);
                cr.rectangle(a, h - 3.0, b - a, 3.0);
                cr.rectangle(a - GRIP, 0.0, GRIP, h);
                cr.rectangle(b, 0.0, GRIP, h);
                let _ = cr.fill();
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.95);
                for x in [a - GRIP / 2.0, b + GRIP / 2.0] {
                    cr.rectangle(x - 1.0, h / 2.0 - 9.0, 2.0, 18.0);
                }
                cr.rectangle(p - 1.0, 0.0, 2.0, h);
                let _ = cr.fill();
            }
        ));

        let drag = gtk::GestureDrag::new();
        let from = Rc::new(Cell::new(0.0));
        let to_time = glib::clone!(
            #[weak]
            ed,
            #[upgrade_or]
            0.0,
            move |x: f64| {
                let w = ed.timeline.width() as f64 - 2.0 * GRIP;
                ((x - GRIP) / w.max(1.0) * ed.info.duration).clamp(0.0, ed.info.duration)
            }
        );
        let go = Rc::new(glib::clone!(
            #[weak]
            ed,
            move |x: f64| {
                match ed.drag.get() {
                    Drag::Start => {
                        ed.set_start(to_time(x + GRIP / 2.0));
                        ed.seek(ed.start.get());
                    }
                    Drag::End => {
                        ed.set_end(to_time(x - GRIP / 2.0));
                        ed.seek(ed.end.get());
                    }
                    Drag::Seek => ed.seek(to_time(x)),
                    Drag::None => {}
                }
            }
        ));
        drag.connect_drag_begin(glib::clone!(
            #[weak]
            ed,
            #[strong]
            from,
            #[strong]
            go,
            move |_, x, _| {
                let (w, dur) = (ed.timeline.width() as f64, ed.info.duration);
                let (a, b) = (x_of(w, dur, ed.start.get()) - GRIP / 2.0, x_of(w, dur, ed.end.get()) + GRIP / 2.0);
                let near = |g: f64| (x - g).abs() <= GRIP;
                ed.drag.set(if near(a) && (x - a).abs() <= (x - b).abs() {
                    Drag::Start
                } else if near(b) {
                    Drag::End
                } else {
                    Drag::Seek
                });
                if ed.drag.get() != Drag::Seek {
                    ed.player.set("pause", "yes");
                }
                from.set(x);
                if ed.drag.get() == Drag::Seek {
                    go(x);
                }
            }
        ));
        drag.connect_drag_update(glib::clone!(
            #[strong]
            from,
            move |_, dx, _| go(from.get() + dx)
        ));
        drag.connect_drag_end(glib::clone!(
            #[weak]
            ed,
            move |_, _, _| ed.drag.set(Drag::None)
        ));
        ed.timeline.add_controller(drag);
        ed.timeline.set_cursor_from_name(Some("pointer"));
    }

    // --- Ton ------------------------------------------------------------

    fn track_list(self: &Rc<Self>) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::builder().title("Tonspuren").build();
        for (i, name) in self.info.tracks.iter().enumerate() {
            let on = gtk::CheckButton::builder().active(!self.has_mix || i == 0).label(name).build();
            let volume = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 200.0, 5.0);
            volume.set_value(100.0);
            volume.add_mark(100.0, gtk::PositionType::Bottom, None);
            volume.set_draw_value(true);
            volume.set_value_pos(gtk::PositionType::Right);
            volume.set_format_value_func(|_, v| format!("{v:.0} %"));
            volume.set_hexpand(true);
            volume.set_sensitive(on.is_active());
            let b = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .margin_top(8)
                .margin_bottom(4)
                .margin_start(12)
                .margin_end(12)
                .build();
            b.append(&on);
            b.append(&volume);
            group.add(
                &adw::PreferencesRow::builder()
                    .child(&b)
                    .activatable(false)
                    .title(glib::markup_escape_text(name))
                    .build(),
            );
            on.connect_toggled(glib::clone!(
                #[weak(rename_to = ed)]
                self,
                move |c| ed.track_toggled(i, c.is_active())
            ));
            volume.connect_value_changed(glib::clone!(
                #[weak(rename_to = ed)]
                self,
                move |_| ed.mix_later()
            ));
            self.tracks.borrow_mut().push(TrackUi {
                name: name.clone(),
                on,
                volume,
            });
        }
        group
    }

    fn track_toggled(self: &Rc<Self>, i: usize, on: bool) {
        let tracks = self.tracks.borrow();
        tracks[i].volume.set_sensitive(on);
        // Gesamtspur und Einzelspuren zusammen wären doppelt zu hören.
        if on && self.has_mix {
            for (n, t) in tracks.iter().enumerate() {
                if (n == 0) != (i == 0) && t.on.is_active() {
                    t.on.set_active(false);
                }
            }
        }
        drop(tracks);
        self.mix_later();
    }

    fn selected(&self) -> Vec<Selected> {
        let tracks = self.tracks.borrow();
        tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.on.is_active())
            .map(|(index, t)| Selected {
                index,
                name: t.name.clone(),
                volume: t.volume.value() / 100.0,
            })
            .collect()
    }

    fn mix_later(self: &Rc<Self>) {
        if let Some(t) = self.mix_timer.take() {
            t.remove();
        }
        let id = glib::timeout_add_local_once(
            Duration::from_millis(150),
            glib::clone!(
                #[weak(rename_to = ed)]
                self,
                move || {
                    ed.mix_timer.take();
                    ed.apply_mix();
                }
            ),
        );
        self.mix_timer.replace(Some(id));
    }

    fn apply_mix(&self) {
        let sel = self.selected();
        self.player.set("aid", if sel.is_empty() { "no" } else { "auto" });
        let f = if sel.is_empty() {
            String::new()
        } else {
            media::mix_filter(&sel, |i| format!("[aid{}]", i + 1), "[ao]")
        };
        self.player.set("lavfi-complex", &f);
    }

    // --- Speichern ------------------------------------------------------

    fn mode(&self) -> Mode {
        match self.mode.selected() {
            1 => Mode::Exact,
            2 => Mode::MaxSize(DISCORD_MB),
            _ => Mode::Copy,
        }
    }

    fn show_mode(&self) {
        let m = self.mode();
        self.mode.set_subtitle(match m {
            Mode::Exact => "Dauert länger. Entfernt alles außerhalb wirklich aus der Datei",
            Mode::Copy => "Volle Qualität. Etwa 1 s davor bleibt unsichtbar in der Datei",
            Mode::MaxSize(_) => "Passt in Discord ohne Nitro",
        });
        self.merge.set_sensitive(!matches!(m, Mode::MaxSize(_)));
    }

    fn export(self: &Rc<Self>) {
        if self.exporting.get() {
            self.cancel.store(true, Ordering::Relaxed);
            return;
        }
        let stem = self.path.file_stem().unwrap_or_default().to_string_lossy();
        let stem = stem.split(" (Schnitt").next().unwrap_or_default();
        // mov/webm/mkv werden zu mp4, damit jeder Codec der Ausgabe passt.
        let dst = media::unique(self.path.with_file_name(format!("{stem} (Schnitt).mp4")));
        let job = Export {
            src: self.path.clone(),
            dst: dst.clone(),
            info: self.info.clone(),
            start: self.start.get(),
            end: self.end.get(),
            tracks: self.selected(),
            merge: self.merge.is_active(),
            mode: self.mode(),
        };
        self.exporting.set(true);
        self.cancel.store(false, Ordering::Relaxed);
        self.player.set("pause", "yes");
        self.save.set_label("Abbrechen");
        self.save.remove_css_class("suggested-action");
        self.progress.set_fraction(0.0);
        self.progress.set_visible(true);

        let (tx, rx) = async_channel::unbounded();
        let cancel = self.cancel.clone();
        let bar = self.progress.downgrade();
        glib::spawn_future_local(async move {
            while let Ok(f) = rx.recv().await {
                if let Some(b) = bar.upgrade() {
                    b.set_fraction(f);
                }
            }
        });
        let ed = self.clone();
        background(
            move || {
                job.run(&cancel, |f| {
                    let _ = tx.send_blocking(f);
                })
            },
            move |r| {
                ed.exporting.set(false);
                ed.save.set_label("Neuen Clip speichern");
                ed.save.add_css_class("suggested-action");
                ed.progress.set_visible(false);
                ed.lib.refresh();
                match r {
                    Ok(()) => ed.saved(dst),
                    Err(e) => ed.lib.toast(&e),
                }
            },
        );
    }

    fn saved(&self, dst: PathBuf) {
        let mb = dst.metadata().map(|m| m.len() as f64 / 1e6).unwrap_or(0.0);
        let toast = adw::Toast::builder()
            .title(format!("Clip gespeichert, {mb:.1} MB").replace('.', ","))
            .button_label("Datei kopieren")
            .timeout(8)
            .build();
        let window = self.lib.window.clone();
        toast.connect_button_clicked(move |_| {
            crate::copy_file(&window, &dst);
        });
        self.lib.add_toast(toast);
    }
}
