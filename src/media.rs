// Media pipeline.
//
// Video and image decoding are delegated to ffmpeg (raw RGB24 on stdout); audio
// is extracted to a temporary WAV and played through WinMM. Frames are decoded
// on a background thread into a bounded channel so the renderer never stalls on
// I/O, and late frames are dropped to keep audio/video in sync.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::render;
use crate::win;

pub const VIDEO_EXTS: &[&str] = &["mp4", "mkv", "webm", "mov", "avi", "m4v"];
pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "bmp", "gif"];

pub struct PlayOpts {
    pub width: Option<u16>,
    pub height: Option<u16>,
    pub fps: f64,
    pub buffer: usize,
    pub audio: bool,
}

enum Msg {
    Frame(usize, Vec<u8>),
    End,
    Err(String),
}

fn ffmpeg_bin() -> String {
    std::env::var("FFMPEG").unwrap_or_else(|_| "ffmpeg".into())
}

fn ffprobe_bin() -> String {
    std::env::var("FFPROBE").unwrap_or_else(|_| "ffprobe".into())
}

pub fn has_ext(path: &Path, exts: &[&str]) -> bool {
    path.extension()
        .map(|e| {
            let e = e.to_string_lossy();
            exts.iter().any(|x| e.eq_ignore_ascii_case(x))
        })
        .unwrap_or(false)
}

pub fn list_files(dir: &Path, exts: &[&str]) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = match fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_file() && has_ext(p, exts))
            .collect(),
        Err(_) => Vec::new(),
    };
    v.sort();
    v
}

pub fn probe_duration(input: &Path) -> Option<f64> {
    let out = Command::new(ffprobe_bin())
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=nw=1:nk=1",
        ])
        .arg(input)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|d| *d > 0.0)
}

fn temp_path(prefix: &str, ext: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    p.push(format!(
        "pynimation_{}_{}_{}.{}",
        prefix,
        std::process::id(),
        nanos,
        ext
    ));
    p
}

fn read_full<R: Read>(r: &mut R, buf: &mut [u8]) -> io::Result<bool> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => return Ok(false),
            Ok(k) => n += k,
            Err(ref e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

fn extract_audio(src: &Path, dst: &Path) -> bool {
    let status = Command::new(ffmpeg_bin())
        .args(["-v", "error", "-nostdin", "-y", "-i"])
        .arg(src)
        .args(["-vn", "-ac", "2", "-ar", "44100", "-f", "wav"])
        .arg(dst)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let ok = status.map(|s| s.success()).unwrap_or(false)
        && dst.metadata().map(|m| m.len() > 44).unwrap_or(false);
    if !ok {
        let _ = fs::remove_file(dst);
    }
    ok
}

pub fn play_video(path: &Path, opts: &PlayOpts) -> Result<(), String> {
    let duration = probe_duration(path);
    let title = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let input = vec!["-i".to_string(), path.to_string_lossy().into_owned()];
    play_stream(input, &title, opts.fps, duration, Some(path), opts)
}

pub fn play_frames(dir: &Path, interval_ms: u64, opts: &PlayOpts) -> Result<(), String> {
    let frames = list_files(dir, IMAGE_EXTS);
    if frames.is_empty() {
        return Err(format!("No image frames found in '{}'", dir.display()));
    }

    let interval = interval_ms.max(10) as f64 / 1000.0;
    let fps = (1.0 / interval).clamp(0.1, 240.0);
    let duration = Some(frames.len() as f64 * interval);

    let list = temp_path("frames", "txt");
    let mut text = String::new();
    for f in &frames {
        let abs = fs::canonicalize(f).unwrap_or_else(|_| f.clone());
        let p = abs.to_string_lossy().replace('\\', "/").replace('\'', "'\\''");
        text.push_str(&format!("file '{}'\nduration {:.6}\n", p, interval));
    }
    if let Some(last) = frames.last() {
        let abs = fs::canonicalize(last).unwrap_or_else(|_| last.clone());
        let p = abs.to_string_lossy().replace('\\', "/").replace('\'', "'\\''");
        text.push_str(&format!("file '{}'\n", p));
    }
    fs::write(&list, text).map_err(|e| format!("Cannot write concat list: {e}"))?;

    let title = dir
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| dir.display().to_string());

    let input = vec![
        "-f".to_string(),
        "concat".to_string(),
        "-safe".to_string(),
        "0".to_string(),
        "-i".to_string(),
        list.to_string_lossy().into_owned(),
    ];

    let result = play_stream(input, &title, fps, duration, None, opts);
    let _ = fs::remove_file(&list);
    result
}

