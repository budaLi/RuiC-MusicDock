use crate::*;
use std::fmt::Write as _;
use std::sync::OnceLock;

const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

fn fetch_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .user_agent(UA)
            .accept("")
            .accept_encoding("")
            .http_status_as_error(true)
            .max_redirects(6)
            .timeout_connect(Some(Duration::from_secs(7)))
            .timeout_global(Some(Duration::from_secs(12)))
            .build()
            .new_agent()
    })
}

fn stream_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .user_agent(UA)
            .accept("")
            .accept_encoding("")
            .http_status_as_error(true)
            .max_redirects(6)
            .timeout_connect(Some(Duration::from_secs(7)))
            .timeout_global(None)
            .timeout_per_read(Some(Duration::from_secs(60)))
            .build()
            .new_agent()
    })
}

fn add_headers<B>(
    req: ureq::RequestBuilder<B>,
    referer: &str,
    headers: &[&str],
) -> ureq::RequestBuilder<B> {
    let mut req = req;
    if !referer.is_empty() {
        req = req.header("referer", referer);
    }
    req = req.header("accept-language", "zh-CN,zh;q=0.9,en;q=0.8");
    for h in headers {
        if let Some((k, v)) = h.split_once(':') {
            req = req.header(k.trim(), v.trim());
        }
    }
    req
}
pub fn encode(input: &str) -> String {
    let mut out = String::new();
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char)
        } else {
            let _ = write!(&mut out, "%{b:02X}");
        }
    }
    out
}
pub fn decode(input: &str) -> String {
    let mut bytes = Vec::new();
    let mut it = input.bytes();
    while let Some(b) = it.next() {
        if b == b'%' {
            let mut pair = it.clone();
            if let (Some(a), Some(c)) = (pair.next(), pair.next())
                && let (Some(h), Some(l)) = ((a as char).to_digit(16), (c as char).to_digit(16))
            {
                bytes.push((16 * h + l) as u8);
                it = pair;
                continue;
            }
        }
        bytes.push(if b == b'+' { b' ' } else { b });
    }
    String::from_utf8_lossy(&bytes).into_owned()
}
pub fn param(q: &str, key: &str) -> String {
    q.split('&')
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| decode(v))
        .unwrap_or_default()
}
pub fn http_url(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}
pub fn fetch(
    url: &str,
    referer: &str,
    post: &str,
    headers: &[&str],
    max: usize,
) -> Result<Vec<u8>> {
    if !http_url(url) {
        return Err("音源没有公开地址".into());
    }
    let resp = if post.is_empty() {
        add_headers(fetch_agent().get(url), referer, headers).call()?
    } else {
        add_headers(fetch_agent().post(url), referer, headers)
            .content_type("application/x-www-form-urlencoded")
            .send(post.as_bytes())?
    };
    let mut reader = resp.into_body().into_reader();
    let mut data: Vec<u8> = Vec::new();
    let mut buf = [0u8; 32 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if data.len() + n > max {
            return Err("响应超过大小限制".into());
        }
        data.extend_from_slice(&buf[..n]);
    }
    Ok(data)
}
pub fn text(url: &str, referer: &str) -> Result<String> {
    Ok(String::from_utf8(fetch(url, referer, "", &[], 8 << 20)?)?)
}
pub fn parse_json(input: &str) -> Result<V> {
    let input = input.trim().trim_start_matches('\u{feff}');
    if let Ok(v) = serde_json::from_str(input) {
        return Ok(v);
    }
    let a = input.find(['{', '[']).ok_or("音源响应不是 JSON")?;
    let b = input
        .rfind(['}', ']'])
        .filter(|b| *b >= a)
        .ok_or("音源响应不完整")?;
    let s = &input[a..=b];
    if let Ok(v) = serde_json::from_str(s) {
        return Ok(v);
    }
    // 酷我有单引号字符串，逐字符处理，不能把歌名内的撇号替换掉。
    let mut out = String::new();
    let mut quote = None;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) if c == q => {
                out.push('"');
                quote = None;
            }
            Some(_) if c == '\\' => {
                if let Some(n) = chars.next() {
                    if n != '\'' && n != '&' {
                        out.push('\\')
                    }
                    out.push(n)
                }
            }
            Some(_) if c == '"' => out.push_str("\\\""),
            None if c == '\'' || c == '"' => {
                quote = Some(c);
                out.push('"');
            }
            _ => out.push(c),
        }
    }
    Ok(serde_json::from_str(&out)?)
}
pub fn json_req(url: &str, r: &str, post: &str, headers: &[&str]) -> Result<V> {
    parse_json(std::str::from_utf8(&fetch(
        url,
        r,
        post,
        headers,
        8 << 20,
    )?)?)
}
pub fn get(url: &str, r: &str) -> Result<V> {
    json_req(url, r, "", &[])
}

