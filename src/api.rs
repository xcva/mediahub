//! Server Functions：前端调用的全部接口。
//! 鉴权在服务端完成，前端只拿到业务数据或模糊错误提示。
use crate::models::Work;
use dioxus::prelude::*;

#[cfg(feature = "server")]
use crate::auth::{AuthState, LoginError};
#[cfg(feature = "server")]
use dioxus_fullstack_core::FullstackContext;
#[cfg(feature = "server")]
const SESSION_COOKIE: &str = "mh_session";

/// 进程级单例：server functions 在独立 HTTP 请求中执行，拿不到 Dioxus
/// 组件树的 context，因此用 OnceLock 承载共享状态（单容器单进程场景）。
#[cfg(feature = "server")]
static AUTH_STATE: std::sync::OnceLock<AuthState> = std::sync::OnceLock::new();

#[cfg(feature = "server")]
pub fn init_auth_state(state: AuthState) {
    let _ = AUTH_STATE.set(state);
}

#[cfg(feature = "server")]
fn auth() -> ServerFnResult<AuthState> {
    AUTH_STATE.get().cloned().ok_or_else(|| ServerFnError::new("服务未初始化"))
}

/// 供 axum 原生路由（动态 favicon）读取共享状态。
#[cfg(feature = "server")]
pub(crate) fn shared_state() -> Option<AuthState> {
    AUTH_STATE.get().cloned()
}

/// 头像内容版本：本地文件取大小 + mtime，远程 URL 取 URL 哈希。
/// 前端把它拼到 favicon 地址上，换头像后浏览器会重新请求图标。
#[cfg(feature = "server")]
fn avatar_version(avatar: &str) -> String {
    use sha2::{Digest, Sha256};
    let avatar = avatar.trim();
    if avatar.starts_with("http://") || avatar.starts_with("https://") {
        let mut hasher = Sha256::new();
        hasher.update(avatar.as_bytes());
        return format!("{:x}", hasher.finalize())[..16].to_string();
    }
    crate::thumbs::version_for(avatar).unwrap_or_default()
}

/// 给设置表补一个只读的 `avatar_version`，不写入数据库。
#[cfg(feature = "server")]
fn with_avatar_version(
    mut settings: std::collections::HashMap<String, String>,
) -> std::collections::HashMap<String, String> {
    let avatar = settings
        .get("avatar")
        .cloned()
        .unwrap_or_else(|| "assets/img/avatar.jpg".to_string());
    let version = avatar_version(&avatar);
    settings.insert("avatar_version".into(), version);
    settings
}

/// 读取请求头里的会话 Cookie
#[cfg(feature = "server")]
fn session_from_headers(headers: &http::HeaderMap) -> Option<String> {
    let raw = headers.get(http::header::COOKIE)?.to_str().ok()?;
    for pair in raw.split(';') {
        let mut kv = pair.splitn(2, '=');
        if kv.next()?.trim() == SESSION_COOKIE {
            return Some(kv.next()?.trim().to_string());
        }
    }
    None
}

/// 读取当前请求里的会话 Cookie
#[cfg(feature = "server")]
fn session_from_ctx(ctx: &FullstackContext) -> Option<String> {
    let parts = ctx.parts_mut();
    session_from_headers(&parts.headers)
}

/// 原始上传路由（axum handler）没有 FullstackContext，用同一个签名 Cookie 校验登录。
#[cfg(feature = "server")]
pub(crate) fn authed_state_from_headers(headers: &http::HeaderMap) -> Option<AuthState> {
    let state = AUTH_STATE.get()?.clone();
    if session_from_headers(headers)
        .map(|v| state.verify_session(&v))
        .unwrap_or(false)
    {
        Some(state)
    } else {
        None
    }
}

