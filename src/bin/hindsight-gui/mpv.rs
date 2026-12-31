//! Kleine libmpv-Anbindung: spielt ein Video in einer `GLArea`.
use gtk::glib;
use gtk::prelude::*;
use std::cell::Cell;
use std::ffi::{CString, c_char, c_double, c_int, c_void};
use std::path::Path;
use std::ptr::null_mut;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

#[repr(C)]
struct Param {
    kind: c_int,
    data: *mut c_void,
}
#[repr(C)]
struct GlInit {
    get_proc: extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    ctx: *mut c_void,
}
#[repr(C)]
struct Fbo {
    fbo: c_int,
    w: c_int,
    h: c_int,
    format: c_int,
}
#[repr(C)]
struct Event {
    id: c_int,
    error: c_int,
    user: u64,
    data: *mut c_void,
}
#[repr(C)]
struct EventProperty {
    name: *const c_char,
    format: c_int,
    data: *mut c_void,
}
const API_TYPE: c_int = 1;
const GL_INIT: c_int = 2;
const GL_FBO: c_int = 3;
const FLIP_Y: c_int = 4;
const FORMAT_STRING: c_int = 1;
const FORMAT_FLAG: c_int = 3;
const FORMAT_DOUBLE: c_int = 5;
const EVENT_NONE: c_int = 0;
const EVENT_SET_PROPERTY_REPLY: c_int = 4;
const EVENT_COMMAND_REPLY: c_int = 5;
const EVENT_PLAYBACK_RESTART: c_int = 21;
const EVENT_PROPERTY_CHANGE: c_int = 22;
const OBSERVE_TIME: u64 = 1;
const OBSERVE_PAUSE: u64 = 2;
const SEEK: u64 = 3;
const GL_DRAW_FRAMEBUFFER_BINDING: u32 = 0x8CA6;

#[link(name = "mpv")]
unsafe extern "C" {
    fn mpv_create() -> *mut c_void;
    fn mpv_initialize(h: *mut c_void) -> c_int;
    fn mpv_terminate_destroy(h: *mut c_void);
    fn mpv_set_property_string(h: *mut c_void, name: *const c_char, v: *const c_char) -> c_int;
    fn mpv_set_property_async(h: *mut c_void, id: u64, name: *const c_char, format: c_int, v: *mut c_void) -> c_int;
    fn mpv_observe_property(h: *mut c_void, id: u64, name: *const c_char, format: c_int) -> c_int;
    fn mpv_wait_event(h: *mut c_void, timeout: c_double) -> *const Event;
    fn mpv_command_async(h: *mut c_void, id: u64, args: *const *const c_char) -> c_int;
    fn mpv_render_context_create(out: *mut *mut c_void, h: *mut c_void, params: *mut Param) -> c_int;
    fn mpv_render_context_render(c: *mut c_void, params: *mut Param) -> c_int;
    fn mpv_render_context_update(c: *mut c_void) -> u64;
    fn mpv_render_context_set_update_callback(c: *mut c_void, f: extern "C" fn(*mut c_void), d: *mut c_void);
    fn mpv_render_context_free(c: *mut c_void);
}
#[link(name = "EGL")]
unsafe extern "C" {
    fn eglGetProcAddress(name: *const c_char) -> *mut c_void;
}

extern "C" fn get_proc(_: *mut c_void, name: *const c_char) -> *mut c_void {
    unsafe { eglGetProcAddress(name) }
}
extern "C" fn on_update(flag: *mut c_void) {
    unsafe { &*(flag as *const AtomicBool) }.store(true, Ordering::Release);
}

pub struct Player {
    mpv: Cell<*mut c_void>,
    render: Cell<*mut c_void>,
    dirty: Arc<AtomicBool>,
    time: Cell<Option<f64>>,
    paused: Cell<bool>,
    seeking: Cell<Option<Instant>>,
    next_seek: Cell<Option<f64>>,
    pub area: gtk::GLArea,
}

