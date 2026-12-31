//! Hauptfenster mit der Clip-Übersicht.
use crate::{background, editor, service, settings, time};
use adw::prelude::*;
use gtk::{gdk, gio, glib, pango};
use hindsight::config::Config;
use hindsight::ipc::{self, Request, Status};
use hindsight::media::{self, Clip};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, UNIX_EPOCH};

type ThumbJob = (PathBuf, async_channel::Sender<(Option<PathBuf>, f64)>);

pub struct Library {
    pub window: adw::ApplicationWindow,
    pub nav: adw::NavigationView,
    toasts: adw::ToastOverlay,
    banner: adw::Banner,
    toggle: gtk::Button,
    toggle_label: adw::ButtonContent,
    search: gtk::SearchEntry,
    folders: gtk::DropDown,
    folder_names: RefCell<Vec<String>>,
    store: gio::ListStore,
    stack: gtk::Stack,
    empty: adw::StatusPage,
    clips: RefCell<Vec<Clip>>,
    loaded: Cell<bool>,
    wanted: Cell<bool>,
    busy: Cell<bool>,
    thumbs: async_channel::Sender<ThumbJob>,
}

thread_local!(static LIBRARY: RefCell<Option<Rc<Library>>> = const { RefCell::new(None) });

pub fn show(app: &adw::Application, edit: Option<PathBuf>) {
    let lib = LIBRARY.with_borrow_mut(|l| l.get_or_insert_with(|| Library::new(app)).clone());
    lib.window.present();
    if let Some(p) = edit {
        lib.edit(&p);
    }
}

pub fn age(c: &Clip) -> String {
    let secs = c.modified.duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let (Ok(t), Ok(now)) = (glib::DateTime::from_unix_local(secs), glib::DateTime::now_local()) else {
        return String::new();
    };
    let day = |d: &glib::DateTime| (d.year(), d.day_of_year());
    let f = if day(&t) == day(&now) {
        "Heute, %H:%M"
    } else if now.add_days(-1).is_ok_and(|y| day(&y) == day(&t)) {
        "Gestern, %H:%M"
    } else {
        "%d.%m.%Y, %H:%M"
    };
    t.format(f).map(|s| s.to_string()).unwrap_or_default()
}

fn thumb_workers() -> async_channel::Sender<ThumbJob> {
    let (tx, rx) = async_channel::unbounded::<ThumbJob>();
    for _ in 0..2 {
        let rx = rx.clone();
        std::thread::spawn(move || {
            while let Ok((path, reply)) = rx.recv_blocking() {
                // Karte schon weggescrollt? Dann nichts berechnen.
                if !reply.is_closed() {
                    let _ = reply.send_blocking(media::thumbnail(&path));
                }
            }
        });
    }
    tx
}