#[cfg(feature = "server")]
fn set_cookie(state: &AuthState, value: String, max_age: i64) {
    let ctx = FullstackContext::current().expect("server fn context");
    let mut cookie = format!(
        "{}={}; Path={}; HttpOnly; SameSite=Lax; Max-Age={}",
        SESSION_COOKIE,
        value,
        state.cfg.cookie_path(),
        max_age.max(0),
    );
    if state.cfg.cookie_secure {
        cookie.push_str("; Secure");
    }
    ctx.add_response_header(
        http::header::SET_COOKIE,
        http::HeaderValue::from_str(&cookie).unwrap_or_else(|_| http::HeaderValue::from_static("")),
    );
}

#[cfg(feature = "server")]
fn require_auth() -> ServerFnResult<AuthState> {
    let state = auth()?;
    let ctx = FullstackContext::current().ok_or_else(|| ServerFnError::new("无请求上下文"))?;
    let ok = session_from_ctx(&ctx)
        .map(|v| state.verify_session(&v))
        .unwrap_or(false);
    if !ok {
        return Err(ServerFnError::new("登录已过期，请重新登录"));
    }
    Ok(state)
}

// ==================== 登录 / 会话 ====================

/// 登录。成功返回 true 并写入会话 Cookie；失败返回模糊提示或封禁剩余秒数。
#[server(prefix = "/api")]
pub async fn login(username: String, password: String) -> ServerFnResult<bool> {
    let state = auth()?;
    let ctx = FullstackContext::current().ok_or_else(|| ServerFnError::new("无请求上下文"))?;
    let ip = state.client_ip(&ctx);
    match state.login(&ip, &username, &password) {
        Ok(()) => {
            let token = state.make_session(&username);
            let max_age = state.cfg.session_hours * 3600;
            set_cookie(&state, token, max_age);
            Ok(true)
        }
        Err(LoginError::Banned(secs)) => Err(ServerFnError::new(format!(
            "尝试次数过多，请在 {} 秒后重试",
            secs.max(1)
        ))),
        Err(e) => Err(ServerFnError::new(e.message())),
    }
}

#[server(prefix = "/api")]
pub async fn logout() -> ServerFnResult<bool> {
    let state = auth()?;
    // Max-Age=0 立即过期
    set_cookie(&state, String::new(), 0);
    Ok(true)
}

/// 前端启动时探测登录态
#[server(prefix = "/api")]
pub async fn check_auth() -> ServerFnResult<bool> {
    let state = auth()?;
    let ctx = FullstackContext::current().ok_or_else(|| ServerFnError::new("无请求上下文"))?;
    Ok(session_from_ctx(&ctx)
        .map(|v| state.verify_session(&v))
        .unwrap_or(false))
}

// ==================== 作品 CRUD ====================

#[server(prefix = "/api")]
pub async fn list_works(featured_only: bool) -> ServerFnResult<Vec<Work>> {
    let state = if featured_only {
        auth()?
    } else {
        require_auth()?
    };
    state
        .db
        .list_works(featured_only)
        .map_err(|e| ServerFnError::new(format!("读取作品失败: {e}")))
}

#[server(prefix = "/api")]
pub async fn create_work(mut work: Work) -> ServerFnResult<i64> {
    let state = require_auth()?;
    if work.year.is_empty() {
        work.year = chrono::Utc::now().format("%Y.%m").to_string();
    }
    state
        .db
        .create_work(&work)
        .map_err(|e| ServerFnError::new(format!("添加作品失败: {e}")))
}

#[server(prefix = "/api")]
pub async fn update_work(work: Work) -> ServerFnResult<bool> {
    let state = require_auth()?;
    state
        .db
        .update_work(&work)
        .map_err(|e| ServerFnError::new(format!("更新作品失败: {e}")))?;
    Ok(true)
}

#[server(prefix = "/api")]
pub async fn bulk_create_works(works: Vec<Work>) -> ServerFnResult<usize> {
    let state = require_auth()?;
    let count = state
        .db
        .bulk_create_works(&works)
        .map_err(|e| ServerFnError::new(format!("批量创建作品失败: {e}")))?;
    Ok(count)
}

