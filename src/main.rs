// pynimation (Rust) - a high-performance terminal video / frame renderer.
//
// Usage:
//   pynimation                 interactive shell
//   pynimation <video path>    play a file directly
//   pynimation video [n|file]  play from ./video
//   pynimation play [dir]      play image sequence from dir (default ./frames)
//   pynimation list            list videos in ./video
//
// Headless / scripting knobs (environment):
//   PYNIM_WIDTH, PYNIM_HEIGHT, PYNIM_FPS, PYNIM_BUFFER, PYNIM_AUDIO=0

mod media;
mod render;
mod win;

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use media::{PlayOpts, VIDEO_EXTS};

struct Config {
    width: Option<u16>,
    height: Option<u16>,
    fps: f64,
    buffer: usize,
    audio: bool,
    interval_ms: u64,
}

impl Config {
    fn from_env() -> Self {
        Config {
            width: env_u16("PYNIM_WIDTH"),
            height: env_u16("PYNIM_HEIGHT"),
            fps: env_f64("PYNIM_FPS", 30.0),
            buffer: env_usize("PYNIM_BUFFER", 30),
            audio: env_bool("PYNIM_AUDIO", true),
            interval_ms: 100,
        }
    }

    fn play_opts(&self) -> PlayOpts {
        PlayOpts {
            width: self.width,
            height: self.height,
            fps: self.fps,
            buffer: self.buffer,
            audio: self.audio,
        }
    }
}

fn env_u16(key: &str) -> Option<u16> {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .filter(|v| *v > 0)
}

fn env_f64(key: &str, default: f64) -> f64 {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| *v > 0.0)
        .unwrap_or(default)
}

fn env_usize(key: &str, default: usize) -> usize {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(default)
}

fn env_bool(key: &str, default: bool) -> bool {
    match std::env::var(key) {
        Ok(v) => !matches!(
            v.to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "no"
        ),
        Err(_) => default,
    }
}

fn list_videos() -> Vec<PathBuf> {
    media::list_files(Path::new("video"), VIDEO_EXTS)
}

fn print_videos() {
    let vids = list_videos();
    if vids.is_empty() {
        println!("No videos in ./video (drop .mp4/.mkv/.webm/... files there).");
        return;
    }
    println!("Videos in ./video:");
    for (i, p) in vids.iter().enumerate() {
        let name = p
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        println!("  {:>2}. {}", i + 1, name);
    }
}

fn pick_index(vids: &[PathBuf], raw: &str) -> Result<PathBuf, String> {
    let n: usize = raw
        .trim()
        .parse()
        .map_err(|_| format!("'{}' is not a video index", raw.trim()))?;
    if n == 0 || n > vids.len() {
        return Err(format!("index {} out of range (1..={})", n, vids.len()));
    }
    Ok(vids[n - 1].clone())
}

fn resolve_video(arg: Option<String>, allow_prompt: bool) -> Result<PathBuf, String> {
    let vids = list_videos();
    match arg {
        None => {
            print_videos();
            if !allow_prompt {
                return Err("specify a video index or path".into());
            }
            if vids.is_empty() {
                return Err("no videos available".into());
            }
            print!("select video number (1..={}): ", vids.len());
            io::stdout().flush().ok();
            let mut line = String::new();
            io::stdin()
                .lock()
                .read_line(&mut line)
                .map_err(|e| e.to_string())?;
            let line = line.trim();
            if line.is_empty() {
                return Err("no selection".into());
            }
            pick_index(&vids, line)
        }
        Some(a) => {
            if let Ok(p) = pick_index(&vids, &a) {
                return Ok(p);
            }
            let p = PathBuf::from(&a);
            if p.is_file() {
                return Ok(p);
            }
            let p2 = Path::new("video").join(&a);
            if p2.is_file() {
                return Ok(p2);
            }
            Err(format!("video '{}' not found (checked path and video/{})", a, a))
        }
    }
}

fn play_video(cfg: &Config, path: &Path) -> Result<(), String> {
    media::play_video(path, &cfg.play_opts())
}

fn print_help() {
    println!("Commands:");
    println!("  list | ls               list videos in ./video");
    println!("  video [n|file]          play a video (prompts if n omitted)");
    println!("  play [dir]              play image sequence (default ./frames)");
    println!("  size W [H]              render into W x H terminal cells (H=2*rows)");
    println!("  fps N                   playback frame rate (default 30)");
    println!("  buffer N                prebuffer frames (default 30)");
    println!("  audio on|off            toggle soundtrack playback");
    println!("  info | values           show current settings");
    println!("  clear | cls             clear the screen");
    println!("  help | h | ?            this help");
    println!("  quit | exit | q         leave");
}

