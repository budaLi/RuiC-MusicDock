use crate::{net::*, *};
use std::collections::{BTreeMap, HashSet};
pub const SITES: &str = include_str!("../sources.json");
const WY: &str = "https://music.163.com/";
const QQ: &str = "https://y.qq.com/";
const FMA: &str = "https://freemusicarchive.org/";
const CC: &str = "https://ccmixter.org/";
const JAM: &str = "https://www.jamendo.com/";
pub fn label(q: &str) -> &'static str {
    match q {
        "flac" => "无损",
        "320k" => "320K",
        "192k" => "192K",
        "128k" => "128K",
        _ => "未知",
    }
}
fn qualities(flac: bool, high: bool) -> &'static [&'static str] {
    if flac {
        &["flac", "320k", "128k"]
    } else if high {
        &["320k", "128k"]
    } else {
        &["128k"]
    }
}
fn quality(ext: &str, br: u64) -> &'static str {
    match ext {
        "flac" | "wav" | "aif" | "aiff" | "ape" | "alac" => "flac",
        _ if br >= 256 => "320k",
        _ if br >= 160 => "192k",
        _ => "128k",
    }
}
fn ext(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    match path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_lowercase()
        .as_str()
    {
        "oga" => "ogg".into(),
        s @ ("wav" | "flac" | "m4a" | "mp3" | "aac" | "ogg" | "opus" | "wma" | "aiff" | "aif"
        | "ape" | "alac") => s.into(),
        _ => "mp3".into(),
    }
}
pub fn list(v: &V) -> &[V] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn id(v: &V) -> String {
    if v.is_number() {
        v.to_string()
    } else {
        s(v).into()
    }
}
fn number(v: &V) -> u64 {
    v.as_u64()
        .or_else(|| v.as_f64().map(|n| n as u64))
        .unwrap_or_else(|| s(v).parse::<f64>().unwrap_or_default() as u64)
}
fn duration(v: &V) -> u64 {
    if s(v).contains(':') {
        s(v).split(':').take(3).fold(0u64, |a, x| {
            a.saturating_mul(60)
                .saturating_add(x.parse::<f64>().unwrap_or(0.) as u64)
        })
    } else {
        number(v)
    }
}
fn any<'a>(v: &'a V, keys: &[&str]) -> &'a V {
    keys.iter()
        .map(|k| &v[*k])
        .find(|x| !x.is_null() && **x != "" && !x.as_array().is_some_and(Vec::is_empty))
        .unwrap_or(&V::Null)
}
fn unescape(text: &str) -> String {
    let mut out = String::new();
    for (i, part) in text.split('&').enumerate() {
        if i > 0 {
            if let Some((entity, rest)) = part.split_once(';') {
                let c = match entity {
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "amp" => Some('&'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some(' '),
                    _ if entity.starts_with("#x") => u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32),
                    _ => entity
                        .strip_prefix('#')
                        .and_then(|n| n.parse().ok())
                        .and_then(char::from_u32),
                };
                if let Some(c) = c {
                    out.push(c);
                    out.push_str(rest);
                    continue;
                }
            }
            out.push('&');
        }
        out.push_str(part)
    }
    out
}
fn clean(t: &str) -> String {
    let mut body = String::new();
    let mut rest = t;
    while let Some((before, after)) = rest.split_once('<') {
        let Some((_, tail)) = after.split_once('>') else {
            break;
        };
        body.push_str(before);
        rest = tail;
    }
    body.push_str(rest);
    unescape(&body)
        .replace("\\u0026", "&")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn norm(t: &str) -> String {
    t.to_lowercase()
        .chars()
        .filter(|x| x.is_alphanumeric())
        .collect()
}
fn names(v: &V) -> Vec<String> {
    list(v).iter().map(|x| clean(s(&x["name"]))).collect()
}
fn one(t: &str) -> Vec<String> {
    vec![clean(t)]
}

// 第一项仅含前端可见字段；直链和解析参数只存入临时曲目表。
#[derive(Clone)]
pub struct Track(pub V, pub V);
#[allow(clippy::too_many_arguments)]
fn track(
    src: &str,
    key: String,
    title: &str,
    mut artists: Vec<String>,
    album: &str,
    dur: u64,
    pic: &str,
    q: &[&str],
    private: V,
) -> Track {
    artists.retain(|s| !s.is_empty());
    if artists.is_empty() {
        artists.push("未知艺术家".into())
    }
    let title = clean(title);
    Track(
        json!({"source":src,"source_id":key,"uid":format!("{src}:{key}"),"title":if title.is_empty(){"未知曲目"}else{&title},
        "artists":artists,"artist_text":artists.join(" / "),"album":clean(album),"duration":dur,
        "cover_url":pic,"qualities":q,"max_quality":q[0],"max_quality_label":label(q[0]),"lossless":q[0]=="flac"}),
        private,
    )
}
fn parse_song(src: &str, x: &V, playlist: bool) -> Option<Track> {
    let t = match src {
        "netease" => {
            let album = any(x, &["al", "album"]);
            let mut pic = s(&album["picUrl"]).to_owned();
            if let Some(rest) = pic.strip_prefix("http://") {
                pic = format!("https://{rest}");
            }
            if !pic.is_empty() && !pic.contains('?') {
                pic.push_str("?param=240y240")
            }
            let br = number(&x["privilege"]["maxbr"]);
            track(
                src,
                id(&x["id"]),
                s(&x["name"]),
                names(any(x, &["ar", "artists"])),
                s(&album["name"]),
                number(any(x, &["dt", "duration"])) / 1000,
                &pic,
                qualities(
                    br >= 999000 || x["sqMusic"].is_object(),
                    br >= 320000 || x["hMusic"].is_object(),
                ),
                V::Null,
            )
        }
        "kuwo" => {
            let key =
                id(any(x, &["DC_TARGETID", "MUSICRID", "rid", "musicrid"])).replace("MUSIC_", "");
            let mut pic = s(any(
                x,
                &["web_albumpic_short", "PICPATH", "pic", "albumpic"],
            ))
            .to_string();
            if !pic.is_empty() && !http_url(&pic) {
                pic = format!(
                    "https://img1.kuwo.cn/star/albumcover/{}",
                    pic.trim_start_matches('/')
                )
            }
            let f = s(&x["FORMATS"]).to_uppercase();
            track(
                src,
                key,
                s(any(x, &["SONGNAME", "NAME", "name"])),
                one(s(any(x, &["ARTIST", "artist"]))),
                s(any(x, &["ALBUM", "album"])),
                number(any(x, &["DURATION", "duration"])),
                &pic,
                qualities(
                    f.contains("FLAC"),
                    playlist || ["MUS3", "MP3H", "MP3320"].iter().any(|k| f.contains(k)),
                ),
                V::Null,
            )
        }
        "qq" => {
            let mid = s(&x["albummid"]);
            let pic = if mid.is_empty() {
                String::new()
            } else {
                format!("https://y.gtimg.cn/music/photo_new/T002R300x300M000{mid}.jpg")
            };
            track(
                src,
                id(&x["songmid"]),
                s(any(x, &["songname", "title", "name"])),
                names(&x["singer"]),
                s(&x["albumname"]),
                number(&x["interval"]),
                &pic,
                qualities(
                    number(&x["sizeflac"]) > 0 || number(&x["sizehires"]) > 0,
                    playlist || number(&x["size320"]) > 0,
                ),
                V::Null,
            )
        }
        "kugou" => {
            // 酷狗接口返回的封面带 {size} 占位符，需替换为实际尺寸才能访问。
            let pic = s(&x["Image"]).replace("{size}", "120");
            let high = |k: &str| {
                !s(&x[format!("{k}FileHash")]).is_empty()
                    || number(&x[format!("{k}Privilege")]) >= 5
            };
            let pic = if let Some(rest) = pic.strip_prefix("//") {
                format!("https:{rest}")
            } else if let Some(rest) = pic.strip_prefix("http://") {
                format!("https://{rest}")
            } else {
                pic
            };
            track(
                src,
                id(any(x, &["FileHash", "EMixSongID"])),
                s(&x["SongName"]),
                one(s(&x["SingerName"])),
                s(&x["AlbumName"]),
                number(&x["Duration"]),
                &pic,
                qualities(high("SQ"), high("HQ")),
                V::Null,
            )
        }
        "5sing" => {
            let song = id(&x["songId"]);
            if song.is_empty() {
                return None;
            }
            let kind = x["typeEname"].as_str().unwrap_or("yc");
            track(
                src,
                format!("{song}:{kind}"),
                s(&x["songName"]),
                one(s(&x["singer"])),
                s(&x["typeName"]),
                0,
                "",
                qualities(
                    false,
                    matches!(x["ext"].as_str().unwrap_or("mp3"), "mp3" | "flac" | "wav"),
                ),
                V::Null,
            )
        }
        "audius" => {
            if x["is_streamable"] == false {
                return None;
            }
            track(
                src,
                id(&x["id"]),
                s(&x["title"]),
                one(s(&x["user"]["name"])),
                x["genre"].as_str().unwrap_or("Audius"),
                duration(&x["duration"]),
                s(any(&x["artwork"], &["480x480", "1000x1000", "150x150"])),
                qualities(false, true),
                V::Null,
            )
        }
        "ccmixter" => {
            let mut files = Vec::new();
            for f in list(&x["files"]) {
                let url = s(&f["download_url"]);
                let props = &f["file_format_info"];
                let e = props["default-ext"]
                    .as_str()
                    .filter(|e| !e.is_empty())
                    .unwrap_or_else(|| s(&f["file_name"]).rsplit('.').next().unwrap_or(""))
                    .to_lowercase();
                if http_url(url) && matches!(e.as_str(), "mp3" | "flac" | "ogg" | "wav" | "m4a") {
                    files.push(json!({"url":url,"ext":e,"duration":duration(&props["ps"])}));
                }
            }
            files.sort_by_key(|v| v["ext"] != "flac");
            let first = files.first()?;
            track(
                src,
                id(&x["upload_id"]),
                s(&x["upload_name"]),
                one(s(&x["user_name"])),
                "ccMixter",
                number(&first["duration"]),
                "",
                if first["ext"] == "flac" {
                    &["flac", "320k"]
                } else {
                    &["320k"]
                },
                V::Array(files),
            )
        }
        "wikimedia" => {
            let f = &x["imageinfo"][0];
            let url = s(&f["url"]);
            let mime = s(&f["mime"]);
            if !http_url(url) || !(mime.starts_with("audio/") || mime == "application/ogg") {
                return None;
            }
            let title = s(&x["title"]).trim_start_matches("File:");
            let title = title
                .rsplit_once('.')
                .map_or(title, |a| a.0)
                .replace('_', " ");
            let mut e = ext(url);
            if mime.contains("ogg") {
                e = "ogg".into()
            }
            let q = quality(&e, if e == "mp3" { 320 } else { 128 });
            track(
                src,
                id(&x["pageid"]),
                &title,
                one(f["extmetadata"]["Artist"]["value"]
                    .as_str()
                    .unwrap_or("Wikimedia Commons")),
                "Wikimedia Commons",
                duration(&f["duration"]),
                "",
                if q == "flac" {
                    &["flac", "320k"]
                } else {
                    qualities(false, q == "320k")
                },
                json!({"url":url,"ext":e}),
            )
        }
        "jamendo" => {
            let pic = ["big", "small"]
                .iter()
                .map(|g| {
                    s(any(
                        &x["cover"][*g],
                        &[
                            "size600", "size400", "size300", "size200", "size175", "size150",
                        ],
                    ))
                })
                .find(|p| !p.is_empty())
                .unwrap_or("");
            track(
                src,
                id(&x["id"]),
                s(&x["name"]),
                one(s(&x["artist"]["name"])),
                s(&x["album"]["name"]),
                duration(&x["duration"]),
                pic,
                &["128k"],
                V::Null,
            )
        }
        _ => return None,
    };
    (!s(&t.0["source_id"]).is_empty()).then_some(t)
}
fn jam(path: &str, params: &str) -> Result<V> {
    let nonce = format!("0.{}", random());
    let input = format!("{path}{nonce}");
    // 纯 Rust SHA-1 计算公开接口所需的请求摘要（CommonCrypto 仅限 Apple 平台）。
    use sha1::{Digest, Sha1};
    let mut hasher = Sha1::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    let hex = digest
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    json_req(
        &format!("https://www.jamendo.com{path}?{params}"),
        "https://www.jamendo.com/search",
        "",
        &[
            "x-jam-version: 4rkl5f",
            "x-requested-with: XMLHttpRequest",
            "accept: application/json, text/plain, */*",
            &format!("x-jam-call: ${hex}*{nonce}~"),
        ],
    )
}
fn fma_rows(html: &str) -> impl Iterator<Item = (V, &str)> {
    html.split("data-track-info='").skip(1).filter_map(|part| {
        let (item, tail) = part.split_once('\'')?;
        Some((serde_json::from_str(&unescape(item)).ok()?, tail))
    })
}
fn fma_search(html: &str, limit: usize) -> Vec<Track> {
    fma_rows(html)
        .filter(|(v, _)| !id(&v["id"]).is_empty() && http_url(s(&v["url"])))
        .take(limit)
        .map(|(v, tail)| {
            let clock = tail
                .split(|c: char| !c.is_ascii_digit() && c != ':')
                .find(|x| {
                    x.split_once(':')
                        .is_some_and(|(m, s)| m.len() <= 2 && !m.is_empty() && s.len() == 2)
                })
                .unwrap_or("");
            track(
                "fma",
                id(&v["id"]),
                s(&v["title"]),
                one(s(&v["artistName"])),
                "",
                duration(&json!(clock)),
                "",
                qualities(false, true),
                v["url"].clone(),
            )
        })
        .collect()
}
fn archive_item(doc: &V, meta: &V, limit: usize) -> Vec<Track> {
    let key = s(&doc["identifier"]);
    let info = &meta["metadata"];
    let title = info["title"].as_str().unwrap_or(s(&doc["title"]));
    let creator = if info["creator"].is_null() {
        &doc["creator"]
    } else {
        &info["creator"]
    };
    let artist = if creator.is_array() {
        list(creator).iter().map(s).collect::<Vec<_>>().join(" / ")
    } else {
        s(creator).into()
    };
    let mut best = BTreeMap::new();
    for file in list(&meta["files"]) {
        let name = s(&file["name"]);
        let Some((stem, _)) = name.rsplit_once('.') else {
            continue;
        };
        let lower = stem.to_lowercase();
        if lower.contains("spectrogram")
            || lower.contains("__ia_thumb")
            || ["_sample", "-sample", "_preview", ".sample"]
                .iter()
                .any(|a| lower.ends_with(a))
        {
            continue;
        }
        let fmt = s(&file["format"]).to_lowercase();
        let Some(rank) = [
            "flac",
            "vbr mp3",
            "mp3",
            "128kbps mp3",
            "ogg vorbis",
            "aiff",
        ]
        .iter()
        .position(|k| *k == fmt) else {
            continue;
        };
        if best.get(stem).is_none_or(|(r, _)| *r > rank) {
            best.insert(stem, (rank, file));
        }
    }
    let single = best.len() == 1;
    best.into_iter()
        .take(limit)
        .map(|(stem, (_, f))| {
            let name = s(&f["name"]);
            let e = ext(name);
            let dur = duration(&f["length"]);
            let br = number(&f["size"])
                .saturating_mul(8)
                .checked_div(dur)
                .unwrap_or(0)
                / 1000;
            let title = if single {
                title.into()
            } else {
                format!(
                    "{title} · {}",
                    f["title"].as_str().unwrap_or(stem).replace('_', " ")
                )
            };
            let url = format!(
                "https://archive.org/download/{}/{}",
                encode(key),
                encode(name).replace("%2F", "/")
            );
            track(
                "internetarchive",
                format!("{key}/{name}"),
                &title,
                one(&artist),
                s(&doc["title"]),
                dur,
                &format!("https://archive.org/services/img/{}", encode(key)),
                &[quality(&e, if br == 0 { 192 } else { br })],
                json!({"url":url,"ext":e}),
            )
        })
        .collect()
}
fn archive(q: &str, limit: usize) -> Result<Vec<Track>> {
    let mut keyword = String::new();
    for c in q.chars() {
        if "+-&|!(){}[]^\"~*?:\\/".contains(c) {
            keyword.push('\\')
        }
        keyword.push(c)
    }
    let query = encode(&format!(
        "title:({keyword}) AND mediatype:(audio) AND collection:(netlabels OR audio_music OR 78rpm OR etree OR opensource_audio)"
    ));
    let data = get(
        &format!(
            "https://archive.org/advancedsearch.php?q={query}&fl%5B%5D=identifier&fl%5B%5D=title&fl%5B%5D=creator&rows={}&page=1&output=json&sort%5B%5D=downloads%20desc",
            limit.clamp(6, 8)
        ),
        "",
    )?;
    let docs = list(&data["response"]["docs"]);
    let each = limit.div_ceil(docs.len().max(1));
    let mut rows = Vec::new();
    std::thread::scope(|scope| {
        let handles: Vec<_> = docs
            .iter()
            .take(8)
            .map(|doc| {
                scope.spawn(move || {
                    let url = format!(
                        "https://archive.org/metadata/{}",
                        encode(s(&doc["identifier"]))
                    );
                    get(&url, "")
                        .map(|v| archive_item(doc, &v, each))
                        .unwrap_or_default()
                })
            })
            .collect();
        for handle in handles {
            rows.extend(handle.join().unwrap_or_default())
        }
    });
    rows.truncate(limit);
    Ok(rows)
}
pub fn search(src: &str, keyword: &str, n: usize) -> Result<Vec<Track>> {
    let q = encode(keyword);
    let data = match src {
        "netease" => json_req(
            "https://music.163.com/api/cloudsearch/pc",
            WY,
            &format!("s={q}&type=1&limit={n}&offset=0"),
            &[],
        )?,
        "kuwo" => get(
            &format!(
                "http://search.kuwo.cn/r.s?all={q}&ft=music&itemset=web_2013&client=kt&pn=0&rn={n}&rformat=json&encoding=utf8"
            ),
            "http://www.kuwo.cn/",
        )?,
        "qq" => get(
            &format!(
                "https://c.y.qq.com/soso/fcgi-bin/client_search_cp?p=1&n={n}&w={q}&format=json&cr=1"
            ),
            QQ,
        )?,
        "kugou" => get(
            &format!(
                "https://songsearch.kugou.com/song_search_v2?keyword={q}&page=1&pagesize={n}&platform=WebFilter&userid=-1&clientver=2000&iscorrection=1&privilege_filter=0&filter=10&token=&appid=1014&signature="
            ),
            "",
        )?,
        "5sing" => get(
            &format!(
                "http://search.5sing.kugou.com/home/json?keyword={q}&sort=1&page=1&filter=0&type=0"
            ),
            "http://5sing.kugou.com/",
        )?,
        "audius" => get(
            &format!(
                "https://api.audius.co/v1/tracks/search?query={q}&limit={n}&app_name=MusicDock"
            ),
            "",
        )?,
        "ccmixter" => get(&format!("{CC}api/query?f=json&search={q}&limit={n}"), "")?,
        "wikimedia" => get(
            &format!(
                "https://commons.wikimedia.org/w/api.php?action=query&format=json&generator=search&gsrsearch=filetype%3Aaudio%20{q}&gsrnamespace=6&gsrlimit={n}&prop=imageinfo&iiprop=url%7Csize%7Cmime%7Cextmetadata%7Cdimensions&iiextmetadatafilter=Artist%7CLicenseShortName%7CImageDescription"
            ),
            "",
        )?,
        "jamendo" => jam(
            "/api/search",
            &format!("query={q}&type=track&limit={n}&identities=www&offset=0"),
        )?,
        "fma" => {
            return Ok(fma_search(
                &text(
                    &format!("{FMA}search?quicksearch={q}&pageSize={}&page=1", n.max(6)),
                    FMA,
                )?,
                n,
            ));
        }
        "internetarchive" => return archive(keyword, n),
        _ => return Err("未知音源".into()),
    };
    let rows = match src {
        "netease" => &data["result"]["songs"],
        "kuwo" => any(&data, &["abslist", "musiclist"]),
        "qq" => &data["data"]["song"]["list"],
        "5sing" => &data["list"],
        "audius" => &data["data"],
        "kugou" => &data["data"]["lists"],
        "wikimedia" => {
            let mut pages: Vec<_> = data["query"]["pages"]
                .as_object()
                .into_iter()
                .flat_map(|o| o.values())
                .collect();
            pages.sort_by_key(|p| number(&p["index"]));
            return Ok(pages
                .into_iter()
                .filter_map(|x| parse_song(src, x, false))
                .take(n)
                .collect());
        }
        _ => &data,
    };
    let mut seen = HashSet::new();
    let mut tracks: Vec<_> = list(rows)
        .iter()
        .filter_map(|x| parse_song(src, x, false))
        .filter(|t| seen.insert(s(&t.0["uid"]).to_string()))
        .collect();
    let words: Vec<_> = keyword.split_whitespace().map(norm).collect();
    let target = norm(keyword);
    tracks.sort_by_cached_key(|t| {
        let title = norm(s(&t.0["title"]));
        let both = format!("{}{}", title, norm(s(&t.0["artist_text"])));
        let hits = |hay: &str| words.iter().filter(|k| hay.contains(k.as_str())).count();
        let penalty = [
            "伴奏", "翻唱", "原唱", "cover", "karaoke", "ktv", "纯音乐",
            "live", "现场", "演唱会", "dj", "remix", "片段", "demo", "抖音",
        ]
        .iter()
        .any(|k| title.contains(k));
        // 独唱曲目且歌手名直接命中搜索词（如搜「周杰伦」）时排序加成，官方独唱版优先
        let artist_solo = t.0["artists"].as_array().map_or(false, |a| {
            a.len() == 1
                && a[0].is_string()
                && words.iter().any(|w| norm(a[0].as_str().unwrap_or_default()) == *w)
        });
        std::cmp::Reverse((
            title == target,
            !penalty,
            artist_solo,
            hits(&both) == words.len(),
            hits(&title),
            hits(&both),
            t.0["lossless"] == true,
        ))
    });
    tracks.truncate(n);
    Ok(tracks)
}

pub struct Target {
    pub url: String,
    pub ext: String,
    pub quality: String,
    pub provider: &'static str,
    pub referer: &'static str,
}
fn target(
    url: &str,
    format: &str,
    q: &str,
    provider: &'static str,
    referer: &'static str,
) -> Result<Target> {
    if !http_url(url) {
        return Err("没有公开可用的音频地址，可能需要会员".into());
    }
    let format = if format.is_empty() {
        ext(url)
    } else {
        ext(&format!("x.{format}"))
    };
    Ok(Target {
        url: url.to_string(),
        ext: format,
        quality: q.into(),
        provider,
        referer,
    })
}
pub fn resolve(t: &mut Track, high: bool, mirror: bool) -> Result<Target> {
    let src = s(&t.0["source"]);
    let key = s(&t.0["source_id"]);
    let k = encode(key);
    match src {
        "netease" => {
            if high && mirror {
                static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
                let _lock = SERIAL.lock().unwrap();
                let url = format!(
                    "https://music-api.gdstudio.xyz/api.php?types=url&source=netease&id={k}&br=999"
                );
                if let Ok(v) = json_req(
                    &url,
                    "https://music.gdstudio.xyz/",
                    "",
                    &[
                        "Origin: https://music.gdstudio.xyz",
                        "Accept: application/json, text/plain, */*",
                    ],
                ) {
                    let url = s(&v["url"]);
                    if http_url(url)
                        && (url.to_lowercase().contains("flac") || number(&v["br"]) >= 900)
                    {
                        return target(url, "flac", "flac", "GD 音乐台 · 公开镜像", "");
                    }
                }
            }
            let args = format!("ids=%5B{k}%5D&level=exhigh&encodeType=mp3");
            if let Ok(v) = json_req(
                &format!("{WY}api/song/enhance/player/url/v1?{args}"),
                WY,
                &args,
                &[],
            ) {
                let item = &v["data"][0];
                let url = s(&item["url"]);
                if http_url(url) {
                    return target(
                        url,
                        "mp3",
                        quality("mp3", number(&item["br"]) / 1000),
                        "网易云 · 官方播放地址",
                        "",
                    );
                }
            }
            return target(
                &format!("{WY}song/media/outer/url?id={k}.mp3"),
                "mp3",
                "128k",
                "网易云 · 外链播放地址",
                WY,
            );
        }
        "kuwo" => {
            for br in if high {
                ["2000kflac", "320kmp3"]
            } else {
                ["320kmp3", "128kmp3"]
            } {
                let url = format!(
                    "http://mobi.kuwo.cn/mobi.s?f=web&source=kwplayer_ar_5.1.0.0_B_jiakong_vh.apk&type=convert_url_with_sign&br={br}&rid={k}"
                );
                let Ok(v) = json_req(&url, "", "", &["User-Agent: okhttp/3.10.0"]) else {
                    continue;
                };
                let item = &v["data"];
                let url = s(&item["url"]);
                if !http_url(url) {
                    continue;
                }
                let e = if url.to_lowercase().contains("flac") {
                    "flac".to_string()
                } else {
                    ext(&format!("x.{}", s(&item["format"])))
                };
                if br == "2000kflac" && e != "flac" {
                    continue;
                }
                let rate = number(&item["bitrate"]);
                return target(
                    url,
                    &e,
                    quality(&e, if rate > 1000 { 320 } else { rate }),
                    "酷我 · 移动端公开接口",
                    "",
                );
            }
        }
        "qq" => {
            for (prefix, e, q) in [
                ("F000", "flac", "flac"),
                ("M800", "mp3", "320k"),
                ("M500", "mp3", "128k"),
            ] {
                if e == "flac" && !high {
                    continue;
                }
                let data = json!({"req_0":{"module":"vkey.GetVkeyServer","method":"CgiGetVkey","param":{"guid":"10000","songmid":[key],"songtype":[0],"uin":"0","loginflag":1,"platform":"20","filename":[format!("{prefix}{key}{key}.{e}")]}}});
                let Ok(v) = get(
                    &format!(
                        "https://u.y.qq.com/cgi-bin/musicu.fcg?format=json&data={}",
                        encode(&data.to_string())
                    ),
                    QQ,
                ) else {
                    continue;
                };
                let info = &v["req_0"]["data"];
                let path = s(&info["midurlinfo"][0]["purl"]);
                if path.is_empty() {
                    continue;
                }
                let url = if http_url(path) {
                    path.to_string()
                } else {
                    format!(
                        "{}/{}",
                        s(&info["sip"][0]).trim_end_matches('/'),
                        path.trim_start_matches('/')
                    )
                };
                if http_url(&url) {
                    return target(&url, e, q, "QQ 音乐 · vkey 公开接口", "");
                }
            }
        }
        "kugou" => {
            let v = get(
                &format!("http://m.kugou.com/app/i/getSongInfo.php?cmd=playInfo&hash={k}"),
                "https://m.kugou.com/",
            )?;
            return target(
                s(&v["url"]),
                s(&v["extName"]),
                if number(&v["bitRate"]) > 128 {
                    "320k"
                } else {
                    "128k"
                },
                "酷狗 · 移动端公开接口",
                "",
            );
        }
        "5sing" => {
            let v = five("getSongUrl", key)?;
            let d = &v["data"];
            for tier in ["sq", "hq", "lq"] {
                let url = s(any(
                    d,
                    &[&format!("{tier}url"), &format!("{tier}url_backup")],
                ));
                if !http_url(url) {
                    continue;
                }
                let e = d[format!("{tier}ext")]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| ext(url));
                return target(
                    url,
                    &e,
                    quality(&e, if tier == "lq" { 128 } else { 320 }),
                    "5sing · 公开接口",
                    "",
                );
            }
        }
        "audius" => {
            return target(
                &format!("https://api.audius.co/v1/tracks/{k}/stream?app_name=MusicDock"),
                "mp3",
                "320k",
                "Audius · 公开流",
                "",
            );
        }
        "ccmixter" => {
            let files = list(&t.1);
            let wanted = if high && files.iter().any(|f| f["ext"] == "flac") {
                "flac"
            } else {
                "mp3"
            };
            if let Some(f) = files.iter().find(|f| f["ext"] == wanted).or(files.first()) {
                let e = s(&f["ext"]);
                return target(s(&f["url"]), e, quality(e, 320), "ccMixter · 直链", CC);
            }
        }
        "wikimedia" | "internetarchive" => {
            return target(
                s(&t.1["url"]),
                s(&t.1["ext"]),
                s(&t.0["max_quality"]),
                if src == "wikimedia" {
                    "维基共享资源 · 直链"
                } else {
                    "Internet Archive · 公开文件"
                },
                "",
            );
        }
        "jamendo" => {
            let v = jam("/api/tracks", &format!("id%5B%5D={k}"))?;
            let item = if v.is_array() { &v[0] } else { &v };
            for (a, b) in [
                ("download", "mp3"),
                ("stream", "mp32"),
                ("stream", "mp3"),
                ("download", "ogg"),
                ("stream", "ogg"),
            ] {
                let url = s(&item[a][b]);
                if http_url(url) {
                    return target(
                        url,
                        if b == "ogg" { "ogg" } else { "mp3" },
                        "128k",
                        "Jamendo · 公开下载流",
                        JAM,
                    );
                }
            }
        }
        "fma" => {
            let html = text(s(&t.1), FMA)?;
            let item = fma_rows(&html)
                .find(|(x, _)| id(&x["id"]) == key)
                .ok_or("未找到对应的公开文件")?
                .0;
            if let Some((_, raw)) = html.split_once("src=\"https://freemusicarchive.org/image/?") {
                let q = unescape(raw.split('"').next().unwrap_or(""));
                let path = param(&q, "file");
                t.0["cover_url"] = json!(if path.starts_with("images/") {
                    format!(
                        "https://files.freemusicarchive.org/storage-freemusicarchive-org/{path}"
                    )
                } else {
                    format!("{FMA}image/?{q}")
                });
            }
            let url = s(&item["fileUrl"]);
            let e = ext(url);
            return target(
                url,
                &e,
                quality(&e, if e == "mp3" { 320 } else { 192 }),
                "Free Music Archive · 直链",
                FMA,
            );
        }
        _ => {}
    }
    Err("这首歌暂无公开音频，可能需要会员".into())
}
fn five(action: &str, key: &str) -> Result<V> {
    let (song, kind) = key.split_once(':').unwrap_or((key, "yc"));
    get(
        &format!(
            "http://mobileapi.5sing.kugou.com/song/{action}?songid={}&songtype={}&songfields=&userfields=",
            encode(song),
            encode(kind)
        ),
        "",
    )
}
fn direct_lyrics(t: &V) -> Result<V> {
    let id = s(&t["source_id"]);
    let k = encode(id);
    let (lrc, trans, name) = match s(&t["source"]) {
        "netease" => {
            let v = get(&format!("{WY}api/song/lyric?id={k}&lv=1&kv=1&tv=-1"), WY)?;
            (
                s(&v["lrc"]["lyric"]).into(),
                s(&v["tlyric"]["lyric"]).to_owned(),
                "网易云音乐",
            )
        }
        "qq" => {
            let v = get(
                &format!(
                    "https://c.y.qq.com/lyric/fcgi-bin/fcg_query_lyric_new.fcg?songmid={k}&format=json&nobase64=1&g_tk=5381"
                ),
                QQ,
            )?;
            (
                unescape(s(&v["lyric"])),
                unescape(s(&v["trans"])),
                "QQ 音乐",
            )
        }
        "5sing" => (
            s(&five("newget", id)?["data"]["dynamicWords"]).into(),
            String::new(),
            "5sing",
        ),
        "kuwo" => {
            let v = get(
                &format!("https://m.kuwo.cn/newh5/singles/songinfoandlrc?musicId={k}"),
                &format!("https://m.kuwo.cn/yinyue/{k}"),
            )?;
            let mut lines = String::new();
            for x in list(&v["data"]["lrclist"]) {
                let Some(time) = x["time"].as_f64().or_else(|| s(&x["time"]).parse().ok()) else {
                    continue;
                };
                lines.push_str(&format!(
                    "[{:02}:{:05.2}]{}\n",
                    time as u64 / 60,
                    time % 60.,
                    s(&x["line"]).trim()
                ));
            }
            (lines, String::new(), "酷我音乐")
        }
        _ => return Err("没有歌词".into()),
    };
    if lrc.trim().is_empty() {
        return Err("没有歌词".into());
    }
    Ok(
        json!({"lrc":lrc.replace('\r',""),"translated":trans.replace('\r',""),"source":name,"matched":false}),
    )
}
pub fn lyrics(t: &V) -> V {
    if let Ok(v) = direct_lyrics(t) {
        return v;
    }
    if t["source"] != "netease" {
        let q = format!("{} {}", s(&t["title"]), s(&t["artists"][0]));
        let dur = number(&t["duration"]);
        if let Ok(rows) = search("netease", &q, 4) {
            for Track(x, _) in rows {
                let d = number(&x["duration"]);
                if norm(s(&x["title"])) == norm(s(&t["title"]))
                    && (d == 0 || dur == 0 || dur.abs_diff(d) <= 8)
                    && let Ok(mut v) = direct_lyrics(&x)
                {
                    v["matched"] = json!(true);
                    return v;
                }
            }
        }
    }
    json!({"lrc":"","translated":"","source":"","matched":false})
}