#[server(prefix = "/api")]
pub async fn delete_work(id: i64) -> ServerFnResult<bool> {
    let state = require_auth()?;
    state
        .db
        .delete_work(id)
        .map_err(|e| ServerFnError::new(format!("删除作品失败: {e}")))?;
    Ok(true)
}

#[server(prefix = "/api")]
pub async fn move_work(id: i64, up: bool) -> ServerFnResult<bool> {
    let state = require_auth()?;
    state
        .db
        .move_work(id, up)
        .map_err(|e| ServerFnError::new(format!("调整排序失败: {e}")))
}

#[server(prefix = "/api")]
pub async fn set_work_featured(id: i64, featured: bool) -> ServerFnResult<bool> {
    let state = require_auth()?;
    state
        .db
        .set_work_featured(id, featured)
        .map_err(|e| ServerFnError::new(format!("更新展示状态失败: {e}")))?;
    Ok(true)
}

#[server(prefix = "/api")]
pub async fn bulk_set_featured(ids: Vec<i64>, featured: bool) -> ServerFnResult<usize> {
    let state = require_auth()?;
    let count = state
        .db
        .bulk_set_featured(&ids, featured)
        .map_err(|e| ServerFnError::new(format!("批量更新展示状态失败: {e}")))?;
    Ok(count)
}

#[server(prefix = "/api")]
pub async fn bulk_set_series(ids: Vec<i64>, series: String) -> ServerFnResult<usize> {
    let state = require_auth()?;
    let count = state
        .db
        .bulk_set_series(&ids, &series)
        .map_err(|e| ServerFnError::new(format!("批量设置系列失败: {e}")))?;
    Ok(count)
}

#[server(prefix = "/api")]
pub async fn bulk_clear_series(ids: Vec<i64>) -> ServerFnResult<usize> {
    let state = require_auth()?;
    let count = state
        .db
        .bulk_clear_series(&ids)
        .map_err(|e| ServerFnError::new(format!("批量移出系列失败: {e}")))?;
    Ok(count)
}

/// 整组改名；新名字为空时等同于把该系列全部移出分组。
#[server(prefix = "/api")]
pub async fn rename_series(from: String, to: String) -> ServerFnResult<usize> {
    let state = require_auth()?;
    let count = state
        .db
        .rename_series(&from, &to)
        .map_err(|e| ServerFnError::new(format!("重命名系列失败: {e}")))?;
    Ok(count)
}

#[server(prefix = "/api")]
pub async fn bulk_delete_works(ids: Vec<i64>) -> ServerFnResult<usize> {
    let state = require_auth()?;
    let count = state
        .db
        .bulk_delete_works(&ids)
        .map_err(|e| ServerFnError::new(format!("批量删除失败: {e}")))?;
    Ok(count)
}

// ==================== 设置 ====================

#[server(prefix = "/api")]
pub async fn get_settings() -> ServerFnResult<std::collections::HashMap<String, String>> {
    let state = require_auth()?;
    let settings = state
        .db
        .all_settings()
        .map_err(|e| ServerFnError::new(format!("读取设置失败: {e}")))?;
    Ok(with_avatar_version(settings))
}

#[server(prefix = "/api")]
pub async fn save_settings(settings: std::collections::HashMap<String, String>) -> ServerFnResult<bool> {
    let state = require_auth()?;
    // 一次性事务写入：公开页不会读到保存到一半的联系方式/头像。
    state
        .db
        .set_settings(&settings)
        .map_err(|e| ServerFnError::new(format!("保存设置失败: {e}")))?;
    Ok(true)
}

