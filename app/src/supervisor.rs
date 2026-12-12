//! Supervisor: keeps one FFmpeg process alive 24/7.
//!
//! - Parses FFmpeg progress (frame/fps/bitrate/speed/time) from stderr.
//! - Watchdog: kills and restarts FFmpeg when progress stalls, or when
//!   speed stays below realtime (encoder cannot keep up).
//! - Resume: remembers playback position in a state file; on restart it
//!   seeks the audio and regenerates the ASS shifted by -position, so the
//!   recitation continues where it stopped instead of restarting the surah.
//! - Backoff between restarts: 2, 5, 10, 30, 60s (reset after 5 stable minutes).
//! - Stop: create the stop-file, or call `request_stop` from the UI process
//!   via the same file. The stream key is read from an environment variable
//!   at spawn time and never written to disk or logs.

use crate::{build_ass, filter_complex, ChapterData};
use serde::{Deserialize, Serialize};
use std::error::Error;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SupervisorConfig {
    pub ffmpeg_path: String,
    pub footage: String,
    pub audio: String,
    /// Chapter data JSON; when set, ASS is (re)generated per (re)start.
    pub data_path: Option<String>,
    pub ass_path: String,
    /// "rtmp" (live) or "file" (test render)
    pub mode: String,
    pub output: String,
    pub width: u32,
    pub height: u32,
    pub preset: String,
    pub bitrate_kbps: u32,
    #[serde(default = "default_fps")]
    pub fps: u32,
    /// Env var holding the full RTMP URL incl. stream key.
    pub rtmp_env: String,
    pub state_path: String,
    pub log_path: String,
    pub stop_file: String,
    /// 0 = restart forever (24/7). Tests set a small number.
    pub max_restarts: u32,
    pub stall_timeout_secs: u64,
    pub duration_secs: Option<u64>,
}

fn default_fps() -> u32 {
    24
}