pub fn detect(url: &str) -> Option<(&'static str, String)> {
    let url = url
        .trim()
        .strip_prefix("https://")
        .or_else(|| url.trim().strip_prefix("http://"))?;
    let (host, rest) = url.split_once('/')?;
    let route = rest.split_once("#/").map_or(rest, |x| x.1);
    let (path, q) = route.split_once('?').unwrap_or((route, ""));
    let (src, seg, arg) = match host {
        "music.163.com" | "y.music.163.com" => ("netease", "playlist", "id"),
        "www.kuwo.cn" | "m.kuwo.cn" | "kuwo.cn" => ("kuwo", "playlist_detail", "pid"),
        "y.qq.com" => ("qq", "playlist", "disstid"),
        _ => return None,
    };
    let mut parts = path.split('/');
    let found = parts.any(|p| p == seg);
    if src == "netease" && !found {
        return None;
    }
    let mut key = param(q, arg);
    if key.is_empty() && found {
        key = parts.next()?.to_owned()
    }
    (!key.is_empty() && key.bytes().all(|b| b.is_ascii_digit())).then_some((src, key))
}
pub fn playlist(url: &str) -> Result<(V, Vec<Track>)> {
    let (src, key) = detect(url).ok_or("只支持网易云、酷我、QQ 音乐的公开歌单链接")?;
    let (title, pic, rows) = match src {
        "netease" => {
            let v = get(
                &format!("{WY}api/v6/playlist/detail?id={key}&n=1000&s=0"),
                WY,
            )?;
            let pl = &v["playlist"];
            let ids: Vec<_> = list(&pl["trackIds"])
                .iter()
                .take(300)
                .map(|x| id(&x["id"]))
                .filter(|v| v.bytes().all(|b| b.is_ascii_digit()))
                .collect();
            let mut songs = list(&pl["tracks"]).to_vec();
            if !ids.is_empty() {
                if let Ok(v) = json_req(
                    &format!("{WY}api/song/detail"),
                    WY,
                    &format!("ids=[{}]", ids.join(",")),
                    &[],
                ) && !list(&v["songs"]).is_empty()
                {
                    songs = list(&v["songs"]).to_vec()
                }
                let map: BTreeMap<_, _> = songs.into_iter().map(|v| (id(&v["id"]), v)).collect();
                songs = ids.iter().filter_map(|k| map.get(k).cloned()).collect();
            }
            (
                pl["name"].as_str().unwrap_or("网易云歌单").to_owned(),
                pl["coverImgUrl"].clone(),
                songs,
            )
        }
        "kuwo" => {
            let v = get(
                &format!(
                    "https://m.kuwo.cn/newh5app/wapi/api/www/playlist/playListInfo?pid={key}&pn=1&rn=300"
                ),
                "",
            )?;
            let pl = &v["data"];
            (
                any(pl, &["title", "name"])
                    .as_str()
                    .unwrap_or("酷我歌单")
                    .to_owned(),
                any(pl, &["img", "img700"]).clone(),
                list(any(pl, &["musicList", "list"])).to_vec(),
            )
        }
        _ => {
            let v = get(
                &format!(
                    "https://c.y.qq.com/qzone/fcg-bin/fcg_ucc_getcdinfo_byids_cp.fcg?type=1&json=1&utf8=1&onlysong=0&disstid={key}&format=json"
                ),
                QQ,
            )?;
            let pl = &v["cdlist"][0];
            (
                pl["dissname"].as_str().unwrap_or("QQ 音乐歌单").to_owned(),
                pl["logo"].clone(),
                list(&pl["songlist"]).to_vec(),
            )
        }
    };
    let tracks: Vec<_> = rows
        .iter()
        .filter_map(|x| parse_song(src, x, true))
        .collect();
    Ok((
        json!({"source":src,"id":key,"title":title,"cover":s(&pic),"count":tracks.len()}),
        tracks,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_public_lists() {
        for (url, source, key) in [
            (
                "https://music.163.com/#/my/m/music/playlist?id=123&foo=private",
                "netease",
                "123",
            ),
            ("https://music.163.com/playlist/456", "netease", "456"),
            (
                "https://www.kuwo.cn/playlist_detail/2358858706",
                "kuwo",
                "2358858706",
            ),
            (
                "https://y.qq.com/n/ryqq_v2/playlist/8740590963",
                "qq",
                "8740590963",
            ),
        ] {
            assert_eq!(detect(url), Some((source, key.into())))
        }
        for url in [
            "https://music.163.com/#/song?id=123",
            "https://y.qq.com.evil/playlist/2",
            "file:///tmp",
            "https://x@y.qq.com/playlist/5",
        ] {
            assert_eq!(detect(url), None)
        }
    }
    #[test]
    fn provider_variants() {
        let item=parse_song("netease",&json!({"id":58,"name":"潮汐","artists":[{"name":"甲"},{"name":"乙"}],"album":{"picUrl":"https://example.org/1"},"duration":61200,"sqMusic":{}}),true).unwrap().0;
        assert_eq!(item["duration"], 61);
        assert_eq!(item["artist_text"], "甲 / 乙");
        assert_eq!(item["max_quality"], "flac");
        assert_eq!(item["cover_url"], "https://example.org/1?param=240y240");
        let data=parse_json(r#"callback({'MUSICRID':'MUSIC_42','NAME':'Don\'t Stop','FORMATS':'MP3H','ARTIST':'<i>A</i> &amp; B'})"#).unwrap();
        let item = parse_song("kuwo", &data, false).unwrap().0;
        assert_eq!(item["uid"], "kuwo:42");
        assert_eq!(item["title"], "Don't Stop");
        assert_eq!(item["artist_text"], "A & B");
        assert_eq!(item["max_quality"], "320k");
        assert_eq!(
            parse_song("5sing", &json!({"songId":22,"typeEname":"fc"}), false)
                .unwrap()
                .0["uid"],
            "5sing:22:fc"
        );
        assert_eq!(
            parse_song("qq", &json!({"songmid":"x","sizeflac":154}), false)
                .unwrap()
                .0["lossless"],
            true
        );
        assert_eq!(
            parse_song("kugou", &json!({"FileHash":"abcd","HQPrivilege":5}), false)
                .unwrap()
                .0["max_quality"],
            "320k"
        );
    }
    #[test]
    fn overseas() {
        assert!(parse_song("audius", &json!({"id":1,"is_streamable":false}), false).is_none());
        let fma = fma_search(
            r#"<div data-track-info='{"id":"42","url":"https://freemusicarchive.org/music/","title":"Don&#39;t Stop","artistName":"Someone"}'><span>03:42</span></div>"#,
            10,
        );
        assert_eq!(fma[0].0["duration"], 222);
        assert_eq!(fma[0].0["title"], "Don't Stop");
        let item = parse_song(
            "jamendo",
            &json!({"id":1,"cover":{"big":{"size600":"hi"},"small":{"size200":"lo"}}}),
            false,
        )
        .unwrap();
        assert_eq!(item.0["cover_url"], "hi");
        let rows = archive_item(
            &json!({"identifier":"demo","title":"demo"}),
            &json!({"files":[
                {"name":"song.mp3","format":"VBR MP3"},{"name":"song.flac","format":"Flac","length":"1:02"},{"name":"song_sample.mp3","format":"mp3"}
            ]}),
            5,
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0["duration"], 62);
        assert_eq!(rows[0].0["lossless"], true);
        let mut t=parse_song("ccmixter",&json!({"upload_id":"id","files":[{"download_url":"https://example.org/1","file_name":"song.mp3"},{"download_url":"https://example.org/2","file_name":"song.flac"}]}),false).unwrap();
        assert_eq!(resolve(&mut t, true, false).unwrap().ext, "flac");
        assert_eq!(resolve(&mut t, false, false).unwrap().ext, "mp3");
        let file = json!({"pageid":29,"title":"File:Ocean_wave.ogg","imageinfo":[{"mime":"application/ogg","url":"https://example.org/o.ogg"}]});
        assert_eq!(
            parse_song("wikimedia", &file, false).unwrap().0["title"],
            "Ocean wave"
        );
    }
}