/// 上传小体积素材（目前用于浏览器抓取的视频封面 JPEG）。
/// 大文件走 `/api/upload/*` 原始二进制接口，避免 JSON 数组膨胀。
#[server(prefix = "/api")]
pub async fn upload_asset(name: String, bytes: Vec<u8>) -> ServerFnResult<String> {
    let state = require_auth()?;

    if bytes.is_empty() {
        return Err(ServerFnError::new("文件为空"));
    }
    let ext = std::path::Path::new(&name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_video = matches!(ext.as_str(), "mp4" | "webm" | "ogg" | "m4v");
    // 仅服务端生成的小图会走这里；仍保留类型与大小校验。
    let max_bytes = if is_video { 256 * 1024 * 1024 } else { 12 * 1024 * 1024 };
    if bytes.len() > max_bytes {
        return Err(ServerFnError::new(if is_video {
            "视频不能超过 256 MB"
        } else {
            "图片不能超过 12 MB"
        }));
    }
    if !is_video && !matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif" | "avif") {
        return Err(ServerFnError::new(
            "仅支持 jpg / png / webp / gif / avif 图片，或 mp4 / webm / ogg / m4v 视频",
        ));
    }

    // 存储后端：当前只有本地存储是真实实现的。若用户在后台切到 S3，
    // 明确报错而不是静默写本地再假装成功，避免数据落到意料之外的地方。
    let backend = state
        .db
        .get_setting("storage_backend")
        .map_err(|e| ServerFnError::new(format!("读取存储配置失败: {e}")))?
        .unwrap_or_else(|| "local".into());
    if backend != "local" {
        return Err(ServerFnError::new(
            "当前为 S3 模式，但 S3 上传尚未接入；请到「存储与上传」切回本地存储后再上传。",
        ));
    }

    let stem = std::path::Path::new(&name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("image")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>();
    let stem = if stem.is_empty() { "image".to_string() } else { stem };
    let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S%3f").to_string();
    let file_name = format!("{stamp}-{stem}.{ext}");

    tokio::fs::create_dir_all(&state.cfg.upload_dir)
        .await
        .map_err(|e| ServerFnError::new(format!("创建上传目录失败: {e}")))?;
    let path = state.cfg.upload_dir.join(&file_name);
    tokio::fs::write(&path, &bytes)
        .await
        .map_err(|e| ServerFnError::new(format!("保存图片失败: {e}")))?;

    Ok(format!("uploads/{file_name}"))
}

/// 完成分片上传：按序流式拼接所有分片为最终文件，返回可给 asset() 用的相对路径。
/// 实际逻辑在 `upload_server::finalize`，与原始路由共用同一套校验和临时目录。
#[server(prefix = "/api")]
pub async fn finalize_upload(
    upload_id: String,
    name: String,
    total: usize,
) -> ServerFnResult<String> {
    let state = require_auth()?;
    crate::upload_server::finalize(&state, &upload_id, &name, total)
        .await
        .map_err(ServerFnError::new)
}

/// 清理上传失败留下的临时分片，返回清理的文件数。
#[server(prefix = "/api")]
pub async fn cleanup_upload_chunks() -> ServerFnResult<usize> {
    let state = require_auth()?;
    Ok(crate::upload_server::cleanup_all_chunks(&state.cfg).await)
}

/// 本地存储真实状态：上传目录、文件数、占用字节，以及临时分片残留。
/// 供后台存储面板展示，不依赖假数据。
#[server(prefix = "/api")]
pub async fn storage_status() -> ServerFnResult<std::collections::HashMap<String, String>> {
    let state = require_auth()?;
    let mut out = std::collections::HashMap::new();
    out.insert("backend".into(), state.db.get_setting("storage_backend")
        .map_err(|e| ServerFnError::new(format!("读取存储配置失败: {e}")))?
        .unwrap_or_else(|| "local".into()));
    let dir = state.cfg.upload_dir.to_string_lossy().into_owned();
    out.insert("dir".into(), dir.clone());
    let mut files = 0usize;
    let mut bytes = 0u64;
    if let Ok(mut rd) = tokio::fs::read_dir(&state.cfg.upload_dir).await {
        while let Ok(Some(entry)) = rd.next_entry().await {
            if let Ok(meta) = entry.metadata().await {
                if meta.is_file() {
                    files += 1;
                    bytes += meta.len();
                }
            }
        }
    }
    out.insert("files".into(), files.to_string());
    out.insert("bytes".into(), bytes.to_string());
    let (chunk_files, chunk_bytes) = crate::upload_server::chunk_usage(&state.cfg).await;
    out.insert("chunk_files".into(), chunk_files.to_string());
    out.insert("chunk_bytes".into(), chunk_bytes.to_string());
    Ok(out)
}

/// 扫描 uploads 中超过 24 小时且未被任何作品引用的文件。
/// 只返回统计与示例，不自动删除。
#[server(prefix = "/api")]
pub async fn scan_orphan_uploads() -> ServerFnResult<std::collections::HashMap<String, String>> {
    let state = require_auth()?;
    let report = crate::storage::scan_orphans(&state.db, &state.cfg)
        .await
        .map_err(ServerFnError::new)?;
    let mut out = std::collections::HashMap::new();
    out.insert("files".into(), report.files.to_string());
    out.insert("bytes".into(), report.bytes.to_string());
    out.insert("summary".into(), report.summary());
    out.insert("samples".into(), report.samples.join("\n"));
    Ok(out)
}

/// 用户二次确认后，删除未引用文件；内部会重新扫描，避免使用过期列表。
#[server(prefix = "/api")]
pub async fn cleanup_orphan_uploads(confirm: bool) -> ServerFnResult<std::collections::HashMap<String, String>> {
    let state = require_auth()?;
    if !confirm {
        return Err(ServerFnError::new("请确认后再清理"));
    }
    let report = crate::storage::cleanup_orphans(&state.db, &state.cfg)
        .await
        .map_err(ServerFnError::new)?;
    let mut out = std::collections::HashMap::new();
    out.insert("files".into(), report.files.to_string());
    out.insert("bytes".into(), report.bytes.to_string());
    out.insert("summary".into(), report.summary());
    Ok(out)
}

/// 视频优化队列状态：ffmpeg 是否可用、开关与各状态数量。
#[server(prefix = "/api")]
pub async fn transcode_status() -> ServerFnResult<std::collections::HashMap<String, String>> {
    let state = require_auth()?;
    let counts = state
        .db
        .transcode_counts()
        .map_err(|e| ServerFnError::new(format!("读取转码状态失败: {e}")))?;
    let pending = counts.get("").copied().unwrap_or(0) + counts.get("queued").copied().unwrap_or(0);
    let mut out = std::collections::HashMap::new();
    out.insert(
        "ffmpeg".into(),
        crate::video::ffmpeg_version().await.unwrap_or_default(),
    );
    out.insert(
        "enabled".into(),
        state
            .db
            .get_setting("video_transcode")
            .ok()
            .flatten()
            .unwrap_or_else(|| "1".into()),
    );
    out.insert("pending".into(), pending.to_string());
    out.insert("running".into(), counts.get("running").copied().unwrap_or(0).to_string());
    out.insert("done".into(), counts.get("done").copied().unwrap_or(0).to_string());
    out.insert("failed".into(), counts.get("failed").copied().unwrap_or(0).to_string());
    Ok(out)
}

/// 重新排队失败的视频；成功返回影响行数。
#[server(prefix = "/api")]
pub async fn retry_failed_transcodes() -> ServerFnResult<usize> {
    let state = require_auth()?;
    state
        .db
        .retry_failed_transcodes()
        .map_err(|e| ServerFnError::new(format!("重新排队失败: {e}")))
}

#[server(prefix = "/api")]
pub async fn public_settings() -> ServerFnResult<std::collections::HashMap<String, String>> {
    let state = auth()?;
    let all = state
        .db
        .all_settings()
        .map_err(|e| ServerFnError::new(format!("读取设置失败: {e}")))?;
    let keys = ["display_name", "title", "phone", "wechat", "email", "avatar",
                "columns", "show_videos", "show_photos", "minimal_cards"];
    let public: std::collections::HashMap<_, _> = all
        .into_iter()
        .filter(|(k, _)| keys.contains(&k.as_str()))
        .collect();
    Ok(with_avatar_version(public))
}
