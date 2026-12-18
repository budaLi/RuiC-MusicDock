use crate::*;
use sources::Track;
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};

struct Job {
    data: V,
    cancel: Arc<AtomicBool>,
}
struct Task {
    track: Track,
    id: String,
    high: bool,
    cancel: Arc<AtomicBool>,
}
pub struct Queue {
    active: Vec<Job>,
    recent: VecDeque<V>,
    events: Vec<mpsc::SyncSender<Arc<String>>>,
    sender: mpsc::Sender<Task>,
    concurrency: usize,
}
impl Queue {
    pub fn new(db: Arc<Mutex<db::Db>>, concurrency: usize) -> Arc<Mutex<Self>> {
        let (tx, rx) = mpsc::channel::<Task>();
        let receiver = Arc::new(Mutex::new(rx));
        let queue = Arc::new(Mutex::new(Self {
            active: Vec::new(),
            recent: VecDeque::new(),
            events: Vec::new(),
            sender: tx,
            concurrency,
        }));
        for _ in 0..concurrency {
            let (db, rx, weak) = (db.clone(), receiver.clone(), Arc::downgrade(&queue));
            thread::spawn(move || {
                loop {
                    let next = rx.lock().unwrap().recv();
                    let (Ok(mut task), Some(queue)) = (next, weak.upgrade()) else {
                        break;
                    };
                    if task.stopped() {
                        continue;
                    }
                    let out = task.run(&db, &queue);
                    let mut q = queue.lock().unwrap();
                    match out {
                        Ok(item) => {
                            q.update(
                                &task.id,
                                "done",
                                json!({"path":item["path"],"speed":0,"percent":100}),
                            );
                            q.send(json!({"type":"library","item":item}));
                        }
                        Err(_) if task.stopped() => q.update(&task.id, "canceled", json!({})),
                        Err(e) => q.update(&task.id, "failed", json!({"error":e.to_string()})),
                    }
                }
            });
        }
        queue
    }
    pub fn snapshot(&self) -> V {
        json!({"active":self.active.iter().rev().map(|j|&j.data).collect::<Vec<_>>(),"recent":self.recent,"concurrency":self.concurrency})
    }
    pub fn subscribe(&mut self) -> mpsc::Receiver<Arc<String>> {
        let (tx, rx) = mpsc::sync_channel(200);
        let _ = tx.try_send(Arc::new(
            json!({"type":"snapshot","data":self.snapshot()}).to_string(),
        ));
        self.events.push(tx);
        rx
    }
    fn send(&mut self, v: V) {
        let event = Arc::new(v.to_string());
        self.events.retain(|tx| tx.try_send(event.clone()).is_ok());
    }
    pub fn enqueue(&mut self, tracks: Vec<Track>, pref: &str) -> V {
        let mut created = Vec::new();
        for track in tracks {
            if let Some(j) = self
                .active
                .iter()
                .find(|j| j.data["track"]["uid"] == track.0["uid"])
            {
                created.push(j.data.clone());
                continue;
            }
            let id = format!("{:016x}", random());
            let data = json!({"track":track.0,"id":id,"status":"queued","status_text":"排队中","quality_pref":pref,
                "bytes_done":0,"bytes_total":0,"percent":0,"speed":0,"quality":"","quality_label":"","error":"","note":"","path":"","provider":"","ext":"","created_at":now(),"finished_at":0});
            let cancel = Arc::new(AtomicBool::new(false));
            self.active.push(Job {
                data: data.clone(),
                cancel: cancel.clone(),
            });
            let _ = self.sender.send(Task {
                id,
                track,
                cancel,
                high: pref != "standard",
            });
            self.send(json!({"type":"job","job":data}));
            created.push(data);
        }
        json!({"count":created.len(),"jobs":created})
    }
    pub fn cancel(&mut self, id: &str) -> Result<V> {
        let j = self
            .active
            .iter()
            .find(|j| j.data["id"] == id)
            .ok_or("任务不存在或已结束")?;
        j.cancel.store(true, Relaxed);
        if j.data["status"] == "queued" {
            self.update(id, "canceled", json!({}))
        }
        Ok(json!({"canceled":id}))
    }
    fn update(&mut self, id: &str, status: &str, delta: V) {
        let Some(index) = self.active.iter().position(|j| j.data["id"] == id) else {
            return;
        };
        let data = &mut self.active[index].data;
        let label = match status {
            "resolving" => "解析地址",
            "downloading" => "下载中",
            "tagging" => "写入标签",
            "done" => "已完成",
            "canceled" => "已取消",
            _ => "失败",
        };
        data["status"] = json!(status);
        data["status_text"] = json!(label);
        if let V::Object(entries) = delta {
            data.as_object_mut().unwrap().extend(entries)
        }
        let finished = matches!(status, "done" | "canceled" | "failed");
        if finished {
            data["finished_at"] = json!(now())
        }
        let event = json!({"type":"job","job":data});
        if finished {
            self.recent.push_front(self.active.remove(index).data);
            self.recent.truncate(30)
        }
        self.send(event);
    }
}
fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn sidecar(path: &Path, ext: &str, data: &[u8]) {
    if !data.is_empty()
        && let Ok(mut out) = fs::File::create_new(path.with_extension(ext))
    {
        let _ = out.write_all(data);
    }
}
impl Task {
    fn stopped(&self) -> bool {
        self.cancel.load(Relaxed)
    }
    fn check(&self) -> Result<()> {
        if self.stopped() {
            Err("已取消".into())
        } else {
            Ok(())
        }
    }
    fn run(&mut self, db: &Mutex<db::Db>, q: &Mutex<Queue>) -> Result<V> {
        let emit = |status, delta| q.lock().unwrap().update(&self.id, status, delta);
        emit("resolving", json!({}));
        let config = db.lock().unwrap().settings()?;
        let mut target =
            sources::resolve(&mut self.track, self.high, config["mirror_enabled"] == true)?;
        self.check()?;
        let t = &self.track.0;
        let dir = Path::new(s(&config["save_dir"]));
        fs::create_dir_all(dir)?;
        let path = dir.join(format!(".musicdock-{}.part.{}", self.id, target.ext));
        let mut file = fs::File::create_new(&path)?;
        let tmp = Temp(path);
        let note = if self.high && target.quality != "flac" {
            "无损不可用，已取最高可用音质"
        } else {
            ""
        };
        emit(
            "downloading",
            json!({"quality":target.quality,"quality_label":sources::label(&target.quality),"provider":target.provider,"ext":target.ext,"note":note}),
        );
        let mut last = Instant::now();
        let mut prev = 0;
        let mut bytes = 0u64;
        net::stream(
            &target.url,
            target.referer,
            "",
            &|| self.stopped(),
            &mut |info, chunk| {
                if bytes == 0 {
                    if chunk.starts_with(b"fLaC") {
                        target.ext = "flac".into();
                        target.quality = "flac".into()
                    } else if chunk.starts_with(b"ID3") {
                        target.ext = "mp3".into();
                        if target.quality == "flac" {
                            target.quality = "320k".into();
                        }
                    } else if chunk.starts_with(b"OggS") {
                        target.ext = "ogg".into()
                    } else if matches!(
                        chunk.iter().find(|b| !b.is_ascii_whitespace()),
                        Some(b'<' | b'{' | b'[')
                    ) {
                        return Err(std::io::Error::other("下载到的内容不是音频"));
                    }
                }
                file.write_all(chunk)?;
                bytes += chunk.len() as u64;
                let elapsed = last.elapsed().as_secs_f64();
                if elapsed >= 0.35 {
                    let total = info.length.unwrap_or(0);
                    emit(
                        "downloading",
                        json!({"bytes_done":bytes,"bytes_total":total,"speed":((bytes-prev) as f64/elapsed) as u64,"percent":if total==0{0.}else{100.*bytes as f64/total as f64}}),
                    );
                    prev = bytes;
                    last = Instant::now();
                }
                Ok(())
            },
        )?;
        drop(file);
        self.check()?;
        media::validate(&tmp.0, t["duration"].as_f64().unwrap_or(0.))?;
        emit(
            "tagging",
            json!({"bytes_done":bytes,"bytes_total":bytes,"percent":100,"ext":target.ext,"quality":target.quality,"quality_label":sources::label(&target.quality)}),
        );
        let image = media::cover(t, true).unwrap_or_default();
        self.check()?;
        let lines = lyrics(db, t);
        let lrc = s(&lines["lrc"]);
        self.check()?;
        // 标签库根据扩展名判定容器。修正音源误报后，再写入真实格式。
        let tagged = if tmp.0.extension().and_then(|v| v.to_str()) == Some(&target.ext) {
            tmp
        } else {
            let path = tmp.0.with_extension(&target.ext);
            fs::hard_link(&tmp.0, &path)?;
            Temp(path)
        };
        media::write_tags(&tagged.0, t, lrc, &image)?;
        self.check()?;
        let stem = media::name(t);
        for i in 0..1000 {
            let base = if i == 0 {
                stem.clone()
            } else {
                format!("{stem} ({i})")
            };
            let path = dir.join(format!("{base}.{}", target.ext));
            if ["lrc", "jpg", "jpeg", "png", "webp"]
                .iter()
                .any(|ext| path.with_extension(ext).exists())
            {
                continue;
            }
            // 同一目录内原子改名，排除同名并发下载和已有文件。
            #[cfg(target_vendor = "apple")]
            {
                use std::os::unix::ffi::OsStrExt;
                let a = std::ffi::CString::new(tagged.0.as_os_str().as_bytes())?;
                let b = std::ffi::CString::new(path.as_os_str().as_bytes())?;
                if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_EXCL) } != 0 {
                    let e = std::io::Error::last_os_error();
                    if e.kind() == std::io::ErrorKind::AlreadyExists {
                        continue;
                    }
                    return Err(e.into());
                }
            }
            #[cfg(not(target_vendor = "apple"))]
            {
                // 没有原子“排除式改名”的平台（Windows、Android）：先检查再改名，容忍极小竞态窗口。
                // 注：Android 内核虽有 renameat2(2) 系统调用，但 bionic 只导出 rename(2)、
                // 没有 renameat2 的 libc 包装符号（NDK sysroot 实测），无法用 RENAME_NOREPLACE；
                // 下载队列在应用内串行执行，该竞态窗口实际风险可忽略。
                if path.exists() {
                    continue;
                }
                if let Err(e) = std::fs::rename(&tagged.0, &path) {
                    if e.kind() == std::io::ErrorKind::AlreadyExists {
                        continue;
                    }
                    return Err(e.into());
                }
            }
            sidecar(&path, "lrc", lrc.as_bytes());
            if let Some((ext, _)) = media::picture(&image) {
                sidecar(&path, ext, &image)
            }
            return db.lock().unwrap().add(t, &target, &path, !lrc.is_empty());
        }
        Err("目录同名文件过多".into())
    }
}
