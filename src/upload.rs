//! 后台上传统一入口：上传进度状态、读取文件分片、流式二进制上传。
//!
//! 设计要点：
//! - 文件字节走独立的 `PUT /api/upload/*` 原始二进制接口，不再塞进
//!   server function 的 JSON 参数。`Vec<u8>` 在 JSON 里会展开成数字数组，
//!   8 MB 的分片会膨胀到约 30 MB，这是之前上传慢的主要原因。
//! - 浏览器端用 XMLHttpRequest 的 `upload.onprogress` 拿到真实字节进度，
//!   即使单个分片也能平滑推进，而不是等整个请求结束才跳一格。
//! - 大文件自动分片（默认 8 MB），多片并发（默认 6 路），每片失败自动重试。
//! - 所有上传入口（头像 / 作品文件 / 照片分组）共用同一套进度结构，
//!   页面任何位置都能看到「已传 / 总量 / 速度 / 预计剩余」。
#[cfg(target_arch = "wasm32")]
use crate::api::finalize_upload;
use dioxus::html::FileData;
use dioxus::prelude::*;
use std::collections::HashMap;

/// 默认分片大小（MB）。可在后台「存储与上传」中调整。
pub const DEFAULT_CHUNK_MB: u64 = 8;
/// 默认并发分片数。
pub const DEFAULT_PARALLEL: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct UploadConfig {
    pub chunk_bytes: u64,
    pub parallel: usize,
}

impl Default for UploadConfig {
    fn default() -> Self {
        Self {
            chunk_bytes: DEFAULT_CHUNK_MB * 1024 * 1024,
            parallel: DEFAULT_PARALLEL,
        }
    }
}

impl UploadConfig {
    /// 从后台设置读取上传参数；缺省或非法值回落到推荐值。
    pub fn from_settings(cfg: &HashMap<String, String>) -> Self {
        let chunk_mb = cfg
            .get("upload_chunk_mb")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(DEFAULT_CHUNK_MB)
            .clamp(4, 16);
        let parallel = cfg
            .get("upload_parallel")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(DEFAULT_PARALLEL)
            .clamp(2, 10);
        Self {
            chunk_bytes: chunk_mb * 1024 * 1024,
            parallel,
        }
    }
}

/// 一次上传任务的实时状态。所有显示进度的地方读取同一个信号即可。
#[derive(Clone, PartialEq, Default)]
pub struct UploadStatus {
    /// 是否正在上传（包含抓帧、合并分片等收尾阶段）。
    pub active: bool,
    /// 当前阶段文案，如「上传中」「合并分片」「生成封面」。
    pub phase: String,
    /// 当前文件名。
    pub current: String,
    /// 当前文件序号（1 起）与文件总数。
    pub file_index: usize,
    pub file_count: usize,
    /// 已完成文件数。
    pub files_done: usize,
    /// 已上传字节（含已经完成的文件）与总字节。
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// 最近测得的平均速度（字节/秒）。
    pub speed_bps: u64,
    /// 失败时置 true，进度条用错误色展示。
    pub failed: bool,
}

impl UploadStatus {
    pub fn start(file_count: usize, bytes_total: u64) -> Self {
        Self {
            active: true,
            phase: "准备上传".into(),
            current: String::new(),
            file_index: 0,
            file_count,
            files_done: 0,
            bytes_done: 0,
            bytes_total,
            speed_bps: 0,
            failed: false,
        }
    }

    pub fn percent(&self) -> u32 {
        if self.bytes_total == 0 {
            return if self.active { 0 } else { 100 };
        }
        ((self.bytes_done.min(self.bytes_total) * 100) / self.bytes_total) as u32
    }

    pub fn finish(&mut self) {
        self.active = false;
        self.failed = false;
        self.phase = "上传完成".into();
        self.speed_bps = 0;
        self.files_done = self.file_count;
        self.bytes_done = self.bytes_total;
    }

    pub fn set_phase(&mut self, phase: impl Into<String>) {
        self.phase = phase.into();
    }
}

