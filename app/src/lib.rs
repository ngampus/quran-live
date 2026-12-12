//! quran-live core library (v0.2): data, ASS, FFmpeg args, supervisor.
//!
//! Subcommands:
//!   fetch --chapter N --reciter ID --out DIR   download + cache chapter data (JSON)
//!   ass   --data FILE --out FILE [--width W --height H --offset-ms MS]
//!   cmd   --footage F --audio A --ass S --mode file|rtmp [--preset P --bitrate-kbps K]
//!
//! Data source: Quran.com API v4 (words, transliteration, ID/EN word meanings,
//! ayah translations 33=Kemenag ID / 20=Saheeh EN, per-word audio segments).
//! The live app itself must run from the local cache, never from the API.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::error::Error;

const API: &str = "https://api.quran.com/api/v4";
const GOLD: &str = r"{\c&H0000D7FF&}";
const WHITE: &str = r"{\c&H00FFFFFF&}";
const MAX_WORDS_PER_PAGE: usize = 9;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Word {
    pub ar: String,
    pub tl: String,
    pub id: String,
    pub en: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Verse {
    pub key: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub words: Vec<Word>,
    /// [word_index_1based, start_ms, end_ms]
    pub segments: Vec<[i64; 3]>,
    pub tr_id: String,
    pub tr_en: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ChapterData {
    pub chapter: u32,
    pub reciter: u32,
    pub audio_url: String,
    pub verses: Vec<Verse>,
}

/// Strip HTML tags and footnote markers (`<sup ...>1</sup>` including the number).
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        if let Some(i) = rest.find("<sup") {
            out.push_str(&strip_tags(&rest[..i]));
            match rest[i..].find("</sup>") {
                Some(j) => rest = &rest[i + j + 6..],
                None => break,
            }
        } else {
            out.push_str(&strip_tags(rest));
            break;
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for c in text.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

pub fn ts(ms: i64) -> String {
    let ms = ms.max(0);
    let (h, ms) = (ms / 3_600_000, ms % 3_600_000);
    let (m, ms) = (ms / 60_000, ms % 60_000);
    let (s, cs) = (ms / 1000, (ms % 1000) / 10);
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

fn get_json(url: &str) -> Result<Value, Box<dyn Error>> {
    // Honor HTTPS_PROXY like curl/Python do (some networks require it).
    let mut builder = ureq::AgentBuilder::new();
    if let Ok(proxy_url) = std::env::var("HTTPS_PROXY").or_else(|_| std::env::var("https_proxy")) {
        if let Ok(proxy) = ureq::Proxy::new(&proxy_url) {
            builder = builder.proxy(proxy);
        }
    }
    let v: Value = builder
        .build()
        .get(url)
        .set("User-Agent", "quran-live/0.1")
        .call()?
        .into_json()?;
    Ok(v)
}

pub fn fetch_chapter(chapter: u32, reciter: u32) -> Result<ChapterData, Box<dyn Error>> {
    // key -> (words with id meanings, tr_id, tr_en)
    let mut map: BTreeMap<String, (Vec<Word>, String, String)> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();

    for lang in ["id", "en"] {
        let mut page = 1;
        loop {
            let url = format!(
                "{API}/verses/by_chapter/{chapter}?language={lang}&words=true\
                 &word_fields=text_uthmani,transliteration,translation\
                 &translations=33,20&per_page=50&page={page}"
            );
            let d = get_json(&url)?;
            for v in d["verses"].as_array().cloned().unwrap_or_default() {
                let key = v["verse_key"].as_str().unwrap_or_default().to_string();
                let words_json: Vec<&Value> = v["words"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter(|w| w["char_type_name"].as_str() == Some("word"))
                            .collect()
                    })
                    .unwrap_or_default();
                if lang == "id" {
                    if !map.contains_key(&key) {
                        order.push(key.clone());
                    }
                    let words = words_json
                        .iter()
                        .map(|w| Word {
                            ar: w["text_uthmani"].as_str().unwrap_or_default().to_string(),
                            tl: clean(w["transliteration"]["text"].as_str().unwrap_or_default()),
                            id: clean(w["translation"]["text"].as_str().unwrap_or_default()),
                            en: String::new(),
                        })
                        .collect();
                    let (mut tr_id, mut tr_en) = (String::new(), String::new());
                    for t in v["translations"].as_array().cloned().unwrap_or_default() {
                        match t["resource_id"].as_i64() {
                            Some(33) => tr_id = clean(t["text"].as_str().unwrap_or_default()),
                            Some(20) => tr_en = clean(t["text"].as_str().unwrap_or_default()),
                            _ => {}
                        }
                    }
                    map.insert(key, (words, tr_id, tr_en));
                } else if let Some(entry) = map.get_mut(&key) {
                    for (w, wj) in entry.0.iter_mut().zip(words_json.iter()) {
                        w.en = clean(wj["translation"]["text"].as_str().unwrap_or_default());
                    }
                }
            }
            if d["pagination"]["next_page"].is_null() {
                break;
            }
            page += 1;
        }
    }

    let audio = get_json(&format!(
        "{API}/chapter_recitations/{reciter}/{chapter}?segments=true"
    ))?;
    let audio_file = &audio["audio_file"];
    let audio_url = audio_file["audio_url"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let mut timing: BTreeMap<String, (i64, i64, Vec<[i64; 3]>)> = BTreeMap::new();
    for t in audio_file["timestamps"]
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        let key = t["verse_key"].as_str().unwrap_or_default().to_string();
        let segments = t["segments"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|s| {
                        let s = s.as_array()?;
                        // API sometimes emits bare repeat markers like [1]; skip them.
                        if s.len() != 3 {
                            return None;
                        }
                        Some([s[0].as_i64()?, s[1].as_i64()?, s[2].as_i64()?])
                    })
                    .collect()
            })
            .unwrap_or_default();
        timing.insert(
            key,
            (
                t["timestamp_from"].as_i64().unwrap_or(0),
                t["timestamp_to"].as_i64().unwrap_or(0),
                segments,
            ),
        );
    }

    let verses = order
        .into_iter()
        .filter_map(|key| {
            let (words, tr_id, tr_en) = map.remove(&key)?;
            let (start_ms, end_ms, segments) = timing.get(&key).cloned().unwrap_or((0, 0, vec![]));
            Some(Verse {
                key,
                start_ms,
                end_ms,
                words,
                segments,
                tr_id,
                tr_en,
            })
        })
        .collect();

    Ok(ChapterData {
        chapter,
        reciter,
        audio_url,
        verses,
    })
}

/// Build ASS subtitles. Geometry is authored at 1280x720 and scaled to height.
pub fn build_ass(data: &ChapterData, offset_ms: i64, width: u32, height: u32) -> String {
    let s = height as f64 / 720.0;
    let px = |v: f64| (v * s).round() as i64;
    let cx = width / 2;
    let mut out = format!(
        "[Script Info]\nTitle: Quran Live WBW\nScriptType: v4.00+\nPlayResX: {width}\nPlayResY: {height}\nWrapStyle: 0\nScaledBorderAndShadow: yes\n\n\
         [V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Header,DejaVu Sans,{},&H00FFFFFF,&H000000FF,&HAA000000,&H64000000,-1,0,0,0,100,100,0,0,1,2,1,8,40,40,{},1\n\
         Style: Arabic,Noto Naskh Arabic,{},&H00FFFFFF,&H000000FF,&HAA000000,&H64000000,-1,0,0,0,100,100,0,0,1,2,1,5,60,60,0,1\n\
         Style: Translit,DejaVu Sans,{},&H00E8E8E8,&H000000FF,&HAA000000,&H64000000,0,-1,0,0,100,100,0,0,1,2,1,5,60,60,0,1\n\
         Style: Meaning,DejaVu Sans,{},&H0000D7FF,&H000000FF,&HAA000000,&H64000000,-1,0,0,0,100,100,0,0,1,2,1,5,60,60,0,1\n\
         Style: Indo,DejaVu Sans,{},&H00FFFFFF,&H000000FF,&HAA000000,&H64000000,0,0,0,0,100,100,0,0,1,2,1,5,90,90,0,1\n\
         Style: English,DejaVu Sans,{},&H00CFCFCF,&H000000FF,&HAA000000,&H64000000,0,-1,0,0,100,100,0,0,1,2,1,5,90,90,0,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        px(30.0), px(28.0), px(56.0), px(27.0), px(25.0), px(26.0), px(23.0)
    );
    let ev = |start: i64, end: i64, style: &str, text: String| {
        // Negative offset = resume mid-stream: drop events already finished.
        if end + offset_ms <= 0 {
            return String::new();
        }
        format!(
            "Dialogue: 0,{},{},{},,0,0,0,,{}\n",
            ts(start + offset_ms),
            ts(end + offset_ms),
            style,
            text
        )
    };

    for v in &data.verses {
        let ayah = v.key.split(':').nth(1).unwrap_or("");
        out.push_str(&ev(
            v.start_ms,
            v.end_ms,
            "Header",
            format!(
                r"{{\an8\pos({},{})}}Surah {} · Ayah {}",
                cx,
                px(30.0),
                data.chapter,
                ayah
            ),
        ));
        out.push_str(&ev(
            v.start_ms,
            v.end_ms,
            "Indo",
            format!(r"{{\an5\pos({},{})}}{}", cx, px(560.0), v.tr_id),
        ));
        out.push_str(&ev(
            v.start_ms,
            v.end_ms,
            "English",
            format!(r"{{\an5\pos({},{})}}{}", cx, px(612.0), v.tr_en),
        ));
        for [idx, seg_start, seg_end] in &v.segments {
            let wi = (*idx - 1) as usize;
            if wi >= v.words.len() {
                continue;
            }
            let page = wi / MAX_WORDS_PER_PAGE;
            let chunk = &v.words
                [page * MAX_WORDS_PER_PAGE..((page + 1) * MAX_WORDS_PER_PAGE).min(v.words.len())];
            let local = wi - page * MAX_WORDS_PER_PAGE;
            let ar = chunk
                .iter()
                .enumerate()
                .map(|(j, w)| {
                    if j == local {
                        format!("{GOLD}{}{WHITE}", w.ar)
                    } else {
                        w.ar.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            let tl = chunk
                .iter()
                .enumerate()
                .filter(|(_, w)| !w.tl.is_empty())
                .map(|(j, w)| {
                    if j == local {
                        format!("{GOLD}{}{WHITE}", w.tl)
                    } else {
                        w.tl.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            let w = &v.words[wi];
            out.push_str(&ev(
                *seg_start,
                *seg_end,
                "Arabic",
                format!(r"{{\an5\pos({},{})}}{}", cx, px(400.0), ar),
            ));
            out.push_str(&ev(
                *seg_start,
                *seg_end,
                "Translit",
                format!(r"{{\an5\pos({},{})}}{}", cx, px(468.0), tl),
            ));
            out.push_str(&ev(
                *seg_start,
                *seg_end,
                "Meaning",
                format!(r"{{\an5\pos({},{})}}{}  ·  {}", cx, px(505.0), w.id, w.en),
            ));
        }
    }
    out
}

/// Panel + visualizer + ASS filter graph, geometry scaled from the 720p design.
pub fn filter_complex(ass_path: &str, width: u32, height: u32) -> String {
    let s = height as f64 / 720.0;
    let px = |v: f64| (v * s).round() as i64;
    let panel_x = px(70.0);
    let panel_w = width as i64 - 2 * panel_x;
    format!(
        "[0:v]scale={width}:{height},vignette=PI/4,\
         drawbox=x={panel_x}:y={py}:w={panel_w}:h={ph}:color=black@0.45:t=fill,\
         drawbox=x={panel_x}:y={py}:w={panel_w}:h={ph}:color=0xFFD700@0.35:t=2[bg];\
         [1:a]asplit=2[aout][avis];\
         [avis]showspectrum=s={spec_w}x{spec_h}:mode=combined:color=intensity:scale=cbrt:saturation=0.7,\
         scale={panel_w}:{sh}:flags=bilinear,format=rgba,colorkey=0x000000:0.25:0.15[spec];\
         [bg][spec]overlay={panel_x}:{sy},ass='{ass_path}'[vout]",
        py = px(325.0),
        ph = px(335.0),
        sh = px(52.0),
        // Visualizer rendered at half resolution then upscaled: visually
        // near-identical for a thin spectrum strip, much cheaper on CPU.
        spec_w = panel_w / 2,
        spec_h = (px(52.0) / 2).max(8),
        sy = px(652.0),
    )
}

pub mod supervisor;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_drops_footnotes_and_tags() {
        assert_eq!(
            clean("In the name of Allāh,<sup foot_note=1>1</sup> the Merciful.<sup>2</sup>"),
            "In the name of Allāh, the Merciful."
        );
        assert_eq!(clean("<b>bold</b>  text"), "bold text");
    }

    #[test]
    fn timestamps_format() {
        assert_eq!(ts(0), "0:00:00.00");
        assert_eq!(ts(6_090), "0:00:06.09");
        assert_eq!(ts(3_723_456), "1:02:03.45");
    }

    #[test]
    fn ass_highlights_active_word() {
        let data = ChapterData {
            chapter: 1,
            reciter: 7,
            audio_url: String::new(),
            verses: vec![Verse {
                key: "1:1".into(),
                start_ms: 0,
                end_ms: 6090,
                words: vec![
                    Word {
                        ar: "بِسْمِ".into(),
                        tl: "bis'mi".into(),
                        id: "dengan nama".into(),
                        en: "In (the) name".into(),
                    },
                    Word {
                        ar: "ٱللَّهِ".into(),
                        tl: "l-lahi".into(),
                        id: "Allah".into(),
                        en: "(of) Allah".into(),
                    },
                ],
                segments: vec![[1, 0, 580], [2, 580, 1409]],
                tr_id: "Dengan nama Allah".into(),
                tr_en: "In the name of Allah".into(),
            }],
        };
        let ass = build_ass(&data, 0, 1280, 720);
        assert!(ass.contains(&format!("{GOLD}بِسْمِ{WHITE}")));
        assert!(ass.contains("dengan nama  ·  In (the) name"));
        assert!(ass.contains("PlayResX: 1280"));
    }
}