impl Default for SupervisorConfig {
    fn default() -> Self {
        Self {
            ffmpeg_path: "ffmpeg".into(),
            footage: String::new(),
            audio: String::new(),
            data_path: None,
            ass_path: "live.ass".into(),
            mode: "rtmp".into(),
            output: "out.mp4".into(),
            // Default locked from RDP benchmark 2026-12-12: 1080p reached
            // only 0.61-0.70x realtime there; 720p24 ultrafast is the
            // safe 24/7 profile for that machine.
            width: 1280,
            height: 720,
            preset: "ultrafast".into(),
            bitrate_kbps: 6000,
            fps: 24,
            rtmp_env: "QURAN_LIVE_RTMP".into(),
            state_path: "state.json".into(),
            log_path: "supervisor.log".into(),
            stop_file: "STOP".into(),
            max_restarts: 0,
            stall_timeout_secs: 30,
            duration_secs: None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct StreamState {
    pub status: String, // starting | live | restarting | stopped | failed
    pub position_secs: f64,
    pub restarts: u32,
    pub last_speed: f64,
    pub last_bitrate: String,
    pub updated_unix: u64,
}

#[derive(Debug, Default, Clone)]
pub struct Progress {
    pub frame: u64,
    pub fps: f64,
    pub bitrate: String,
    pub speed: f64,
    pub time_secs: f64,
}

/// Parse one FFmpeg progress fragment, e.g.
/// `frame= 1234 fps=30 q=28.0 size= 1024kB time=00:00:41.13 bitrate=8000.1kbits/s speed=1.0x`
pub fn parse_progress(line: &str) -> Option<Progress> {
    if !line.contains("frame=") || !line.contains("time=") {
        return None;
    }
    let mut p = Progress::default();
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let mut i = 0;
    while i < tokens.len() {
        // FFmpeg pads some values: "frame= 1234" arrives as two tokens.
        let (k, v) = if let Some(k) = tokens[i].strip_suffix('=') {
            i += 1;
            (k, tokens.get(i).copied().unwrap_or(""))
        } else if let Some(pair) = tokens[i].split_once('=') {
            pair
        } else {
            i += 1;
            continue;
        };
        match k {
            "frame" => p.frame = v.parse().unwrap_or(0),
            "fps" => p.fps = v.parse().unwrap_or(0.0),
            "bitrate" => p.bitrate = v.to_string(),
            "speed" => p.speed = v.trim_end_matches('x').parse().unwrap_or(0.0),
            "time" => p.time_secs = parse_hms(v),
            _ => {}
        }
        i += 1;
    }
    Some(p)
}

fn parse_hms(v: &str) -> f64 {
    let parts: Vec<&str> = v.split(':').collect();
    if parts.len() != 3 {
        return 0.0;
    }
    let h: f64 = parts[0].parse().unwrap_or(0.0);
    let m: f64 = parts[1].parse().unwrap_or(0.0);
    let s: f64 = parts[2].parse().unwrap_or(0.0);
    h * 3600.0 + m * 60.0 + s
}

pub fn backoff_secs(restart_index: u32) -> u64 {
    [2, 5, 10, 30, 60][(restart_index as usize).min(4)]
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn log_line(path: &str, msg: &str) {
    let line = format!("[{}] {}\n", now_unix(), msg);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
    eprint!("{line}");
}

fn save_state(cfg: &SupervisorConfig, state: &StreamState) {
    if let Ok(json) = serde_json::to_string_pretty(state) {
        let _ = fs::write(&cfg.state_path, json);
    }
}

pub fn load_state(path: &str) -> Option<StreamState> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

/// FFmpeg arguments for one (re)start at `resume_secs` into the audio.
pub fn ffmpeg_args(
    cfg: &SupervisorConfig,
    resume_secs: f64,
    rtmp_url: Option<&str>,
) -> Vec<String> {
    let mut a: Vec<String> = vec!["-hide_banner".into(), "-y".into()];
    if cfg.mode == "rtmp" {
        a.push("-re".into());
    }
    a.extend([
        "-stream_loop".into(),
        "-1".into(),
        "-i".into(),
        cfg.footage.clone(),
    ]);
    if cfg.mode == "rtmp" {
        a.push("-re".into());
    }
    if resume_secs > 1.0 {
        a.extend(["-ss".into(), format!("{resume_secs:.2}")]);
    }
    a.extend(["-i".into(), cfg.audio.clone()]);
    a.extend([
        "-filter_complex".into(),
        filter_complex(&cfg.ass_path, cfg.width, cfg.height),
    ]);
    a.extend([
        "-map".into(),
        "[vout]".into(),
        "-map".into(),
        "[aout]".into(),
    ]);
    a.extend([
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        cfg.preset.clone(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-r".into(),
        cfg.fps.to_string(),
        "-g".into(),
        (cfg.fps * 2).to_string(),
        "-keyint_min".into(),
        (cfg.fps * 2).to_string(),
        "-sc_threshold".into(),
        "0".into(),
    ]);
    if cfg.mode == "rtmp" {
        a.extend([
            "-b:v".into(),
            format!("{}k", cfg.bitrate_kbps),
            "-maxrate".into(),
            format!("{}k", cfg.bitrate_kbps),
            "-bufsize".into(),
            format!("{}k", cfg.bitrate_kbps * 2),
        ]);
    } else {
        a.extend(["-crf".into(), "20".into()]);
    }
    if let Some(d) = cfg.duration_secs {
        a.extend(["-t".into(), d.to_string()]);
    }
    a.extend([
        "-c:a".into(),
        "aac".into(),
        "-b:a".into(),
        "128k".into(),
        "-ar".into(),
        "44100".into(),
        "-ac".into(),
        "2".into(),
    ]);
    if cfg.mode == "rtmp" {
        a.extend([
            "-f".into(),
            "flv".into(),
            rtmp_url.unwrap_or_default().to_string(),
        ]);
    } else {
        a.push(cfg.output.clone());
    }
    a
}

fn regenerate_ass(cfg: &SupervisorConfig, resume_secs: f64) -> Result<(), Box<dyn Error>> {
    if let Some(data_path) = &cfg.data_path {
        let data: ChapterData = serde_json::from_str(&fs::read_to_string(data_path)?)?;
        let offset_ms = -(resume_secs * 1000.0) as i64;
        fs::write(
            &cfg.ass_path,
            build_ass(&data, offset_ms, cfg.width, cfg.height),
        )?;
    }
    Ok(())
}

/// Run the supervisor loop until the stop-file appears, the stream finishes
/// (file mode), or restarts are exhausted. Blocks; run it on its own thread
/// from the UI.
pub fn run_supervisor(cfg: &SupervisorConfig) -> Result<StreamState, Box<dyn Error>> {
    let rtmp_url = if cfg.mode == "rtmp" {
        Some(std::env::var(&cfg.rtmp_env).map_err(|_| {
            format!(
                "env var {} is not set (full RTMP URL incl. stream key)",
                cfg.rtmp_env
            )
        })?)
    } else {
        None
    };
    let _ = fs::remove_file(&cfg.stop_file);

    let mut state = load_state(&cfg.state_path).unwrap_or_default();
    let mut resume_secs = if state.position_secs > 1.0 {
        state.position_secs
    } else {
        0.0
    };
    let mut restarts: u32 = 0;
    let mut stable_since: Option<Instant> = None;

    loop {
        regenerate_ass(cfg, resume_secs)?;
        let args = ffmpeg_args(cfg, resume_secs, rtmp_url.as_deref());
        log_line(
            &cfg.log_path,
            &format!(
                "starting ffmpeg mode={} resume={:.1}s restart={}",
                cfg.mode, resume_secs, restarts
            ),
        );
        state.status = "starting".into();
        state.restarts = restarts;
        state.updated_unix = now_unix();
        save_state(cfg, &state);

        let mut child: Child = Command::new(&cfg.ffmpeg_path)
            .args(&args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        let stderr = child.stderr.take().expect("stderr piped");
        let (tx, rx) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                // FFmpeg progress updates end with \r, log lines with \n.
                match read_until_either(&mut reader, &mut buf) {
                    Ok(0) => break,
                    Ok(_) => {
                        let _ = tx.send(String::from_utf8_lossy(&buf).to_string());
                    }
                    Err(_) => break,
                }
            }
        });

        let mut last_progress = Instant::now();
        let mut slow_since: Option<Instant> = None;
        let mut exit_status = None;
        let mut stopped_by_user = false;
        let mut watchdog_kill = false;

        loop {
            match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(line) => {
                    if let Some(p) = parse_progress(&line) {
                        last_progress = Instant::now();
                        state.status = "live".into();
                        state.position_secs = resume_secs + p.time_secs;
                        state.last_speed = p.speed;
                        state.last_bitrate = p.bitrate.clone();
                        state.updated_unix = now_unix();
                        save_state(cfg, &state);
                        if stable_since.is_none() {
                            stable_since = Some(Instant::now());
                        }
                        // Encoder falling behind realtime for a full minute:
                        // restart (usually a transient CPU steal on the RDP).
                        if cfg.mode == "rtmp" && p.speed > 0.0 && p.speed < 0.85 {
                            let since = *slow_since.get_or_insert_with(Instant::now);
                            if since.elapsed() > Duration::from_secs(60) {
                                log_line(
                                    &cfg.log_path,
                                    "watchdog: speed <0.85x for 60s, restarting",
                                );
                                watchdog_kill = true;
                                let _ = child.kill();
                                break;
                            }
                        } else {
                            slow_since = None;
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {}
            }

            if PathBuf::from(&cfg.stop_file).exists() {
                stopped_by_user = true;
                log_line(&cfg.log_path, "stop-file found, stopping ffmpeg");
                let _ = child.kill();
                break;
            }
            if last_progress.elapsed() > Duration::from_secs(cfg.stall_timeout_secs) {
                log_line(
                    &cfg.log_path,
                    &format!(
                        "watchdog: no progress for {}s, restarting",
                        cfg.stall_timeout_secs
                    ),
                );
                watchdog_kill = true;
                let _ = child.kill();
                break;
            }
            match child.try_wait()? {
                Some(status) => {
                    exit_status = Some(status);
                    break;
                }
                None => {}
            }
        }
        let _ = child.wait();

        if stopped_by_user {
            state.status = "stopped".into();
            state.updated_unix = now_unix();
            save_state(cfg, &state);
            return Ok(state);
        }

        let clean_exit = exit_status.map(|s| s.success()).unwrap_or(false) && !watchdog_kill;
        if clean_exit && cfg.mode == "file" {
            state.status = "stopped".into();
            state.position_secs = 0.0;
            state.updated_unix = now_unix();
            save_state(cfg, &state);
            log_line(&cfg.log_path, "file render finished cleanly");
            return Ok(state);
        }

        // Restart path (crash, watchdog, or live encoder disconnect).
        resume_secs = state.position_secs;
        restarts += 1;
        if let Some(since) = stable_since {
            if since.elapsed() > Duration::from_secs(300) {
                restarts = 1; // long stable run: reset backoff ladder
            }
        }
        stable_since = None;
        if cfg.max_restarts > 0 && restarts > cfg.max_restarts {
            state.status = "failed".into();
            state.restarts = restarts - 1;
            state.updated_unix = now_unix();
            save_state(cfg, &state);
            log_line(&cfg.log_path, "max restarts reached, giving up");
            return Ok(state);
        }
        state.status = "restarting".into();
        state.restarts = restarts;
        state.updated_unix = now_unix();
        save_state(cfg, &state);
        let wait = backoff_secs(restarts - 1);
        log_line(
            &cfg.log_path,
            &format!("ffmpeg exited (clean={clean_exit}); restart #{restarts} in {wait}s from {resume_secs:.1}s"),
        );
        // Backoff, but stay responsive to the stop-file.
        for _ in 0..wait {
            if PathBuf::from(&cfg.stop_file).exists() {
                state.status = "stopped".into();
                save_state(cfg, &state);
                return Ok(state);
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

fn read_until_either(reader: &mut impl BufRead, buf: &mut Vec<u8>) -> std::io::Result<usize> {
    let mut total = 0;
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            return Ok(total);
        }
        if let Some(pos) = chunk.iter().position(|&b| b == b'\r' || b == b'\n') {
            buf.extend_from_slice(&chunk[..pos]);
            reader.consume(pos + 1);
            return Ok(total + pos + 1);
        }
        let len = chunk.len();
        buf.extend_from_slice(chunk);
        reader.consume(len);
        total += len;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ffmpeg_progress() {
        let p = parse_progress(
            "frame= 1234 fps=30 q=28.0 size=   10240kB time=00:00:41.13 bitrate=8000.1kbits/s speed=1.02x",
        )
        .unwrap();
        assert_eq!(p.frame, 1234);
        assert!((p.time_secs - 41.13).abs() < 0.01);
        assert!((p.speed - 1.02).abs() < 0.001);
        assert_eq!(p.bitrate, "8000.1kbits/s");
        assert!(parse_progress("Input #0, mp3, from 'x.mp3':").is_none());
    }

    #[test]
    fn backoff_ladder_caps() {
        assert_eq!(backoff_secs(0), 2);
        assert_eq!(backoff_secs(3), 30);
        assert_eq!(backoff_secs(99), 60);
    }

    #[test]
    fn args_resume_seeks_audio_and_hides_key() {
        let cfg = SupervisorConfig {
            footage: "loop.mp4".into(),
            audio: "114.mp3".into(),
            ..Default::default()
        };
        let args = ffmpeg_args(&cfg, 123.45, Some("rtmps://example/live/SECRET"));
        let joined = args.join(" ");
        assert!(joined.contains("-ss 123.45"));
        assert!(joined.contains("-stream_loop -1"));
        // key only in the final output arg, never in filter/log material
        assert_eq!(args.last().unwrap(), "rtmps://example/live/SECRET");
    }
}