impl Library {
    fn new(app: &adw::Application) -> Rc<Self> {
        let content = adw::ButtonContent::builder()
            .icon_name("media-record-symbolic")
            .label("Puffer")
            .build();
        let toggle = gtk::Button::builder().child(&content).build();
        let search = gtk::SearchEntry::builder().placeholder_text("Clips suchen").width_chars(28).build();
        let folders = gtk::DropDown::from_strings(&["Alle Clips"]);
        let gear = gtk::Button::builder()
            .icon_name("emblem-system-symbolic")
            .tooltip_text("Einstellungen")
            .build();
        let header = adw::HeaderBar::builder().title_widget(&search).build();
        header.pack_start(&toggle);
        header.pack_start(&folders);
        header.pack_end(&gear);

        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let empty = adw::StatusPage::builder().icon_name("camera-video-symbolic").build();
        let stack = gtk::Stack::new();
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        stack.add_named(&scroll, Some("grid"));
        stack.add_named(&empty, Some("empty"));

        let banner = adw::Banner::new("");
        let view = adw::ToolbarView::builder().content(&stack).build();
        view.add_top_bar(&header);
        view.add_top_bar(&banner);
        let nav = adw::NavigationView::new();
        nav.add(&adw::NavigationPage::builder().title("Clips").child(&view).build());
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&nav));
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Hindsight")
            .default_width(1180)
            .default_height(780)
            .content(&toasts)
            .build();

        let lib = Rc::new(Library {
            window,
            nav,
            toasts,
            banner,
            toggle,
            toggle_label: content,
            search,
            folders,
            folder_names: RefCell::default(),
            store,
            stack,
            empty,
            clips: RefCell::default(),
            loaded: Cell::new(false),
            wanted: Cell::new(false),
            busy: Cell::new(false),
            thumbs: thumb_workers(),
        });
        scroll.set_child(Some(&lib.grid()));
        lib.connect(&gear);
        lib.refresh();
        lib.poll_status();
        lib
    }

    fn connect(self: &Rc<Self>, gear: &gtk::Button) {
        let lib = self;
        lib.search.connect_search_changed(glib::clone!(
            #[weak]
            lib,
            move |_| lib.apply_filter()
        ));
        lib.folders.connect_selected_notify(glib::clone!(
            #[weak]
            lib,
            move |_| lib.apply_filter()
        ));
        gear.connect_clicked(glib::clone!(
            #[weak]
            lib,
            move |_| settings::show(&lib)
        ));
        lib.toggle.connect_clicked(glib::clone!(
            #[weak]
            lib,
            move |_| lib.toggle_buffer()
        ));
        glib::timeout_add_local(
            Duration::from_secs(2),
            glib::clone!(
                #[weak]
                lib,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || {
                    if lib.window.is_visible() && !lib.window.is_suspended() {
                        lib.refresh();
                        lib.poll_status();
                    }
                    glib::ControlFlow::Continue
                }
            ),
        );
        lib.window.connect_close_request(|_| {
            LIBRARY.with_borrow_mut(|l| l.take());
            glib::Propagation::Proceed
        });
    }

    pub fn toast(&self, text: &str) {
        self.toasts
            .add_toast(adw::Toast::builder().title(glib::markup_escape_text(text)).timeout(4).build());
    }

    pub fn add_toast(&self, t: adw::Toast) {
        self.toasts.add_toast(t);
    }

    // --- Puffer ---------------------------------------------------------

    fn toggle_buffer(self: &Rc<Self>) {
        let on = !self.wanted.get();
        self.busy.set(true);
        self.toggle.set_sensitive(false);
        let lib = self.clone();
        background(
            move || {
                let req = if on { Request::Start } else { Request::Stop };
                match ipc::send(&req) {
                    Some(r) if r.ok => Ok(()),
                    Some(r) => Err(r.message),
                    None if on => {
                        let r = service::start();
                        // Kurz warten, bis Dienst und Aufnahme stehen.
                        for _ in 0..20 {
                            std::thread::sleep(Duration::from_millis(100));
                            if ipc::send(&Request::Status).is_some() {
                                break;
                            }
                        }
                        r
                    }
                    None => Ok(()),
                }
            },
            move |r| {
                lib.busy.set(false);
                lib.toggle.set_sensitive(true);
                if let Err(e) = r {
                    lib.toast(&e);
                }
                lib.poll_status();
            },
        );
    }

    pub fn poll_status(self: &Rc<Self>) {
        let lib = self.clone();
        background(
            || ipc::send(&Request::Status).and_then(|r| r.status),
            move |s| {
                if !lib.busy.get() {
                    lib.show_status(s)
                }
            },
        );
    }

    fn show_status(&self, s: Option<Status>) {
        let s = s.unwrap_or_default();
        self.wanted.set(s.wanted);
        self.toggle_label.set_label(if s.recording {
            "Puffer an"
        } else if s.wanted {
            "Startet …"
        } else {
            "Puffer aus"
        });
        self.toggle.set_tooltip_text(Some(if s.wanted {
            "Aufnahme-Puffer ausschalten"
        } else {
            "Aufnahme-Puffer einschalten"
        }));
        if s.recording {
            self.toggle.add_css_class("buffer-on");
        } else {
            self.toggle.remove_css_class("buffer-on");
        }
        let problem = s
            .error
            .map(|e| format!("Aufnahme läuft nicht: {e}"))
            .or(s.key_error.map(|e| format!("Clip-Taste: {e}")));
        if let Some(p) = &problem {
            self.banner.set_title(&glib::markup_escape_text(p));
        }
        self.banner.set_revealed(problem.is_some());
    }

    // --- Liste ----------------------------------------------------------

    pub fn refresh(self: &Rc<Self>) {
        let lib = self.clone();
        background(
            || Config::load().map(|c| (media::scan(&c.save_dir), c)),
            move |r| match r {
                Ok((clips, cfg)) => lib.set_clips(clips, &cfg),
                Err(e) => {
                    lib.banner.set_title(&glib::markup_escape_text(&e));
                    lib.banner.set_revealed(true);
                }
            },
        );
    }

    fn set_clips(&self, clips: Vec<Clip>, cfg: &Config) {
        self.empty.set_title("Noch keine Clips");
        self.empty.set_description(Some(&format!(
            "Puffer einschalten und {} drücken, wenn etwas passiert ist.",
            cfg.key
        )));
        let same = |a: &[Clip], b: &[Clip]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.path == b.path && a.size == b.size);
        if self.loaded.replace(true) && same(&self.clips.borrow(), &clips) {
            return;
        }
        let mut names: Vec<String> = clips.iter().map(|c| c.folder.clone()).filter(|f| !f.is_empty()).collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup();
        self.clips.replace(clips);
        if *self.folder_names.borrow() != names {
            let current = self.folder();
            let mut all = vec!["Alle Clips"];
            all.extend(names.iter().map(String::as_str));
            let pos = current
                .and_then(|c| all.iter().skip(1).position(|n| *n == c))
                .map_or(0, |p| p as u32 + 1);
            let model = gtk::StringList::new(&all);
            self.folder_names.replace(names.clone());
            self.folders.set_model(Some(&model));
            self.folders.set_selected(pos);
        }
        self.apply_filter();
    }

    fn folder(&self) -> Option<String> {
        let i = self.folders.selected();
        if i == 0 || i == gtk::INVALID_LIST_POSITION {
            return None;
        }
        self.folder_names.borrow().get(i as usize - 1).cloned()
    }

    fn apply_filter(&self) {
        let text = self.search.text().to_lowercase();
        let folder = self.folder();
        let items: Vec<glib::BoxedAnyObject> = self
            .clips
            .borrow()
            .iter()
            .filter(|c| folder.as_ref().is_none_or(|f| *f == c.folder))
            .filter(|c| text.is_empty() || c.name.to_lowercase().contains(&text))
            .map(|c| glib::BoxedAnyObject::new(c.clone()))
            .collect();
        if items.is_empty() && !self.clips.borrow().is_empty() {
            self.empty.set_title("Nichts gefunden");
            self.empty.set_description(None);
        }
        self.stack.set_visible_child_name(if items.is_empty() { "empty" } else { "grid" });
        self.store.splice(0, self.store.n_items(), &items);
    }

    fn grid(self: &Rc<Self>) -> gtk::GridView {
        let lib = self;
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(glib::clone!(
            #[weak]
            lib,
            move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().unwrap();
                item.set_child(Some(&lib.card(item)));
            }
        ));
        factory.connect_bind(glib::clone!(
            #[weak]
            lib,
            move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().unwrap();
                let Some(clip) = item_clip(item) else { return };
                lib.fill_card(item, &clip);
            }
        ));
        let grid = gtk::GridView::builder()
            .model(&gtk::NoSelection::new(Some(self.store.clone())))
            .factory(&factory)
            .single_click_activate(true)
            .min_columns(1)
            .max_columns(8)
            .css_classes(["clips"])
            .build();
        grid.connect_activate(glib::clone!(
            #[weak]
            lib,
            move |_, pos| {
                if let Some(o) = lib.store.item(pos).and_downcast::<glib::BoxedAnyObject>() {
                    let path = o.borrow::<Clip>().path.clone();
                    lib.edit(&path);
                }
            }
        ));
        grid
    }

    fn card(self: &Rc<Self>, item: &gtk::ListItem) -> gtk::Box {
        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Cover)
            .css_classes(["clip-thumb"])
            .build();
        picture.set_overflow(gtk::Overflow::Hidden);
        picture.set_size_request(270, 164);
        let badge = gtk::Label::builder()
            .css_classes(["badge", "numeric"])
            .halign(gtk::Align::End)
            .valign(gtk::Align::End)
            .visible(false)
            .build();
        let over = gtk::Overlay::builder().child(&picture).build();
        over.add_overlay(&badge);

        let title = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::Middle)
            .css_classes(["heading"])
            .build();
        let sub = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["caption", "dim-label"])
            .build();
        let texts = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .build();
        texts.append(&title);
        texts.append(&sub);

        let menu = gio::Menu::new();
        for (label, action) in [
            ("Abspielen", "card.play"),
            ("Datei kopieren", "card.copy"),
            ("Umbenennen …", "card.rename"),
            ("Im Ordner zeigen", "card.reveal"),
            ("In den Papierkorb", "card.trash"),
        ] {
            menu.append(Some(label), Some(action));
        }
        let more = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .menu_model(&menu)
            .valign(gtk::Align::Center)
            .css_classes(["flat", "circular"])
            .tooltip_text("Mehr")
            .build();
        let bottom = gtk::Box::builder().spacing(4).build();
        bottom.append(&texts);
        bottom.append(&more);
        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .css_classes(["clip-card"])
            .build();
        card.append(&over);
        card.append(&bottom);

        let group = gio::SimpleActionGroup::new();
        for name in ["play", "copy", "rename", "reveal", "trash"] {
            let a = gio::SimpleAction::new(name, None);
            a.connect_activate(glib::clone!(
                #[weak(rename_to = lib)]
                self,
                #[weak]
                item,
                move |_, _| {
                    if let Some(c) = item_clip(&item) {
                        lib.card_action(name, &c);
                    }
                }
            ));
            group.add_action(&a);
        }
        card.insert_action_group("card", Some(&group));
        card
    }

    fn fill_card(self: &Rc<Self>, item: &gtk::ListItem, clip: &Clip) {
        let find = |w: gtk::Widget, path: &[u8]| {
            path.iter()
                .fold(w, |w, n| (0..*n).fold(w.first_child().unwrap(), |c, _| c.next_sibling().unwrap()))
        };
        let card = item.child().unwrap();
        let picture = find(card.clone(), &[0, 0]).downcast::<gtk::Picture>().unwrap();
        let badge = find(card.clone(), &[0, 1]).downcast::<gtk::Label>().unwrap();
        let title = find(card.clone(), &[1, 0, 0]).downcast::<gtk::Label>().unwrap();
        let sub = find(card, &[1, 0, 1]).downcast::<gtk::Label>().unwrap();
        title.set_label(&clip.name);
        title.set_tooltip_text(Some(&clip.name));
        sub.set_label(&format!("{} · {} MB", age(clip), clip.size.div_ceil(1_000_000)));
        picture.set_paintable(gdk::Paintable::NONE);
        badge.set_visible(false);

        let (tx, rx) = async_channel::bounded(1);
        let _ = self.thumbs.try_send((clip.path.clone(), tx));
        let path = clip.path.clone();
        let item = item.downgrade();
        glib::spawn_future_local(async move {
            let Ok((image, dur)) = rx.recv().await else { return };
            // Die Karte kann inzwischen einen anderen Clip zeigen.
            if item.upgrade().and_then(|i| item_clip(&i)).is_none_or(|c| c.path != path) {
                return;
            }
            picture.set_filename(image);
            badge.set_label(time(dur).split(',').next().unwrap_or_default());
            badge.set_visible(dur > 0.0);
        });
    }

    fn card_action(self: &Rc<Self>, name: &str, clip: &Clip) {
        let file = gio::File::for_path(&clip.path);
        match name {
            "play" => gtk::FileLauncher::new(Some(&file)).launch(Some(&self.window), gio::Cancellable::NONE, |_| {}),
            "reveal" => gtk::FileLauncher::new(Some(&file)).open_containing_folder(Some(&self.window), gio::Cancellable::NONE, |_| {}),
            "copy" => {
                crate::copy_file(&self.window, &clip.path);
                self.toast("Clip kopiert. Du kannst ihn jetzt z. B. in Discord einfügen.");
            }
            "trash" => {
                match file.trash(gio::Cancellable::NONE) {
                    Ok(()) => self.toast("Clip liegt im Papierkorb"),
                    Err(e) => self.toast(&format!("Papierkorb: {e}")),
                }
                self.refresh();
            }
            "rename" => self.rename(clip.clone()),
            _ => {}
        }
    }

    fn rename(self: &Rc<Self>, clip: Clip) {
        let entry = gtk::Entry::builder()
            .text(&clip.name)
            .activates_default(true)
            .width_chars(40)
            .build();
        let d = adw::AlertDialog::builder()
            .heading("Clip umbenennen")
            .extra_child(&entry)
            .default_response("ok")
            .close_response("no")
            .build();
        d.add_responses(&[("no", "Abbrechen"), ("ok", "Umbenennen")]);
        d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
        let lib = self.clone();
        let e = entry.clone();
        d.connect_response(Some("ok"), move |_, _| {
            let name = media::safe_name(&e.text());
            if name == clip.name {
                return;
            }
            let ext = clip.path.extension().unwrap_or_default().to_string_lossy().into_owned();
            let to = media::unique(clip.path.with_file_name(format!("{name}.{ext}")));
            if let Err(e) = std::fs::rename(&clip.path, to) {
                lib.toast(&format!("Umbenennen: {e}"));
            }
            lib.refresh();
        });
        d.present(Some(&self.window));
        entry.grab_focus();
    }

    pub fn edit(self: &Rc<Self>, path: &Path) {
        // Schon ein Editor offen: erst zurück zur Übersicht.
        if self.nav.navigation_stack().n_items() > 1 {
            self.nav.pop();
        }
        let (lib, p) = (self.clone(), path.to_path_buf());
        let probe = p.clone();
        background(
            move || media::probe(&probe),
            move |r| match r {
                Ok(info) => editor::open(&lib, p, info),
                Err(e) => lib.toast(&e),
            },
        );
    }
}

fn item_clip(item: &gtk::ListItem) -> Option<Clip> {
    let o = item.item().and_downcast::<glib::BoxedAnyObject>()?;
    let c = o.borrow::<Clip>().clone();
    Some(c)
}
