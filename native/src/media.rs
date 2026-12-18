use crate::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use lofty::{
    config::WriteOptions,
    picture::{MimeType, Picture, PictureType},
    prelude::*,
    tag::{Tag, TagType},
};

const MAX_IMAGE: usize = 6 << 20;
pub fn picture(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.len() > MAX_IMAGE {
        return None;
    }
    if bytes.starts_with(b"\xff\xd8\xff") {
        Some(("jpg", "image/jpeg"))
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("png", "image/png"))
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some(("webp", "image/webp"))
    } else {
        None
    }
}
fn image(url: &str, r: &str) -> Option<Vec<u8>> {
    let bytes = net::fetch(url, r, "", &[], MAX_IMAGE).ok()?;
    picture(&bytes)?;
    Some(bytes)
}
pub fn cover(t: &V, lookup: bool) -> Option<Vec<u8>> {
    let url = s(&t["cover_url"]);
    if t["source"] == "netease" && url.contains("param=240y240") {
        let url = url.replacen("http:", "https:", 1);
        let r = "https://music.163.com/";
        if let Some(data) = image(&url.replace("240y240", "900y900"), r).or_else(|| image(&url, r))
        {
            return Some(data);
        }
    } else if let Some(data) = image(url, "") {
        return Some(data);
    }
    if !lookup {
        return None;
    }
    let q = net::encode(&format!("{} {}", s(&t["artist_text"]), s(&t["title"])));
    let res = net::get(
        &format!("https://itunes.apple.com/search?term={q}&media=music&entity=song&limit=1"),
        "",
    )
    .ok()?;
    image(
        &s(&res["results"][0]["artworkUrl100"]).replace("100x100", "600x600"),
        "",
    )
}
pub fn embedded(path: &Path, art: bool) -> Option<Vec<u8>> {
    let audio = lofty::read_from_path(path).ok()?;
    for tag in audio.tags() {
        if art {
            if let Some(p) = tag.pictures().iter().find(|p| picture(p.data()).is_some()) {
                return Some(p.data().into());
            }
        } else if let Some(text) = tag.get_string(&ItemKey::Lyrics) {
            return Some(text.as_bytes().into());
        }
    }
    None
}
pub fn tags(path: &Path) -> Result<V> {
    let mut out = json!({});
    let audio = lofty::read_from_path(path)?;
    for tag in audio.tags() {
        for (k, field) in [
            ("artist_text", ItemKey::TrackArtist),
            ("title", ItemKey::TrackTitle),
            ("album", ItemKey::AlbumTitle),
            ("lrc", ItemKey::Lyrics),
        ] {
            let value = tag.get_strings(&field).collect::<Vec<_>>().join(" / ");
            if !value.is_empty() && out[k].is_null() {
                out[k] = json!(
                    value
                        .chars()
                        .take(if k == "lrc" { 500000 } else { 500 })
                        .collect::<String>()
                )
            }
        }
        if out["art"].is_null()
            && let Some(p) = tag.pictures().first()
            && let Some((_, mime)) = picture(p.data())
        {
            out["art"] = json!(format!("data:{mime};base64,{}", STANDARD.encode(p.data())));
        }
    }
    Ok(out)
}
pub fn write_tags(path: &Path, t: &V, lrc: &str, art: &[u8]) -> Result<()> {
    let kind = match path.extension().and_then(|x| x.to_str()) {
        Some("mp3") => TagType::Id3v2,
        Some("flac" | "ogg" | "opus") => TagType::VorbisComments,
        Some("m4a") => TagType::Mp4Ilst,
        _ => return Ok(()),
    };
    let mut tag = Tag::new(kind);
    tag.set_title(s(&t["title"]).into());
    tag.set_artist(s(&t["artist_text"]).into());
    if !s(&t["album"]).is_empty() {
        tag.set_album(s(&t["album"]).into())
    }
    if !lrc.is_empty() {
        tag.insert_text(ItemKey::Lyrics, lrc.into());
    }
    if let Some((_, mime)) = picture(art) {
        tag.push_picture(Picture::new_unchecked(
            PictureType::CoverFront,
            Some(MimeType::from_str(mime)),
            None,
            art.to_vec(),
        ));
    }
    tag.save_to_path(path, WriteOptions::default())?;
    Ok(())
}
pub fn validate(path: &Path, expected: f64) -> Result<()> {
    let size = path.metadata()?.len();
    if size < 32768 {
        return Err("文件太小，可能只拿到了试听片段".into());
    }
    let audio = lofty::probe::Probe::open(path)?.guess_file_type()?.read()?;
    let seconds = audio.properties().duration().as_secs_f64();
    if expected >= 30.
        && seconds > 0.
        && (seconds < (expected * 0.6).min(expected - 15.) || size as f64 * 8. / seconds < 48000.)
    {
        return Err(format!("音频时长或码率异常，仅 {seconds:.0} 秒，已丢弃").into());
    }
    Ok(())
}
pub fn name(t: &V) -> String {
    let raw = format!(
        "{} - {}",
        s(&t["artist_text"]).replace(" / ", "、"),
        s(&t["title"])
    );
    let text: String = raw
        .chars()
        .filter(|c| !matches!(*c,'\u{1f000}'..='\u{1faff}'|'\u{2600}'..='\u{27bf}'|'\u{fe0f}'))
        .map(|c| {
            if c.is_control() || "\\/:*?\"<>|".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let mut name = text.split_whitespace().collect::<Vec<_>>().join(" ");
    name.truncate(name.floor_char_boundary(180));
    let name = name.trim_matches([' ', '.']);
    if name.is_empty() {
        "未命名".into()
    } else {
        name.into()
    }
}
pub fn audio_mime(p: &Path) -> Option<&'static str> {
    Some(match p.extension()?.to_str()?.to_lowercase().as_str() {
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "wav" => "audio/wav",
        "aiff" | "aif" => "audio/aiff",
        "ogg" | "opus" | "oga" => "audio/ogg",
        "wma" => "audio/x-ms-wma",
        "ape" => "audio/ape",
        "alac" => "audio/alac",
        _ => return None,
    })
}
pub fn decode_lrc(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.trim_start_matches('\u{feff}').into();
    }
    // 纯 Rust GB18030 解码：NDK sysroot 没有 iconv，改用 encoding_rs 内置映射表。
    let (text, _, _) = encoding_rs::GB18030.decode(bytes);
    text.trim_start_matches('\u{feff}').into()
}
