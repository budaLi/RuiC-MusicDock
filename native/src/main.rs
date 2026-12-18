use std::path::{Path, PathBuf};

fn main() {
    if let Err(e) = run() {
        eprintln!("音乐坞启动失败：{e}");
        std::process::exit(1)
    }
}
fn run() -> musicdock::Result<()> {
    let web = web_dir()?;
    let url = musicdock::boot(web)?;
    let serve = std::env::args().nth(1).as_deref() == Some("--serve");
    if serve {
        println!("READY {url}");
    } else {
        open_window(&url);
    }
    if serve || !cfg!(target_os = "macos") {
        // 服务线程已在后台运行；阻塞主线程保持进程存活（macOS 窗口模式由 AppKit 阻塞并在窗口关闭后退出）。
        loop {
            std::thread::park();
        }
    }
    Ok(())
}
fn web_dir() -> musicdock::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().ok_or("未找到应用目录")?.join("../Resources");
    if dir.join("web/index.html").exists() {
        return Ok(dir.join("web"));
    }
    if exe.parent().and_then(Path::file_name) == Some(std::ffi::OsStr::new("MacOS")) {
        return Err("应用缺少 web 资源".into());
    }
    // 仅开发构建使用源码路径，避免将本机项目目录写入发行包。
    #[cfg(debug_assertions)]
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../web");
    #[cfg(not(debug_assertions))]
    let source = {
        let cwd = std::env::current_dir()?;
        if cwd.join("web/index.html").is_file() {
            cwd.join("web")
        } else {
            cwd.join("../web")
        }
    };
    Ok(source)
}
#[cfg(target_os = "macos")]
fn open_window(url: &str) {
    macos_bridge::window(url);
}
#[cfg(not(target_os = "macos"))]
fn open_window(_url: &str) {}
#[cfg(target_os = "macos")]
mod macos_bridge {
    use serde_json::json;
    use std::ffi::{CStr, CString, c_char};
    use std::path::Path;

    pub fn window(url: &str) {
        unsafe extern "C" {
            fn musicdock_run(url: *const c_char, sites: *const c_char);
        }
        let sites = CString::new(include_str!("../../desktop/sites.json")).unwrap();
        let origin = CString::new(url).unwrap();
        // 本机窗口退出之前，这两个 CString 一直存活。
        unsafe { musicdock_run(origin.as_ptr(), sites.as_ptr()) }
    }
    // 仅由 AppKit 的文件选择和拖放回调调用。网页不能指定任意磁盘路径。
    #[unsafe(no_mangle)]
    unsafe extern "C" fn md_tags(raw: *const c_char) -> *mut c_char {
        use std::os::unix::ffi::OsStrExt;
        let path = Path::new(std::ffi::OsStr::from_bytes(
            unsafe { CStr::from_ptr(raw) }.to_bytes(),
        ));
        let v = if musicdock::media::audio_mime(path).is_some() && path.is_file() {
            musicdock::media::tags(path).unwrap_or(json!({}))
        } else {
            json!({})
        };
        CString::new(v.to_string()).unwrap().into_raw()
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn md_playlist(raw: *const c_char, platform: *const c_char) -> *mut c_char {
        let url = unsafe { CStr::from_ptr(raw) }.to_str().unwrap_or_default();
        let site = unsafe { CStr::from_ptr(platform) }
            .to_str()
            .unwrap_or_default();
        let Some((key, id)) = musicdock::sources::detect(url).filter(|(key, _)| *key == site) else {
            return std::ptr::null_mut();
        };
        let prefix = match key {
            "qq" => "https://y.qq.com/n/ryqq/playlist/",
            "kuwo" => "https://www.kuwo.cn/playlist_detail/",
            _ => "https://music.163.com/playlist?id=",
        };
        CString::new(format!("{prefix}{id}")).unwrap().into_raw()
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn md_free(p: *mut c_char) {
        drop(unsafe { CString::from_raw(p) });
    }
}