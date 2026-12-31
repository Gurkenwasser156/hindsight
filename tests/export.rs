//! Schneidet echte Dateien mit ffmpeg und misst das Ergebnis nach.
use hindsight::media::{Export, Info, Mode, Selected, filmstrip, probe, scan, thumbnail};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;

fn ffmpeg(args: &[&str]) -> String {
    let o = Command::new("ffmpeg")
        .args(["-hide_banner", "-nostdin", "-y"])
        .args(args)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(o.status.success(), "{err}");
    err
}

/// 10 s Video, Spuren: Alles (440+1000 Hz), Spiel (440 Hz), Discord (1000 Hz).
fn source(test: &str) -> (PathBuf, Info) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("Quelle.mp4");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=1280x720:r=60:d=10",
        "-f",
        "lavfi",
        "-i",
        "sine=440:r=48000:d=10",
        "-f",
        "lavfi",
        "-i",
        "sine=1000:r=48000:d=10",
        "-filter_complex",
        "[1]asplit[a][a2];[2]asplit[b][b2];[a2][b2]amix=2:normalize=0[x]",
        "-map",
        "0:v",
        "-map",
        "[x]",
        "-map",
        "[a]",
        "-map",
        "[b]",
        "-metadata:s:a:0",
        "title=Alles",
        "-metadata:s:a:1",
        "title=Spiel",
        "-metadata:s:a:2",
        "title=Discord",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-g",
        "60",
        "-c:a",
        "libopus",
        p.to_str().unwrap(),
    ]);
    let info = probe(&p).unwrap();
    assert_eq!(info.tracks, ["Alles", "Spiel", "Discord"]);
    (p, info)
}

/// Pegel um eine Frequenz. Der Bandpass trennt die Testtöne um gut 30 dB.
fn level(p: &Path, track: usize, hz: u32) -> f64 {
    let out = ffmpeg(&[
        "-i",
        p.to_str().unwrap(),
        "-map",
        &format!("0:a:{track}"),
        "-af",
        &format!("bandpass=f={hz}:width_type=h:w=20,volumedetect"),
        "-f",
        "null",
        "-",
    ]);
    let l = out.lines().find(|l| l.contains("mean_volume")).unwrap();
    l.split("mean_volume:")
        .nth(1)
        .unwrap()
        .trim()
        .trim_end_matches(" dB")
        .parse()
        .unwrap()
}

fn job(src: &Path, info: &Info, mode: Mode, merge: bool, tracks: &[(usize, f64)]) -> Export {
    Export {
        src: src.into(),
        dst: src.with_file_name("Schnitt.mp4"),
        info: info.clone(),
        start: 2.35,
        end: 6.85,
        tracks: tracks
            .iter()
            .map(|&(index, volume)| Selected {
                index,
                volume,
                name: info.tracks[index].clone(),
            })
            .collect(),
        merge,
        mode,
    }
}

fn run(j: &Export) -> Info {
    let mut last = 0.0;
    j.run(&AtomicBool::new(false), |p| last = p).unwrap();
    assert!(last > 0.5, "kein Fortschritt gemeldet");
    probe(&j.dst).unwrap()
}

#[test]
fn exact_merged_with_volume() {
    let (src, info) = source("exact");
    let j = job(&src, &info, Mode::Exact, true, &[(1, 1.0), (2, 0.1)]);
    let out = run(&j);
    assert!((out.duration - 4.5).abs() < 0.05, "{}", out.duration);
    assert_eq!(out.tracks.len(), 1);
    let diff = level(&j.dst, 0, 440) - level(&j.dst, 0, 1000);
    assert!((diff - 20.0).abs() < 1.5, "Discord sollte 20 dB leiser sein, ist {diff}");
}

#[test]
fn exact_keeps_separate_named_tracks() {
    let (src, info) = source("separate");
    let j = job(&src, &info, Mode::Exact, false, &[(1, 1.0), (2, 0.5)]);
    let out = run(&j);
    assert_eq!(out.tracks, ["Spiel", "Discord"]);
    assert!(level(&j.dst, 0, 440) - level(&j.dst, 0, 1000) > 25.0);
    assert!(level(&j.dst, 1, 1000) - level(&j.dst, 1, 440) > 25.0);
}

/// Prüfsumme des ersten Bildes, das ein Player ab `at` zeigt.
fn first_frame(p: &Path, at: &str) -> String {
    let o = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-ss",
            at,
            "-i",
            p.to_str().unwrap(),
            "-map",
            "0:v",
            "-frames:v",
            "1",
            "-f",
            "framemd5",
            "-",
        ])
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).trim().rsplit(' ').next().unwrap().to_string()
}

#[test]
fn copy_starts_on_the_marked_frame() {
    let (src, info) = source("copy_start");
    let j = Export {
        start: 2.35,
        ..job(&src, &info, Mode::Copy, true, &[(1, 1.0), (2, 0.5)])
    };
    run(&j);
    assert_eq!(first_frame(&j.dst, "0"), first_frame(&src, "2.35"));
    assert_ne!(first_frame(&j.dst, "0"), first_frame(&src, "2.0"));
}

#[test]
fn copy_is_lossless_and_covers_the_range() {
    let (src, info) = source("copy");
    let j = job(&src, &info, Mode::Copy, false, &[(0, 1.0), (1, 1.0)]);
    let out = run(&j);
    assert_eq!((out.codec.as_str(), out.width), ("h264", 1280));
    assert!(out.duration > 4.4 && out.duration < 5.6, "{}", out.duration);
    assert_eq!(out.tracks, ["Alles", "Spiel"]);
}

#[test]
fn small_file_stays_under_the_limit() {
    let (src, info) = source("small");
    let j = job(&src, &info, Mode::MaxSize(1), true, &[(0, 1.0)]);
    let out = run(&j);
    let size = j.dst.metadata().unwrap().len();
    assert!(size <= 1_000_000 && size > 300_000, "{size}");
    assert!((out.duration - 4.5).abs() < 0.05);
}

#[test]
fn without_sound_and_cancelled() {
    let (src, info) = source("none");
    let j = job(&src, &info, Mode::Exact, true, &[]);
    assert!(run(&j).tracks.is_empty());
    std::fs::remove_file(&j.dst).unwrap();
    assert!(j.run(&AtomicBool::new(true), |_| {}).is_err());
    assert!(!j.dst.exists(), "Abbruch darf nichts liegen lassen");
    assert!(src.exists());
}

#[test]
fn previews_and_scan() {
    let (src, info) = source("preview");
    unsafe { std::env::set_var("XDG_CACHE_HOME", src.with_file_name("cache")) };
    let (image, dur) = thumbnail(&src);
    assert!(image.unwrap().exists());
    assert!((dur - 10.0).abs() < 0.1);
    assert!(filmstrip(&src, info.duration).unwrap().exists());
    let found = scan(src.parent().unwrap().parent().unwrap());
    assert!(found.iter().any(|c| c.folder == "preview" && c.name == "Quelle"));
}