impl Player {
    pub fn new() -> Result<Rc<Self>, String> {
        // libmpv verlangt Punkt statt Komma; GTK stellt beim Start die deutsche Schreibweise ein.
        let mpv = unsafe {
            libc::setlocale(libc::LC_NUMERIC, c"C".as_ptr());
            mpv_create()
        };
        if mpv.is_null() {
            return Err("libmpv konnte nicht starten".into());
        }
        let area = gtk::GLArea::builder().hexpand(true).vexpand(true).build();
        let p = Rc::new(Player {
            mpv: Cell::new(mpv),
            render: Cell::new(null_mut()),
            dirty: Arc::default(),
            time: Cell::new(None),
            paused: Cell::new(true),
            seeking: Cell::new(None),
            next_seek: Cell::new(None),
            area,
        });
        for (k, v) in [
            ("vo", "libmpv"),
            ("profile", "fast"),
            ("hwdec", "auto-safe"),
            ("keep-open", "yes"),
            ("pause", "yes"),
            ("osc", "no"),
            ("osd-level", "0"),
            ("audio-client-name", "Hindsight"),
            ("terminal", "no"),
        ] {
            let (k, v) = (CString::new(k).unwrap(), CString::new(v).unwrap());
            unsafe { mpv_set_property_string(mpv, k.as_ptr(), v.as_ptr()) };
        }
        if unsafe { mpv_initialize(mpv) } < 0 {
            return Err("libmpv konnte nicht starten".into());
        }
        unsafe {
            mpv_observe_property(mpv, OBSERVE_TIME, c"time-pos".as_ptr(), FORMAT_DOUBLE);
            mpv_observe_property(mpv, OBSERVE_PAUSE, c"pause".as_ptr(), FORMAT_FLAG);
        }
        p.connect();
        Ok(p)
    }