fn print_config(cfg: &Config) {
    let w = cfg
        .width
        .map(|v| v.to_string())
        .unwrap_or_else(|| "auto".into());
    let h = cfg
        .height
        .map(|v| v.to_string())
        .unwrap_or_else(|| "auto".into());
    println!("  width   : {} cells", w);
    println!("  height  : {} cells", h);
    println!("  fps     : {:.2}", cfg.fps);
    println!("  buffer  : {} frames", cfg.buffer);
    println!("  audio   : {}", if cfg.audio { "on" } else { "off" });
    println!("  frames  : {} ms/frame", cfg.interval_ms);
}

fn interactive() {
    println!("pynimation (Rust) - type `help` for commands, `quit` to exit.");
    println!("Drop media into ./video or ./frames.\n");

    let mut cfg = Config::from_env();
    let stdin = io::stdin();

    loop {
        print!("pynimation> ");
        io::stdout().flush().ok();

        let mut line = String::new();
        match stdin.lock().read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }

        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        let rest = parts.get(1..).map(|p| p.join(" ")).filter(|s| !s.is_empty());

        match parts[0] {
            "help" | "h" | "?" => print_help(),
            "list" | "ls" => print_videos(),
            "video" | "v" => match resolve_video(rest, true) {
                Ok(p) => {
                    if let Err(e) = play_video(&cfg, &p) {
                        println!("error: {e}");
                    }
                }
                Err(e) => println!("{e}"),
            },
            "play" | "frames" => {
                let dir = rest
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("frames"));
                if let Err(e) = media::play_frames(&dir, cfg.interval_ms, &cfg.play_opts()) {
                    println!("error: {e}");
                }
            }
            "size" => {
                let w = parts.get(1).and_then(|v| v.parse::<u16>().ok());
                match w {
                    Some(w) if w >= 20 => {
                        cfg.width = Some(w);
                        if let Some(h) = parts.get(2).and_then(|v| v.parse::<u16>().ok()) {
                            if h >= 5 {
                                cfg.height = Some(h);
                            }
                        }
                        println!(
                            "size set to {}x{} cells",
                            cfg.width.unwrap(),
                            cfg.height
                                .map(|v| v.to_string())
                                .unwrap_or_else(|| "auto".into())
                        );
                    }
                    _ => println!("usage: size W [H]   (W>=20, H>=5)"),
                }
            }
            "fps" => match parts.get(1).and_then(|v| v.parse::<f64>().ok()) {
                Some(f) if (1.0..=240.0).contains(&f) => {
                    cfg.fps = f;
                    println!("fps set to {:.2}", f);
                }
                _ => println!("usage: fps N   (1..240)"),
            },
            "buffer" => match parts.get(1).and_then(|v| v.parse::<usize>().ok()) {
                Some(b) if (2..=512).contains(&b) => {
                    cfg.buffer = b;
                    println!("buffer set to {} frames", b);
                }
                _ => println!("usage: buffer N   (2..512)"),
            },
            "audio" => match parts.get(1).copied() {
                Some("on") => {
                    cfg.audio = true;
                    println!("audio on");
                }
                Some("off") => {
                    cfg.audio = false;
                    println!("audio off");
                }
                _ => println!("usage: audio on|off"),
            },
            "info" | "values" => print_config(&cfg),
            "clear" | "cls" => {
                print!("\x1b[2J\x1b[H");
                io::stdout().flush().ok();
            }
            "quit" | "exit" | "q" => break,
            other => println!("unknown command '{}' (try `help`)", other),
        }
    }
}

fn run_cli(args: &[String]) -> Result<(), String> {
    let cfg = Config::from_env();
    match args[0].as_str() {
        "help" | "-h" | "--help" => {
            print_help();
            Ok(())
        }
        "list" | "ls" => {
            print_videos();
            Ok(())
        }
        "video" | "v" => {
            let target = resolve_video(args.get(1).cloned(), false)?;
            play_video(&cfg, &target)
        }
        "play" | "frames" => {
            let dir = args
                .get(1)
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("frames"));
            media::play_frames(&dir, cfg.interval_ms, &cfg.play_opts())
        }
        other => {
            let p = PathBuf::from(other);
            if p.is_file() && media::has_ext(&p, VIDEO_EXTS) {
                play_video(&cfg, &p)
            } else {
                Err(format!("unknown command '{}' (try `pynimation help`)", other))
            }
        }
    }
}

fn main() {
    win::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        interactive();
        return;
    }
    if let Err(e) = run_cli(&args) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
