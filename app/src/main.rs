//! quran-live CLI: fetch | ass | cmd | supervise
use quran_live::supervisor::{run_supervisor, SupervisorConfig};
use quran_live::{build_ass, fetch_chapter, filter_complex, ChapterData};
use std::error::Error;
use std::fs;
use std::path::PathBuf;

fn flag(args: &[String], name: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone())
}

fn flag_or(args: &[String], name: &str, default: &str) -> String {
    flag(args, name).unwrap_or_else(|| default.to_string())
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        Some("fetch") => {
            let chapter: u32 = flag_or(&args, "--chapter", "1").parse()?;
            let reciter: u32 = flag_or(&args, "--reciter", "7").parse()?;
            let out_dir = PathBuf::from(flag_or(&args, "--out", "data"));
            fs::create_dir_all(&out_dir)?;
            let data = fetch_chapter(chapter, reciter)?;
            let path = out_dir.join(format!("chapter-{chapter}.json"));
            fs::write(&path, serde_json::to_string_pretty(&data)?)?;
            let words: usize = data.verses.iter().map(|v| v.words.len()).sum();
            let segs: usize = data.verses.iter().map(|v| v.segments.len()).sum();
            println!(
                "saved {} verses={} words={} segments={} audio={}",
                path.display(),
                data.verses.len(),
                words,
                segs,
                data.audio_url
            );
        }
        Some("ass") => {
            let data_path = flag(&args, "--data").ok_or("--data required")?;
            let out = flag_or(&args, "--out", "out.ass");
            let width: u32 = flag_or(&args, "--width", "1280").parse()?;
            let height: u32 = flag_or(&args, "--height", "720").parse()?;
            let offset: i64 = flag_or(&args, "--offset-ms", "0").parse()?;
            let data: ChapterData = serde_json::from_str(&fs::read_to_string(&data_path)?)?;
            fs::write(&out, build_ass(&data, offset, width, height))?;
            println!("wrote {out} ({width}x{height}, offset {offset}ms)");
        }
        Some("cmd") => {
            let footage = flag(&args, "--footage").ok_or("--footage required")?;
            let audio = flag(&args, "--audio").ok_or("--audio required")?;
            let ass = flag(&args, "--ass").ok_or("--ass required")?;
            let mode = flag_or(&args, "--mode", "file");
            let width: u32 = flag_or(&args, "--width", "1920").parse()?;
            let height: u32 = flag_or(&args, "--height", "1080").parse()?;
            let preset = flag_or(&args, "--preset", "superfast");
            let kbps: u32 = flag_or(&args, "--bitrate-kbps", "8000").parse()?;
            let fc = filter_complex(&ass, width, height);
            let mut cmd: Vec<String> = vec!["ffmpeg".into(), "-y".into()];
            if mode == "rtmp" {
                cmd.extend(["-re".into(), "-stream_loop".into(), "-1".into()]);
            } else {
                cmd.extend(["-stream_loop".into(), "-1".into()]);
            }
            cmd.extend(["-i".into(), footage]);
            if mode == "rtmp" {
                cmd.push("-re".into());
            }
            cmd.extend(["-i".into(), audio]);
            cmd.extend(["-filter_complex".into(), fc]);
            cmd.extend([
                "-map".into(),
                "[vout]".into(),
                "-map".into(),
                "[aout]".into(),
            ]);
            cmd.extend([
                "-c:v".into(),
                "libx264".into(),
                "-preset".into(),
                preset,
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-r".into(),
                "30".into(),
                "-g".into(),
                "60".into(),
                "-keyint_min".into(),
                "60".into(),
                "-sc_threshold".into(),
                "0".into(),
            ]);
            if mode == "rtmp" {
                cmd.extend([
                    "-b:v".into(),
                    format!("{kbps}k"),
                    "-maxrate".into(),
                    format!("{kbps}k"),
                    "-bufsize".into(),
                    format!("{}k", kbps * 2),
                ]);
            } else {
                cmd.extend(["-crf".into(), "20".into(), "-shortest".into()]);
            }
            cmd.extend([
                "-c:a".into(),
                "aac".into(),
                "-b:a".into(),
                "128k".into(),
                "-ar".into(),
                "44100".into(),
                "-ac".into(),
                "2".into(),
            ]);
            if mode == "rtmp" {
                // Stream key comes from the environment at runtime, never from config files.
                cmd.extend(["-f".into(), "flv".into(), "$QURAN_LIVE_RTMP".into()]);
            } else {
                cmd.push(flag_or(&args, "--out", "out.mp4"));
            }
            let quoted: Vec<String> = cmd
                .iter()
                .map(|a| {
                    if a.chars().any(|c| " \t\"'[];|".contains(c)) {
                        format!("\"{}\"", a.replace('"', "\\\""))
                    } else {
                        a.clone()
                    }
                })
                .collect();
            println!("{}", quoted.join(" "));
        }
        Some("supervise") => {
            let mut cfg = SupervisorConfig {
                footage: flag(&args, "--footage").ok_or("--footage required")?,
                audio: flag(&args, "--audio").ok_or("--audio required")?,
                ..Default::default()
            };
            cfg.data_path = flag(&args, "--data");
            cfg.ass_path = flag_or(&args, "--ass", "live.ass");
            cfg.mode = flag_or(&args, "--mode", "rtmp");
            cfg.output = flag_or(&args, "--out", "out.mp4");
            cfg.width = flag_or(&args, "--width", "1920").parse()?;
            cfg.height = flag_or(&args, "--height", "1080").parse()?;
            cfg.preset = flag_or(&args, "--preset", "superfast");
            cfg.bitrate_kbps = flag_or(&args, "--bitrate-kbps", "8000").parse()?;
            cfg.state_path = flag_or(&args, "--state", "state.json");
            cfg.log_path = flag_or(&args, "--log", "supervisor.log");
            cfg.stop_file = flag_or(&args, "--stop-file", "STOP");
            cfg.max_restarts = flag_or(&args, "--max-restarts", "0").parse()?;
            cfg.stall_timeout_secs = flag_or(&args, "--stall-timeout", "30").parse()?;
            cfg.duration_secs = flag(&args, "--duration").map(|v| v.parse()).transpose()?;
            if let Some(p) = flag(&args, "--ffmpeg") {
                cfg.ffmpeg_path = p;
            }
            let state = run_supervisor(&cfg)?;
            println!(
                "supervisor finished status={} position={:.1}s restarts={}",
                state.status, state.position_secs, state.restarts
            );
        }
        _ => {
            eprintln!("usage: quran-live <fetch|ass|cmd|supervise> [flags]");
            std::process::exit(2);
        }
    }
    Ok(())
}
