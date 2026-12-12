#!/usr/bin/env python3
"""Prototype: generate word-by-word ASS subtitles for one surah.

Data: Quran.com API v4 (legacy, no auth)
  - words: text_uthmani + transliteration + word translation (id / en)
  - ayah translations: 33 = Indonesian (Kemenag), 20 = English (Saheeh Intl)
  - audio segments: chapter_recitations/{reciter}/{chapter}?segments=true
    segments = [[word_index_1based, start_ms, end_ms], ...]

Usage: gen_ass.py [chapter] [reciter_id] [out.ass]
Default: Al-Fatihah (1), Mishary Rashid Alafasy (7)
"""
import json
import re
import sys
import urllib.request

API = "https://api.quran.com/api/v4"
GOLD = r"{\c&H0000D7FF&}"
WHITE = r"{\c&H00FFFFFF&}"
MAX_WORDS_PER_PAGE = 9  # chunk long ayahs so Arabic never overflows


def get(url):
    req = urllib.request.Request(url, headers={"User-Agent": "quran-live-prototype"})
    with urllib.request.urlopen(req, timeout=30) as r:
        return json.load(r)


def clean(text):
    text = re.sub(r"<sup[^>]*>.*?</sup>", "", text or "")  # drop footnote numbers too
    text = re.sub(r"<[^>]+>", "", text)
    return text.replace("\n", " ").strip()


def ts(ms):
    ms = max(0, int(ms))
    h, ms = divmod(ms, 3600000)
    m, ms = divmod(ms, 60000)
    s, cs = divmod(ms, 1000)
    return f"{h}:{m:02d}:{s:02d}.{cs // 10:02d}"


def fetch(chapter, reciter):
    verses = {}
    for lang in ("id", "en"):
        page = 1
        while True:
            d = get(
                f"{API}/verses/by_chapter/{chapter}?language={lang}&words=true"
                f"&word_fields=text_uthmani,transliteration,translation"
                f"&translations=33,20&per_page=50&page={page}"
            )
            for v in d["verses"]:
                entry = verses.setdefault(v["verse_key"], {"words": [], "tr": {}})
                if lang == "id":
                    entry["words"] = [
                        {
                            "ar": w["text_uthmani"],
                            "tl": clean((w.get("transliteration") or {}).get("text")),
                            "id": clean((w.get("translation") or {}).get("text")),
                            "type": w.get("char_type_name"),
                        }
                        for w in v["words"]
                        if w.get("char_type_name") == "word"
                    ]
                    for t in v.get("translations", []):
                        entry["tr"][t["resource_id"]] = clean(t["text"])
                else:
                    en_words = [
                        clean((w.get("translation") or {}).get("text"))
                        for w in v["words"]
                        if w.get("char_type_name") == "word"
                    ]
                    for w, en in zip(entry["words"], en_words):
                        w["en"] = en
            if not d["pagination"].get("next_page"):
                break
            page += 1

    audio = get(f"{API}/chapter_recitations/{reciter}/{chapter}?segments=true")["audio_file"]
    return verses, audio


HEADER = """[Script Info]
Title: Quran Live WBW prototype
ScriptType: v4.00+
PlayResX: 1280
PlayResY: 720
WrapStyle: 0
ScaledBorderAndShadow: yes

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Header,DejaVu Sans,30,&H00FFFFFF,&H000000FF,&HAA000000,&H64000000,-1,0,0,0,100,100,0,0,1,2,1,8,40,40,28,1
Style: Arabic,Noto Naskh Arabic,56,&H00FFFFFF,&H000000FF,&HAA000000,&H64000000,-1,0,0,0,100,100,0,0,1,2,1,5,60,60,0,1
Style: Translit,DejaVu Sans,27,&H00E8E8E8,&H000000FF,&HAA000000,&H64000000,0,-1,0,0,100,100,0,0,1,2,1,5,60,60,0,1
Style: Meaning,DejaVu Sans,25,&H0000D7FF,&H000000FF,&HAA000000,&H64000000,-1,0,0,0,100,100,0,0,1,2,1,5,60,60,0,1
Style: Indo,DejaVu Sans,26,&H00FFFFFF,&H000000FF,&HAA000000,&H64000000,0,0,0,0,100,100,0,0,1,2,1,5,90,90,0,1
Style: English,DejaVu Sans,23,&H00CFCFCF,&H000000FF,&HAA000000,&H64000000,0,-1,0,0,100,100,0,0,1,2,1,5,90,90,0,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
"""


def event(start, end, style, text):
    return f"Dialogue: 0,{ts(start)},{ts(end)},{style},,0,0,0,,{text}"


def build_ass(chapter, verses, audio):
    lines = [HEADER]
    total_end = 0
    for t in audio.get("timestamps", []):
        key = t["verse_key"]
        v = verses.get(key)
        if not v:
            continue
        segs = t.get("segments") or []
        words = v["words"]
        start, end = t["timestamp_from"], t["timestamp_to"]
        total_end = max(total_end, end)
        # header + ayah translations stay for the whole ayah
        lines.append(event(start, end, "Header",
                           rf"{{\an8\pos(640,30)}}Surah {chapter} · Ayah {key.split(':')[1]}"))
        lines.append(event(start, end, "Indo",
                           rf"{{\an5\pos(640,560)}}{v['tr'].get(33, '')}"))
        lines.append(event(start, end, "English",
                           rf"{{\an5\pos(640,612)}}{v['tr'].get(20, '')}"))
        # one event set per recited word
        for seg in segs:
            if len(seg) != 3:  # API sometimes emits bare repeat markers like [1]
                continue
            idx, seg_start, seg_end = seg
            wi = idx - 1
            if wi >= len(words):
                continue
            page = wi // MAX_WORDS_PER_PAGE
            chunk = words[page * MAX_WORDS_PER_PAGE:(page + 1) * MAX_WORDS_PER_PAGE]
            local = wi - page * MAX_WORDS_PER_PAGE
            ar = " ".join(
                f"{GOLD}{w['ar']}{WHITE}" if j == local else w["ar"]
                for j, w in enumerate(chunk)
            )
            tl = " ".join(
                f"{GOLD}{w['tl']}{WHITE}" if j == local else w["tl"]
                for j, w in enumerate(chunk) if w["tl"]
            )
            w = words[wi]
            lines.append(event(seg_start, seg_end, "Arabic",
                               rf"{{\an5\pos(640,400)}}{ar}"))
            lines.append(event(seg_start, seg_end, "Translit",
                               rf"{{\an5\pos(640,468)}}{tl}"))
            lines.append(event(seg_start, seg_end, "Meaning",
                               rf"{{\an5\pos(640,505)}}{w['id']}  ·  {w.get('en', '')}"))
    return "\n".join(lines) + "\n", total_end


if __name__ == "__main__":
    chapter = int(sys.argv[1]) if len(sys.argv) > 1 else 1
    reciter = int(sys.argv[2]) if len(sys.argv) > 2 else 7
    out = sys.argv[3] if len(sys.argv) > 3 else f"surah-{chapter}.ass"
    verses, audio = fetch(chapter, reciter)
    ass, total = build_ass(chapter, verses, audio)
    with open(out, "w", encoding="utf-8") as f:
        f.write(ass)
    print(f"audio_url={audio['audio_url']}")
    print(f"verses={len(verses)} duration_ms={total} ass={out}")
