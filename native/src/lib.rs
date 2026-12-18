use serde_json::{Value as V, json};
use std::{
    fs,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub mod db;
pub mod jobs;
pub mod media;
pub mod net;
pub mod server;
pub mod sources;
fn s(v: &V) -> &str {
    v.as_str().unwrap_or("")
}
#[cfg(any(target_os = "macos", target_os = "ios", target_os = "android"))]
fn random() -> u64 {
    let mut buf = [0u8; 8];
    // macOS / Android 的系统随机数生成器会填满整个缓冲区。
    unsafe {
        libc::arc4random_buf(buf.as_mut_ptr().cast(), buf.len());
    }
    u64::from_ne_bytes(buf)
}
#[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "android")))]
fn random() -> u64 {
    // 无 arc4random 的平台（Windows / 开发机构建）：时间纳叉乘地址轮转，仅用于本地前缀和临时目录名。
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let addr = &t as *const u64 as u64;
    t ^ addr.rotate_left(17)
}
fn lyrics(db: &Mutex<db::Db>, t: &V) -> V {
    let uid = s(&t["uid"]);
    if let Some(v) = db.lock().unwrap().lyrics(uid) {
        return v;
    }
    let result = sources::lyrics(t);
    db.lock().unwrap().save_lyrics(uid, &result);
    result
}
/// 启动本地服务并返回网页地址。非阻塞：服务在后台线程运行，调用方负责保持进程存活。
/// `web` 是前端资源目录；桌面端由可执行文件位置推断，Android 端由 Kotlin 通过 JNI 传入。
pub fn boot(web: PathBuf) -> Result<String> {
    let server = tiny_http::Server::http("127.0.0.1:18765")
        .or_else(|_| tiny_http::Server::http("127.0.0.1:0"))?;
    let host = server
        .server_addr()
        .to_ip()
        .ok_or("无法启动本地服务")?
        .to_string();
    let db = db::Db::open()?;
    let count = db.settings()?["concurrency"].as_u64().unwrap_or(2) as usize;
    let db = Arc::new(Mutex::new(db));
    let jobs = jobs::Queue::new(db.clone(), count);
    let prefix = format!(
        "/{:016x}{:016x}{:016x}{:016x}/",
        random(),
        random(),
        random(),
        random()
    );
    let url = format!("http://{host}{prefix}");
    let state = Arc::new(server::State {
        db,
        jobs,
        web,
        host,
        prefix,
        start: Instant::now(),
    });
    let serve = move || {
        for req in server.incoming_requests() {
            let st = state.clone();
            thread::spawn(move || server::handle(req, &st));
        }
    };
    thread::spawn(serve);
    Ok(url)
}
/// Android JNI 入口：Kotlin 侧 `com.ruic.musicdock.NativeEngine.start(home, music)` 调用。
/// Android 没有 HOME 环境变量，先把应用数据目录注入 MUSICDOCK_HOME / MUSICDOCK_MUSIC_DIR，再启动服务。
#[cfg(target_os = "android")]
mod jni_bridge {
    use jni::objects::{JClass, JString};
    use jni::JNIEnv;
    use std::path::PathBuf;

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_ruic_musicdock_NativeEngine_start<'local>(
        mut env: JNIEnv<'local>,
        _class: JClass<'local>,
        home: JString<'local>,
        music: JString<'local>,
    ) -> JString<'local> {
        let home: String = env
            .get_string(&home)
            .map(Into::into)
            .unwrap_or_default();
        let music: String = env
            .get_string(&music)
            .map(Into::into)
            .unwrap_or_default();
        // Edition 2024：set_var 是 unsafe。单进程内注入一次即可。
        unsafe {
            std::env::set_var("MUSICDOCK_HOME", &home);
            std::env::set_var("MUSICDOCK_MUSIC_DIR", &music);
        }
        let web = PathBuf::from(&home).join("web");
        match crate::boot(web) {
            Ok(url) => match env.new_string(url) {
                Ok(s) => s,
                Err(e) => {
                    let _ = env.throw_new("java/lang/RuntimeException", e.to_string());
                    JString::default()
                }
            },
            Err(e) => {
                let _ = env.throw_new("java/lang/Exception", e.to_string());
                JString::default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("musicdock-{:016x}", random()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn sample() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../web/tide.mp3")
    }
    #[test]
    fn settings_transactions_and_private_cache() -> Result<()> {
        let tmp = Scratch::new();
        let path = tmp.0.join("library.db");
        let mut db = db::Db::at(&path, tmp.0.clone())?;
        let state = db.settings()?;
        assert!(
            db.update(&json!({"mirror_enabled":false,"save_dir":"relative"}))
                .is_err()
        );
        assert_eq!(db.settings()?, state);
        assert!(db.update(&json!({"concurrency":6})).is_err());
        db.update(&json!({"quality_pref":"standard","concurrency":3}))?;
        let v = db.remember(vec![sources::Track(
            json!({"uid":"abc"}),
            json!({"private":"url"}),
        )])?;
        assert!(v[0].get("private").is_none());
        assert_eq!(db.track("abc")?.1["private"], "url");
        drop(db);
        let db = db::Db::at(&path, tmp.0.clone())?;
        assert!(db.track("abc").is_err());
        assert_eq!(db.settings()?["concurrency"], 3);
        Ok(())
    }
    #[test]
    fn audio_metadata() -> Result<()> {
        let tags = media::tags(&sample())?;
        assert_eq!(tags["title"], "潮汐来信");
        assert_eq!(tags["artist_text"], "MusicDock");
        assert_eq!(media::decode_lrc(&[0xcd, 0xed, 0xb7, 0xe7]), "晚风");
        media::validate(&sample(), 60.)?;
        assert!(media::validate(&sample(), 240.).is_err());
        assert_eq!(net::decode(&net::encode("春 / 1:3+?%")), "春 / 1:3+?%");
        Ok(())
    }
    #[test]
    fn offline_download_and_library() -> Result<()> {
        let tmp = Scratch::new();
        let db = Arc::new(Mutex::new(db::Db::at(
            &tmp.0.join("library.db"),
            tmp.0.clone(),
        )?));
        let server = tiny_http::Server::http("127.0.0.1:0")?;
        let base = format!("http://{}", server.server_addr());
        let handle = thread::spawn(move || {
            for req in server.incoming_requests().take(2) {
                if req.url() == "/art" {
                    req.respond(tiny_http::Response::from_data(
                        include_bytes!("../../assets/wechat-donate.png").as_slice(),
                    ))
                    .unwrap()
                } else {
                    req.respond(tiny_http::Response::from_file(
                        fs::File::open(sample()).unwrap(),
                    ))
                    .unwrap()
                }
            }
        });
        let row = json!({"uid":"wikimedia:1","source":"wikimedia","source_id":"1","title":"晚风","artist_text":"音乐坞","artists":["音乐坞"],"album":"海边","max_quality":"128k","duration":60,"cover_url":format!("{base}/art")});
        db.lock()
            .unwrap()
            .save_lyrics("wikimedia:1", &json!({"lrc":"[00:01]晚风"}));
        let task = sources::Track(row, json!({"url":format!("{base}/song"),"ext":"mp3"}));
        let q = jobs::Queue::new(db.clone(), 1);
        let rx = q.lock().unwrap().subscribe();
        let jobs = q
            .lock()
            .unwrap()
            .enqueue(vec![task.clone(), task], "standard");
        assert_eq!(jobs["jobs"][0]["id"], jobs["jobs"][1]["id"]);
        loop {
            let v: V = serde_json::from_str(&rx.recv_timeout(Duration::from_secs(8))?)?;
            if v["job"]["status"] == "failed" {
                panic!("{}", v["job"]["error"])
            }
            if v["type"] == "library" {
                break;
            }
        }
        handle.join().unwrap();
        let db = db.lock().unwrap();
        let lib = db.library("晚", 500)?;
        assert_eq!(lib["stats"]["count"], 1);
        let item = &lib["items"][0];
        let p = Path::new(s(&item["path"]));
        let tags = media::tags(p)?;
        assert_eq!(tags["title"], "晚风");
        assert_eq!(tags["lrc"], "[00:01]晚风");
        assert!(tags["art"].is_string());
        assert!(p.with_extension("lrc").exists());
        assert!(p.with_extension("png").exists());
        db.delete(item["id"].as_i64().unwrap(), true)?;
        assert!(!p.exists());
        assert!(!p.with_extension("lrc").exists());
        assert_eq!(db.stats()?["count"], 0);
        Ok(())
    }
}