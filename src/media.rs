//! Alles, was ffmpeg/ffprobe braucht: Infos lesen, Vorschaubilder, Schnitt.
use serde_json::Value;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub struct Clip {
    pub path: PathBuf,
    pub name: String,
    /// Unterordner, also meist das Spiel.
    pub folder: String,
    pub size: u64,
    pub modified: SystemTime,
}

pub fn scan(root: &Path) -> Vec<Clip> {
    fn walk(dir: &Path, folder: &str, depth: u8, out: &mut Vec<Clip>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let (path, Ok(meta)) = (e.path(), e.metadata()) else { continue };
            if name.starts_with('.') {
                continue;
            }
            if meta.is_dir() {
                if depth > 0 {
                    walk(&path, if folder.is_empty() { &name } else { folder }, depth - 1, out);
                }
                continue;
            }
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            if ["mp4", "mkv", "mov", "webm"].contains(&ext.as_str()) {
                out.push(Clip {
                    name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
                    folder: folder.to_string(),
                    size: meta.len(),
                    modified: meta.modified().unwrap_or(UNIX_EPOCH),
                    path,
                });
            }
        }
    }
    let mut out = vec![];
    walk(root, "", 2, &mut out);
    out.sort_by_key(|c| std::cmp::Reverse(c.modified));
    out
}

#[derive(Clone, Debug, Default)]
pub struct Info {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub video_bitrate: u64,
    pub tracks: Vec<String>,
}

pub fn probe(path: &Path) -> Result<Info, String> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_streams", "-show_format", "-of", "json"])
        .arg(path)
        .output()
        .map_err(|e| format!("ffprobe: {e}"))?;
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|_| "Datei ist kein lesbares Video")?;
    let num = |v: &Value| v.as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
    let mut info = Info {
        duration: num(&v["format"]["duration"]),
        ..Info::default()
    };
    for s in v["streams"].as_array().into_iter().flatten() {
        match s["codec_type"].as_str() {
            Some("video") if info.codec.is_empty() => {
                info.codec = s["codec_name"].as_str().unwrap_or("").into();
                info.width = s["width"].as_u64().unwrap_or(0) as u32;
                info.height = s["height"].as_u64().unwrap_or(0) as u32;
                info.video_bitrate = num(&s["bit_rate"]) as u64;
            }
            Some("audio") => {
                let t = &s["tags"];
                let name = t["name"].as_str().or(t["title"].as_str()).filter(|n| !n.is_empty());
                info.tracks
                    .push(name.map_or_else(|| format!("Spur {}", info.tracks.len() + 1), String::from));
            }
            _ => {}
        }
    }
    if info.codec.is_empty() || info.duration <= 0.0 {
        return Err("Datei enthält kein Video".into());
    }
    if info.video_bitrate == 0 {
        info.video_bitrate = num(&v["format"]["bit_rate"]) as u64;
    }
    Ok(info)
}

fn cache_file(path: &Path, ext: &str) -> PathBuf {
    let mut h = DefaultHasher::new();
    path.hash(&mut h);
    if let Ok(m) = path.metadata() {
        (m.len(), m.modified().ok()).hash(&mut h);
    }
    crate::cache_dir().join(format!("{:016x}.{ext}", h.finish()))
}

fn cached_image(out: PathBuf, before: &[&str], input: &Path, filter: &str) -> Option<PathBuf> {
    if !out.exists() {
        std::fs::create_dir_all(out.parent()?).ok()?;
        let tmp = out.with_extension("tmp.jpg");
        let ok = Command::new("ffmpeg")
            .args(["-v", "error", "-y"])
            .args(before)
            .arg("-i")
            .arg(input)
            .args(["-frames:v", "1", "-vf", filter, "-q:v", "4"])
            .arg(&tmp)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !ok || std::fs::rename(&tmp, &out).is_err() {
            return None;
        }
    }
    Some(out)
}

/// Vorschaubild und Dauer. Beides wird zwischengespeichert.
pub fn thumbnail(path: &Path) -> (Option<PathBuf>, f64) {
    let meta = cache_file(path, "dur");
    let dur = std::fs::read_to_string(&meta).ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| {
        let d = probe(path).map(|i| i.duration).unwrap_or(0.0);
        let _ = std::fs::create_dir_all(crate::cache_dir());
        let _ = std::fs::write(&meta, d.to_string());
        d
    });
    let at = format!("{:.2}", dur / 2.0);
    let before = ["-skip_frame", "nokey", "-ss", at.as_str()];
    (
        cached_image(
            cache_file(path, "jpg"),
            &before,
            path,
            "scale=480:270:force_original_aspect_ratio=increase,crop=480:270",
        ),
        dur,
    )
}

pub const STRIP_FRAMES: u32 = 14;