    fn connect(self: &Rc<Self>) {
        self.area.connect_realize(glib::clone!(
            #[weak(rename_to = p)]
            self,
            move |a| {
                a.make_current();
                if a.error().is_some() || p.mpv.get().is_null() {
                    return;
                }
                let mut init = GlInit { get_proc, ctx: null_mut() };
                let mut params = [
                    Param {
                        kind: API_TYPE,
                        data: c"opengl".as_ptr() as *mut c_void,
                    },
                    Param {
                        kind: GL_INIT,
                        data: &mut init as *mut _ as *mut c_void,
                    },
                    Param { kind: 0, data: null_mut() },
                ];
                let mut ctx = null_mut();
                unsafe {
                    let r = mpv_render_context_create(&mut ctx, p.mpv.get(), params.as_mut_ptr());
                    if r < 0 {
                        eprintln!("libmpv: keine OpenGL-Ausgabe ({r})");
                        return;
                    }
                    // Die Flagge lebt so lange wie `p`; der Rückruf endet mit dem Render-Kontext davor.
                    mpv_render_context_set_update_callback(ctx, on_update, Arc::as_ptr(&p.dirty) as *mut c_void);
                }
                p.render.set(ctx);
            }
        ));
        self.area.connect_unrealize(glib::clone!(
            #[weak(rename_to = p)]
            self,
            move |_| p.free_render()
        ));
        self.area.connect_render(glib::clone!(
            #[weak(rename_to = p)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |a, _| {
                p.draw(a);
                glib::Propagation::Stop
            }
        ));
        self.area.add_tick_callback(glib::clone!(
            #[weak(rename_to = p)]
            self,
            #[upgrade_or]
            glib::ControlFlow::Break,
            move |a, _| {
                p.pump();
                let ctx = p.render.get();
                if p.dirty.swap(false, Ordering::AcqRel) && !ctx.is_null() && unsafe { mpv_render_context_update(ctx) } & 1 == 1 {
                    a.queue_render();
                }
                glib::ControlFlow::Continue
            }
        ));
    }

    fn draw(&self, a: &gtk::GLArea) {
        let ctx = self.render.get();
        if ctx.is_null() {
            return;
        }
        let s = a.scale_factor();
        unsafe {
            let f = eglGetProcAddress(c"glGetIntegerv".as_ptr());
            if f.is_null() {
                return;
            }
            let get: extern "C" fn(u32, *mut c_int) = std::mem::transmute(f);
            let mut fbo = Fbo {
                fbo: 0,
                w: a.width() * s,
                h: a.height() * s,
                format: 0,
            };
            get(GL_DRAW_FRAMEBUFFER_BINDING, &mut fbo.fbo);
            let mut flip: c_int = 1;
            let mut params = [
                Param {
                    kind: GL_FBO,
                    data: &mut fbo as *mut _ as *mut c_void,
                },
                Param {
                    kind: FLIP_Y,
                    data: &mut flip as *mut _ as *mut c_void,
                },
                Param { kind: 0, data: null_mut() },
            ];
            mpv_render_context_render(ctx, params.as_mut_ptr());
        }
    }

    fn free_render(&self) {
        let ctx = self.render.replace(null_mut());
        if !ctx.is_null() {
            self.area.make_current();
            unsafe { mpv_render_context_free(ctx) };
        }
    }

    pub fn close(&self) {
        self.free_render();
        let h = self.mpv.replace(null_mut());
        if !h.is_null() {
            unsafe { mpv_terminate_destroy(h) };
        }
    }

    /// Alle Aufrufe nach dem Start laufen asynchron. Ein wartender Aufruf aus dem GUI-Thread
    /// würde mpv blockieren, das seinerseits auf das Zeichnen im GUI-Thread wartet.
    pub fn set(&self, name: &str, value: &str) {
        if self.mpv.get().is_null() {
            return;
        }
        let (n, v) = (CString::new(name).unwrap(), CString::new(value).unwrap_or_default());
        let mut p = v.as_ptr();
        unsafe { mpv_set_property_async(self.mpv.get(), 0, n.as_ptr(), FORMAT_STRING, &mut p as *mut _ as *mut c_void) };
    }

    /// Holt neue Ereignisse ab, ohne zu warten.
    fn pump(&self) {
        while !self.mpv.get().is_null() {
            let e = unsafe { &*mpv_wait_event(self.mpv.get(), 0.0) };
            match e.id {
                EVENT_NONE => break,
                EVENT_PROPERTY_CHANGE => {
                    let p = unsafe { &*(e.data as *const EventProperty) };
                    match (e.user, p.format) {
                        (OBSERVE_TIME, FORMAT_DOUBLE) => self.time.set(Some(unsafe { *(p.data as *const c_double) })),
                        (OBSERVE_PAUSE, FORMAT_FLAG) => self.paused.set(unsafe { *(p.data as *const c_int) } != 0),
                        _ => {}
                    }
                }
                EVENT_PLAYBACK_RESTART => self.seek_done(),
                EVENT_COMMAND_REPLY if e.user == SEEK && e.error < 0 => self.seek_done(),
                EVENT_COMMAND_REPLY | EVENT_SET_PROPERTY_REPLY if e.error < 0 => eprintln!("libmpv: Fehler {}", e.error),
                _ => {}
            }
        }
        // Falls eine Rückmeldung ausbleibt, nicht für immer warten.
        if self.seeking.get().is_some_and(|t| t.elapsed().as_millis() > 1000) {
            self.seek_done();
        }
    }

    fn seek_done(&self) {
        self.seeking.set(None);
        if let Some(t) = self.next_seek.take() {
            self.seek(t);
        }
    }

    pub fn paused(&self) -> bool {
        self.paused.get()
    }

    /// Aktuelle Position; `None`, solange ein Sprung läuft.
    pub fn position(&self) -> Option<f64> {
        self.time.get().filter(|_| self.seeking.get().is_none())
    }

    pub fn command(&self, args: &[&str]) {
        self.command_as(0, args);
    }

    fn command_as(&self, id: u64, args: &[&str]) {
        if self.mpv.get().is_null() {
            return;
        }
        let owned: Vec<CString> = args.iter().map(|a| CString::new(*a).unwrap_or_default()).collect();
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        unsafe { mpv_command_async(self.mpv.get(), id, ptrs.as_ptr()) };
    }

    pub fn load(&self, path: &Path) {
        self.command(&["loadfile", &path.to_string_lossy()]);
    }

    /// Springt bildgenau. Läuft schon ein Sprung, zählt danach nur noch das neueste Ziel.
    pub fn seek(&self, t: f64) {
        if self.seeking.get().is_some() {
            self.next_seek.set(Some(t));
            return;
        }
        self.seeking.set(Some(Instant::now()));
        self.command_as(SEEK, &["seek", &format!("{t:.4}"), "absolute+exact"]);
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.close();
    }
}