fn play_stream(
    input_args: Vec<String>,
    title: &str,
    fps: f64,
    duration: Option<f64>,
    audio_source: Option<&Path>,
    opts: &PlayOpts,
) -> Result<(), String> {
    let fps = fps.clamp(1.0, 240.0);
    win::reset_stop();

    let (cols, rows) = win::term_size();
    let cells_w = opts.width.unwrap_or(cols).clamp(20, 1000) as usize;
    let cells_h = opts
        .height
        .unwrap_or_else(|| rows.saturating_sub(1).max(5))
        .clamp(5, 500) as usize;
    let pw = cells_w as u32;
    let ph = cells_h as u32 * 2;

    {
        let mut o = io::stdout();
        let _ = o.write_all(b"\x1b[2J\x1b[H\x1b[?25l");
        let _ = o.flush();
    }

    // Extract audio concurrently with video decoding / pre-buffering.
    let audio_path = temp_path("audio", "wav");
    let audio_handle = if opts.audio {
        audio_source.map(|src| {
            let src = src.to_path_buf();
            let dst = audio_path.clone();
            thread::spawn(move || extract_audio(&src, &dst))
        })
    } else {
        None
    };

    let vf = format!(
        "fps={},scale={}:{}:force_original_aspect_ratio=decrease:flags=lanczos,pad={}:{}:(ow-iw)/2:(oh-ih)/2:color=black",
        fps, pw, ph, pw, ph
    );

    let mut cmd = Command::new(ffmpeg_bin());
    cmd.arg("-v").arg("error").arg("-nostdin");
    for a in &input_args {
        cmd.arg(a);
    }
    cmd.args(["-an", "-vf", &vf, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to launch '{}': {e}", ffmpeg_bin()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "ffmpeg produced no output".to_string())?;

    let frame_size = pw as usize * ph as usize * 3;
    let (tx, rx) = mpsc::sync_channel::<Msg>(opts.buffer.clamp(2, 512));
    let reader = thread::spawn(move || {
        let mut out = stdout;
        let mut idx = 0usize;
        loop {
            let mut buf = vec![0u8; frame_size];
            match read_full(&mut out, &mut buf) {
                Ok(true) => {
                    if tx.send(Msg::Frame(idx, buf)).is_err() {
                        break;
                    }
                    idx += 1;
                }
                Ok(false) => {
                    let _ = tx.send(Msg::End);
                    break;
                }
                Err(e) => {
                    let _ = tx.send(Msg::Err(e.to_string()));
                    break;
                }
            }
        }
    });

    // Audio must be fully extracted before WinMM can play it; the decode thread
    // has been filling the pre-buffer in the meantime.
    let mut has_audio = false;
    if let Some(h) = audio_handle {
        has_audio = h.join().unwrap_or(false);
    }
    if has_audio {
        win::play_sound(&audio_path);
    }

    let mut stdout = io::stdout();
    let mut out = Vec::with_capacity(cells_w * cells_h * 32 + 256);
    let start = Instant::now();
    let mut result: Result<(), String> = Ok(());

    loop {
        if win::stop_requested() {
            break;
        }
        match rx.recv_timeout(Duration::from_millis(30)) {
            Ok(Msg::Frame(idx, buf)) => {
                let elapsed = start.elapsed().as_secs_f64();
                let target = (elapsed * fps) as usize;
                if idx + 1 < target {
                    continue; // more than one frame behind: drop to catch up
                }

                let status = render::make_status(title, elapsed, duration, fps, cells_w);
                render::render_frame(&buf, &mut out, cells_w, cells_h, &status);

                if let Err(e) = stdout.write_all(&out).and_then(|_| stdout.flush()) {
                    result = Err(format!("write failed: {e}"));
                    break;
                }

                let deadline = (idx as f64 + 1.0) / fps;
                let now = start.elapsed().as_secs_f64();
                if deadline > now {
                    thread::sleep(Duration::from_secs_f64(deadline - now));
                }
            }
            Ok(Msg::End) => break,
            Ok(Msg::Err(e)) => {
                result = Err(format!("decoder error: {e}"));
                break;
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    let _ = child.kill();
    let _ = child.wait();
    drop(rx); // unblock the reader if it is waiting on a full channel
    let _ = reader.join();

    win::stop_sound();
    if has_audio {
        let _ = fs::remove_file(&audio_path);
    }

    let _ = stdout.write_all(b"\x1b[0m\x1b[?25h\r\n");
    let _ = stdout.flush();
    win::reset_stop();
    result
}