/// Bildstreifen für die Zeitleiste. Nur Keyframes, deshalb schnell.
pub fn filmstrip(path: &Path, duration: f64) -> Option<PathBuf> {
    let f = format!(
        "fps={}/{duration:.3}:round=up,scale=160:90,tpad=stop_mode=clone:stop={STRIP_FRAMES},tile={STRIP_FRAMES}x1",
        STRIP_FRAMES
    );
    cached_image(cache_file(path, "strip2.jpg"), &["-skip_frame", "nokey"], path, &f)
}

pub fn unique(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = path.extension().unwrap_or_default().to_string_lossy().into_owned();
    (2..)
        .map(|n| path.with_file_name(format!("{stem} ({n}).{ext}")))
        .find(|p| !p.exists())
        .unwrap()
}

/// Macht aus einem Fenstertitel einen sicheren Datei- oder Ordnernamen.
pub fn safe_name(s: &str) -> String {
    let s: String = s
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { ' ' } else { c })
        .collect();
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
    let s = s.trim_matches(['.', ' ']).to_string();
    if s.is_empty() { "Clip".into() } else { s }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    /// Bildgenau, wird auf der GPU neu kodiert.
    Exact,
    /// Video unverändert kopieren.
    Copy,
    /// Auf höchstens so viele MB bringen.
    MaxSize(u32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Gpu {
    /// Dekodieren, Skalieren und Kodieren auf NVIDIA.
    Full,
    /// Nur Kodieren, falls die Karte das Quellformat nicht lesen kann.
    Encode,
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Selected {
    pub index: usize,
    pub name: String,
    pub volume: f64,
}

#[derive(Clone, Debug)]
pub struct Export {
    pub src: PathBuf,
    pub dst: PathBuf,
    pub info: Info,
    pub start: f64,
    pub end: f64,
    pub tracks: Vec<Selected>,
    /// Alle Spuren zu einer mischen.
    pub merge: bool,
    pub mode: Mode,
}

/// Filter, der die gewählten Spuren mischt. `input(i)` ist das Eingangslabel der Spur.
pub fn mix_filter(tracks: &[Selected], input: impl Fn(usize) -> String, out: &str) -> String {
    let mut f = String::new();
    for (n, t) in tracks.iter().enumerate() {
        f += &format!("{}volume={:.3}[m{n}];", input(t.index), t.volume);
    }
    for n in 0..tracks.len() {
        f += &format!("[m{n}]");
    }
    f + &format!("amix=inputs={}:normalize=0,alimiter=level=0:limit=0.97{out}", tracks.len())
}

impl Export {
    pub fn args(&self, gpu: Gpu, shrink: f64) -> Vec<String> {
        let dur = self.end - self.start;
        let mut a: Vec<String> = vec![];
        let mut add = |s: &[&str]| a.extend(s.iter().map(|s| s.to_string()));
        add(&["-v", "error", "-n", "-nostats", "-progress", "pipe:1"]);
        let nvenc = gpu != Gpu::None;
        if self.mode != Mode::Copy {
            // Bilder bleiben möglichst auf der Grafikkarte; der Umweg über den RAM kostet mehr als das Kodieren.
            add(if gpu == Gpu::Full {
                &["-hwaccel", "cuda", "-hwaccel_output_format", "cuda"]
            } else {
                &["-hwaccel", "auto"]
            });
        }
        add(&[
            "-ss",
            &format!("{:.4}", self.start),
            "-t",
            &format!("{dur:.4}"),
            "-i",
            &self.src.to_string_lossy(),
        ]);

        let small = matches!(self.mode, Mode::MaxSize(_));
        let merge = (self.merge || small) && !self.tracks.is_empty();
        let mut filters = vec![];
        if merge {
            filters.push(mix_filter(&self.tracks, |i| format!("[0:a:{i}]"), "[mix]"));
        } else {
            for (n, t) in self.tracks.iter().enumerate().filter(|(_, t)| t.volume != 1.0) {
                filters.push(format!("[0:a:{}]volume={:.3}[t{n}]", t.index, t.volume));
            }
        }
        if !filters.is_empty() {
            add(&["-filter_complex", &filters.join(";")]);
        }
        add(&["-map", "0:v:0"]);
        if merge {
            add(&["-map", "[mix]", "-c:a", "aac", "-b:a", if small { "96k" } else { "192k" }]);
        } else {
            for (n, t) in self.tracks.iter().enumerate() {
                let plain = t.volume == 1.0;
                add(&["-map", &if plain { format!("0:a:{}", t.index) } else { format!("[t{n}]") }]);
                if plain && self.mode == Mode::Copy {
                    add(&[&format!("-c:a:{n}"), "copy"]);
                } else {
                    add(&[&format!("-c:a:{n}"), "libopus", &format!("-b:a:{n}"), "160k"]);
                }
                add(&[&format!("-metadata:s:a:{n}"), &format!("title={}", t.name)]);
            }
        }

        match self.mode {
            Mode::Copy => add(&["-c:v", "copy", "-avoid_negative_ts", "disabled"]),
            Mode::Exact => {
                let max = (self.info.video_bitrate.max(8_000_000) / 1000).to_string() + "k";
                let codec = match self.info.codec.as_str() {
                    "hevc" => "hevc",
                    "av1" => "av1",
                    _ => "h264",
                };
                if nvenc {
                    let cq = if codec == "av1" { "26" } else { "19" };
                    add(&[
                        "-c:v",
                        &format!("{codec}_nvenc"),
                        "-preset",
                        "p2",
                        "-rc",
                        "vbr",
                        "-cq",
                        cq,
                        "-b:v",
                        "0",
                        "-maxrate",
                        &max,
                        "-bufsize",
                        &max,
                    ]);
                    if codec != "h264" {
                        // Beide Encoder-Einheiten nutzen, wenn die Karte zwei hat.
                        add(&["-split_encode_mode", "2"]);
                    }
                } else {
                    add(&["-c:v", "libx264", "-preset", "veryfast", "-crf", "18"]);
                }
            }
            Mode::MaxSize(mb) => {
                let audio = if merge { 96.0 } else { 0.0 };
                let total = mb as f64 * 8000.0 * 0.94 * shrink / dur;
                let kbit = (total - audio).max(100.0);
                let height = if kbit > 6000.0 {
                    1080
                } else if kbit > 1200.0 {
                    720
                } else {
                    480
                };
                add(&[
                    "-vf",
                    &if gpu == Gpu::Full {
                        format!("scale_cuda=-2:'min({height},ih)':format=yuv420p")
                    } else {
                        format!("scale=-2:'min({height},ih)',format=yuv420p")
                    },
                ]);
                let (b, m, buf) = (format!("{kbit:.0}k"), format!("{:.0}k", kbit * 1.3), format!("{:.0}k", kbit * 2.0));
                if nvenc {
                    add(&["-c:v", "h264_nvenc", "-preset", "p7", "-multipass", "fullres", "-rc", "vbr"]);
                } else {
                    add(&["-c:v", "libx264", "-preset", "medium"]);
                }
                add(&["-b:v", &b, "-maxrate", &m, "-bufsize", &buf]);
            }
        }
        add(&["-movflags", "+faststart", &self.dst.to_string_lossy()]);
        a
    }

    /// Schneidet und meldet den Fortschritt von 0 bis 1. Bei Fehler oder Abbruch bleibt nichts liegen.
    pub fn run(&self, cancel: &AtomicBool, mut progress: impl FnMut(f64)) -> Result<(), String> {
        let mut gpu = if Path::new("/dev/nvidiactl").exists() {
            Gpu::Full
        } else {
            Gpu::None
        };
        let mut shrink = 1.0;
        for _ in 0..3 {
            let mut result = self.run_once(gpu, shrink, cancel, &mut progress);
            if result.is_err() && gpu == Gpu::Full && self.mode != Mode::Copy && !cancel.load(Ordering::Relaxed) {
                gpu = Gpu::Encode;
                let _ = std::fs::remove_file(&self.dst);
                result = self.run_once(gpu, shrink, cancel, &mut progress);
            }
            if let Err(e) = result {
                let _ = std::fs::remove_file(&self.dst);
                return Err(e);
            }
            let Mode::MaxSize(mb) = self.mode else { return Ok(()) };
            let size = self.dst.metadata().map(|m| m.len()).unwrap_or(0) as f64;
            let limit = mb as f64 * 1e6;
            if size <= limit {
                return Ok(());
            }
            shrink *= limit / size * 0.95;
            let _ = std::fs::remove_file(&self.dst);
        }
        Err("Der Ausschnitt ist zu lang für diese Größe. Bitte kürzer schneiden.".into())
    }

    fn run_once(&self, gpu: Gpu, shrink: f64, cancel: &AtomicBool, progress: &mut impl FnMut(f64)) -> Result<(), String> {
        let mut child = Command::new("ffmpeg")
            .args(self.args(gpu, shrink))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("ffmpeg: {e}"))?;
        let mut err = child.stderr.take().unwrap();
        let err = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = err.read_to_string(&mut s);
            s
        });
        for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Abgebrochen".into());
            }
            if let Some(us) = line.strip_prefix("out_time_us=").and_then(|v| v.parse::<f64>().ok()) {
                progress((us / 1e6 / (self.end - self.start)).clamp(0.0, 1.0));
            }
        }
        let ok = child.wait().map_err(|e| e.to_string())?.success();
        let err = err.join().unwrap_or_default();
        if ok {
            Ok(())
        } else {
            Err(err.lines().last().unwrap_or("ffmpeg ist fehlgeschlagen").to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(safe_name("a/b: \"c\"\n"), "a b c");
        assert_eq!(safe_name("../.."), "Clip");
        assert_eq!(safe_name("Warframe"), "Warframe");
    }
}