#[derive(Default)]
pub struct Info {
    pub status: u16,
    pub length: Option<u64>,
    pub range: String,
    pub mime: String,
}
pub fn stream(
    url: &str,
    referer: &str,
    range: &str,
    stop: &dyn Fn() -> bool,
    consume: &mut dyn FnMut(&Info, &[u8]) -> std::io::Result<()>,
) -> Result<()> {
    if !http_url(url) {
        return Err("音源没有公开地址".into());
    }
    let mut req = add_headers(stream_agent().get(url), referer, &[]);
    if !range.is_empty() {
        req = req.header("range", format!("bytes={range}"));
    }
    let resp = req.call()?;
    let mut info = Info {
        status: resp.status().as_u16(),
        ..Default::default()
    };
    for (k, v) in resp.headers() {
        let Ok(v) = v.to_str() else { continue };
        // 原 curl 实现遇到控制字符会中断传输；HTTP 解析本身已拒绝除制表符外的
        // 控制字符，为制表符中断下载得不偿失，跳过该头即可。
        if v.chars().any(char::is_control) {
            continue;
        }
        match k.as_str() {
            "content-length" => info.length = v.parse().ok(),
            "content-range" => info.range = v.into(),
            "content-type" => info.mime = v.into(),
            _ => {}
        }
    }
    let status_ok = matches!(info.status, 200 | 206);
    let mut reader = resp.into_body().into_reader();
    // consume 回调在第一次调用时嗅探文件头（fLaC/ID3/OggS），
    // 首次投递前至少缓冲 16 字节，不足 16 字节的余量在正文结束时补送。
    let mut head: Vec<u8> = Vec::new();
    let mut buffered = true;
    let mut received = false;
    let mut failure: Option<std::io::Error> = None;
    let mut read_err: Option<std::io::Error> = None;
    let mut buf = [0u8; 32 * 1024];
    loop {
        if stop() {
            return Err("下载已停止".into());
        }
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if !status_ok {
                    continue;
                }
                if buffered {
                    head.extend_from_slice(&buf[..n]);
                    if head.len() < 16 {
                        continue;
                    }
                    match consume(&info, &head) {
                        Ok(()) => {
                            received = true;
                            head.clear();
                            buffered = false;
                        }
                        Err(e) => {
                            failure = Some(e);
                            break;
                        }
                    }
                } else {
                    match consume(&info, &buf[..n]) {
                        Ok(()) => received = true,
                        Err(e) => {
                            failure = Some(e);
                            break;
                        }
                    }
                }
            }
            Err(e) => {
                read_err = Some(e);
                break;
            }
        }
    }
    if failure.is_none() && read_err.is_none() && status_ok && !head.is_empty() {
        match consume(&info, &head) {
            Ok(()) => received = true,
            Err(e) => failure = Some(e),
        }
    }
    if let Some(e) = failure {
        return Err(e.into());
    }
    if let Some(e) = read_err {
        return Err(e.into());
    }
    if !received {
        return Err("音源无数据".into());
    }
    Ok(())
}