pub fn fmt_bytes(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else if n < 1024 * 1024 * 1024 {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", n as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

pub fn fmt_speed(bps: u64) -> String {
    if bps == 0 {
        String::new()
    } else {
        format!("{}/s", fmt_bytes(bps))
    }
}

pub fn fmt_eta(remaining: u64, speed: u64) -> String {
    if speed == 0 || remaining == 0 {
        return String::new();
    }
    let secs = (remaining + speed - 1) / speed;
    if secs < 60 {
        format!("约剩 {secs} 秒")
    } else if secs < 3600 {
        format!("约剩 {} 分 {} 秒", secs / 60, secs % 60)
    } else {
        format!("约剩 {} 小时", secs / 3600)
    }
}

/// 上传一个文件，返回服务端保存后的相对路径（uploads/xxx）。
///
/// `base_bytes` 是此前文件已经完成的字节数，`total_bytes` 是整批文件总大小；
/// 进度条因此显示的是整批任务的整体进度，而不是单个文件的百分比。
#[cfg(target_arch = "wasm32")]
pub async fn upload_one(
    file: &FileData,
    mut status: Signal<UploadStatus>,
    cfg: UploadConfig,
    base_bytes: u64,
    total_bytes: u64,
    file_index: usize,
    file_count: usize,
) -> Result<String, String> {
    let name = file.name();
    let size = file.size();
    if size == 0 {
        return Err(format!("{name} 是空文件"));
    }
    let bytes_total = total_bytes.max(base_bytes + size);
    let base = UploadStatus {
        active: true,
        phase: "准备上传".into(),
        current: name.clone(),
        file_index,
        file_count,
        files_done: file_index.saturating_sub(1),
        bytes_done: base_bytes,
        bytes_total,
        speed_bps: 0,
        failed: false,
    };
    status.set(base.clone());

    let result = async {
        if size <= cfg.chunk_bytes {
            upload_single(file, &name, size, status, cfg, base.clone()).await
        } else {
            upload_chunked(file, &name, status, cfg, base.clone()).await
        }
    }
    .await;

    match &result {
        Ok(_) => {
            let mut st = base;
            st.active = true;
            st.phase = "已上传".into();
            st.files_done = file_index;
            st.bytes_done = base_bytes + size;
            status.set(st);
        }
        Err(e) => {
            let mut st = base;
            st.active = false;
            st.failed = true;
            st.phase = if e.is_empty() { "上传失败".into() } else { e.clone() };
            status.set(st);
        }
    }
    result
}

// ==================== 浏览器实现 ====================

#[cfg(target_arch = "wasm32")]
use std::cell::Cell;
#[cfg(target_arch = "wasm32")]
use std::rc::Rc;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::closure::Closure;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::{JsCast, JsValue};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen_futures::JsFuture;

#[cfg(target_arch = "wasm32")]
#[derive(Clone)]
struct Meter {
    status: Signal<UploadStatus>,
    base: UploadStatus,
    base_bytes: u64,
    file_bytes: u64,
    done: Rc<Cell<u64>>,
    last_emit: Rc<Cell<f64>>,
    last_bytes: Rc<Cell<u64>>,
    speed: Rc<Cell<u64>>,
}

#[cfg(target_arch = "wasm32")]
impl Meter {
    fn new(
        status: Signal<UploadStatus>,
        base: UploadStatus,
        base_bytes: u64,
        file_bytes: u64,
    ) -> Self {
        Self {
            status,
            base,
            base_bytes,
            file_bytes,
            done: Rc::new(Cell::new(0)),
            last_emit: Rc::new(Cell::new(js_sys::Date::now())),
            last_bytes: Rc::new(Cell::new(0)),
            speed: Rc::new(Cell::new(0)),
        }
    }

    /// 累加已上传字节；刷新 UI 做 120ms 节流，避免每个网络回调都重渲染。
    fn add(&self, delta: u64, force: bool) {
        if delta == 0 && !force {
            return;
        }
        let done = (self.done.get() + delta).min(self.file_bytes);
        self.done.set(done);
        let now = js_sys::Date::now();
        let last_emit = self.last_emit.get();
        if !force && now - last_emit < 120.0 {
            return;
        }
        let elapsed = (now - last_emit) / 1000.0;
        let last = self.last_bytes.get();
        if elapsed > 0.05 && done > last {
            let speed = ((done - last) as f64 / elapsed) as u64;
            if speed > 0 {
                self.speed.set(speed);
            }
        }
        self.last_emit.set(now);
        self.last_bytes.set(done);

        let mut st = self.base.clone();
        st.active = true;
        st.phase = "上传中".into();
        st.bytes_done = self.base_bytes + done;
        st.speed_bps = self.speed.get();
        let mut status = self.status;
        status.set(st);
    }

    fn finish_file(&self) {
        let done = self.done.get();
        self.add(self.file_bytes.saturating_sub(done), true);
    }
}

#[cfg(target_arch = "wasm32")]
fn js_err(e: JsValue, fallback: &str) -> String {
    e.as_string().filter(|s| !s.is_empty()).unwrap_or_else(|| fallback.to_string())
}

/// 用 XHR 发送原始字节。相比 fetch，XHR 能通过 upload.onprogress 提供
/// 真实的上行字节进度。
#[cfg(target_arch = "wasm32")]
async fn xhr_put(
    url: String,
    body: Rc<Vec<u8>>,
    on_progress: Rc<dyn Fn(u64)>,
) -> Result<String, String> {
    use std::cell::RefCell;

    let xhr = web_sys::XmlHttpRequest::new().map_err(|_| "无法创建上传请求".to_string())?;
    xhr.open_with_async("PUT", &url, true)
        .map_err(|e| js_err(e, "打开上传请求失败"))?;
    let _ = xhr.set_request_header("Content-Type", "application/octet-stream");
    xhr.set_with_credentials(true);

    let progress = Closure::<dyn FnMut(web_sys::ProgressEvent)>::new(
        move |e: web_sys::ProgressEvent| {
            if e.length_computable() {
                on_progress(e.loaded().max(0.0) as u64);
            }
        },
    );
    if let Ok(upload) = xhr.upload() {
        upload.set_onprogress(Some(progress.as_ref().unchecked_ref()));
    }
    // 事件回调由 JS 持有；转成 JsValue 后生命周期跟随 XHR 对象。
    let _progress_js = progress.into_js_value();

    let promise = js_sys::Promise::new(&mut |resolve, reject| {
        let resolve = Rc::new(RefCell::new(Some(resolve)));
        let reject_box = Rc::new(RefCell::new(Some(reject)));

        let xhr_load = xhr.clone();
        let resolve_load = resolve.clone();
        let reject_load = reject_box.clone();
        let onload = Closure::<dyn FnMut()>::new(move || {
            let status = xhr_load.status().unwrap_or(0);
            let text = xhr_load
                .response_text()
                .ok()
                .flatten()
                .unwrap_or_default()
                .trim()
                .to_string();
            if let Some(done) = resolve_load.borrow_mut().take() {
                if (200..300).contains(&status) {
                    let _ = done.call1(&JsValue::NULL, &JsValue::from_str(&text));
                } else {
                    let msg = if status == 401 {
                        "登录已过期，请重新登录".to_string()
                    } else if text.is_empty() {
                        format!("上传失败（HTTP {status}）")
                    } else {
                        text
                    };
                    if let Some(fail) = reject_load.borrow_mut().take() {
                        let _ = fail.call1(&JsValue::NULL, &JsValue::from_str(&msg));
                    }
                }
            }
        });
        xhr.set_onload(Some(onload.as_ref().unchecked_ref()));
        let _onload_js = onload.into_js_value();

        let reject_net = reject_box.clone();
        let onerror = Closure::<dyn FnMut()>::new(move || {
            if let Some(fail) = reject_net.borrow_mut().take() {
                let _ = fail.call1(&JsValue::NULL, &JsValue::from_str("网络中断，上传失败"));
            }
        });
        xhr.set_onerror(Some(onerror.as_ref().unchecked_ref()));
        let _onerror_js = onerror.into_js_value();

        let reject_abort = reject_box.clone();
        let onabort = Closure::<dyn FnMut()>::new(move || {
            if let Some(fail) = reject_abort.borrow_mut().take() {
                let _ = fail.call1(&JsValue::NULL, &JsValue::from_str("上传已取消"));
            }
        });
        xhr.set_onabort(Some(onabort.as_ref().unchecked_ref()));
        let _onabort_js = onabort.into_js_value();

        if let Err(e) = xhr.send_with_opt_u8_array(Some(body.as_slice())) {
            if let Some(fail) = reject_box.borrow_mut().take() {
                let msg = js_err(e, "发送上传请求失败");
                let _ = fail.call1(&JsValue::NULL, &JsValue::from_str(&msg));
            }
        }
    });

    match JsFuture::from(promise).await {
        Ok(v) => Ok(v.as_string().unwrap_or_default()),
        Err(e) => Err(js_err(e, "上传失败")),
    }
}

/// 分片请求失败时最多再试 2 次，避免偶发网络抖动导致整批失败。
#[cfg(target_arch = "wasm32")]
async fn xhr_put_retry(
    url: String,
    body: Rc<Vec<u8>>,
    on_progress: Rc<dyn Fn(u64)>,
) -> Result<String, String> {
    let mut last = String::new();
    for attempt in 0..3 {
        match xhr_put(url.clone(), body.clone(), on_progress.clone()).await {
            Ok(v) => return Ok(v),
            Err(e) => {
                last = e;
                if attempt < 2 {
                    // 立即重试即可；失败通常来自连接被边缘节点回收。
                    continue;
                }
            }
        }
    }
    Err(last)
}

#[cfg(target_arch = "wasm32")]
fn api_url(path: &str) -> String {
    crate::pages::showcase::asset(path)
}

#[cfg(target_arch = "wasm32")]
fn encode_component(raw: &str) -> String {
    js_sys::encode_uri_component(raw)
        .as_string()
        .unwrap_or_else(|| raw.replace(' ', "%20"))
}

#[cfg(target_arch = "wasm32")]
async fn new_upload_id() -> String {
    dioxus::document::eval(
        "return (window.crypto && crypto.randomUUID) ? crypto.randomUUID() : \
         ('u' + Date.now().toString(36) + Math.random().toString(36).slice(2));",
    )
    .await
    .ok()
    .and_then(|v| v.as_str().map(|s| s.to_string()))
    .unwrap_or_else(|| format!("u{}", js_sys::Date::now() as u64))
}

#[cfg(target_arch = "wasm32")]
async fn upload_single(
    file: &FileData,
    name: &str,
    size: u64,
    status: Signal<UploadStatus>,
    _cfg: UploadConfig,
    base: UploadStatus,
) -> Result<String, String> {
    let bytes = file
        .read_bytes()
        .await
        .map_err(|e| format!("读取文件失败：{e}"))?;
    if bytes.is_empty() {
        return Err(format!("{name} 是空文件"));
    }
    let meter = Meter::new(status, base, 0, size);
    meter.add(0, true);
    let url = format!(
        "{}?name={}",
        api_url("api/upload/file"),
        encode_component(name)
    );
    let seen = Rc::new(Cell::new(0u64));
    let progress = {
        let meter = meter.clone();
        let seen = seen.clone();
        // onprogress 给的是「本次请求已发送的绝对字节」；重试会从 0 重新计数，
        // 这里换算成增量，避免进度条因重试或回调重复而虚高。
        Rc::new(move |loaded: u64| {
            let loaded = loaded.min(size);
            let prev = seen.get();
            if loaded > prev {
                seen.set(loaded);
                meter.add(loaded - prev, false);
            }
        })
    };
    let result = xhr_put_retry(url, Rc::new(bytes.to_vec()), progress).await;
    if result.is_ok() {
        meter.finish_file();
    }
    result
}

#[cfg(target_arch = "wasm32")]
async fn upload_chunked(
    file: &FileData,
    name: &str,
    mut status: Signal<UploadStatus>,
    cfg: UploadConfig,
    base: UploadStatus,
) -> Result<String, String> {
    use futures_util::StreamExt;

    let size = file.size();
    let chunk_bytes = cfg.chunk_bytes.max(1);
    let total_chunks = ((size + chunk_bytes - 1) / chunk_bytes) as usize;
    let uid = new_upload_id().await;
    let meter = Meter::new(status, base, 0, size);
    meter.add(0, true);

    let done_bytes = Rc::new(Cell::new(0u64));
    let first_err = Rc::new(std::cell::RefCell::new(None::<String>));

    futures_util::stream::iter(0..total_chunks)
        .for_each_concurrent(cfg.parallel.max(1), |i| {
            let uid = uid.clone();
            let name = name.to_string();
            let meter = meter.clone();
            let done_bytes = done_bytes.clone();
            let first_err = first_err.clone();
            async move {
                if first_err.borrow().is_some() {
                    return;
                }
                let start = (i as u64) * chunk_bytes;
                let end = (start + chunk_bytes).min(size);
                let len = end - start;
                let part = match read_file_chunk(file, start, end).await {
                    Ok(p) => Rc::new(p),
                    Err(e) => {
                        *first_err.borrow_mut() = Some(e);
                        return;
                    }
                };
                let url = api_url(&format!(
                    "api/upload/chunk/{}/{}/{}",
                    uid,
                    i,
                    total_chunks
                ));
                let seen = Rc::new(Cell::new(0u64));
                let progress = {
                    let seen = seen.clone();
                    let meter = meter.clone();
                    Rc::new(move |loaded: u64| {
                        let loaded = loaded.min(len);
                        let prev = seen.get();
                        if loaded > prev {
                            seen.set(loaded);
                            meter.add(loaded - prev, false);
                        }
                    })
                };
                match xhr_put_retry(url, part, progress).await {
                    Ok(_) => {
                        let prev = seen.get();
                        if prev < len {
                            meter.add(len - prev, false);
                        }
                        let sent = done_bytes.get() + len;
                        done_bytes.set(sent);
                    }
                    Err(e) => {
                        *first_err.borrow_mut() = Some(format!("{name} 分片 {}/{total_chunks} 上传失败：{e}", i + 1));
                    }
                }
            }
        })
        .await;

    if let Some(e) = first_err.borrow().as_ref() {
        let abort_url = api_url(&format!("api/upload/abort/{uid}"));
        let _ = xhr_put(abort_url, Rc::new(Vec::new()), Rc::new(|_| {})).await;
        return Err(e.clone());
    }

    meter.finish_file();
    let mut st = status();
    st.active = true;
    st.phase = "合并分片".into();
    st.bytes_done = st.bytes_total;
    st.speed_bps = meter.speed.get();
    status.set(st);

    finalize_upload(uid, name.to_string(), total_chunks)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
async fn read_file_chunk(
    file: &FileData,
    start: u64,
    end: u64,
) -> Result<Vec<u8>, String> {
    let js_file = file
        .inner()
        .downcast_ref::<web_sys::File>()
        .ok_or_else(|| "无法读取浏览器文件对象".to_string())?;
    let blob = js_file
        .slice_with_f64_and_f64(start as f64, end as f64)
        .map_err(|_| "切片文件失败".to_string())?;
    let buf = JsFuture::from(blob.array_buffer())
        .await
        .map_err(|_| "读取文件分片失败".to_string())?;
    Ok(js_sys::Uint8Array::new(&buf).to_vec())
}

// ==================== 服务端渲染占位 ====================

#[cfg(not(target_arch = "wasm32"))]
pub async fn upload_one(
    _file: &FileData,
    _status: Signal<UploadStatus>,
    _cfg: UploadConfig,
    _base_bytes: u64,
    _total_bytes: u64,
    _file_index: usize,
    _file_count: usize,
) -> Result<String, String> {
    Err("上传仅支持在浏览器中使用".into())
}
