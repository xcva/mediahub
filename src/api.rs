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

/// 读取当前请求里的会话 Cookie
#[cfg(feature = "server")]
fn session_from_ctx(ctx: &FullstackContext) -> Option<String> {
    let parts = ctx.parts_mut();
    let raw = parts.headers.get(http::header::COOKIE)?.to_str().ok()?;
    for pair in raw.split(';') {
        let mut kv = pair.splitn(2, '=');
        if kv.next()?.trim() == SESSION_COOKIE {
            return Some(kv.next()?.trim().to_string());
        }
    }
    None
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
pub async fn bulk_set_category(ids: Vec<i64>, category: String) -> ServerFnResult<usize> {
    let state = require_auth()?;
    let count = state
        .db
        .bulk_set_category(&ids, &category)
        .map_err(|e| ServerFnError::new(format!("批量设置分类失败: {e}")))?;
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
    state
        .db
        .all_settings()
        .map_err(|e| ServerFnError::new(format!("读取设置失败: {e}")))
}

#[server(prefix = "/api")]
pub async fn save_settings(settings: std::collections::HashMap<String, String>) -> ServerFnResult<bool> {
    let state = require_auth()?;
    for (k, v) in settings {
        state
            .db
            .set_setting(&k, &v)
            .map_err(|e| ServerFnError::new(format!("保存设置失败: {e}")))?;
    }
    Ok(true)
}

/// 上传本地图片，返回可直接给 asset() 使用的相对路径。
/// 文件写入数据库同级的 uploads 目录，随数据卷一起持久化。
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
    // 图片 12 MB，视频 256 MB：视频通过 CBOR 上传，限制比图片宽松。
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
            "当前为 S3 模式，但 S3 上传尚未接入；请到「存储配置」切回本地存储后再上传。",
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

/// 分片上传：把一片写入临时目录。upload_id 由客户端生成，服务端只作安全化处理。
/// 每片请求体远小于反代上限（如 Cloudflare 100MB），绕过 413。
#[server(prefix = "/api")]
pub async fn upload_chunk(
    upload_id: String,
    index: usize,
    total: usize,
    bytes: Vec<u8>,
) -> ServerFnResult<bool> {
    let state = require_auth()?;
    // 存储后端校验：非本地模式直接拒绝，避免数据落到意料之外的地方。
    let backend = state
        .db
        .get_setting("storage_backend")
        .map_err(|e| ServerFnError::new(format!("读取存储配置失败: {e}")))?
        .unwrap_or_else(|| "local".into());
    if backend != "local" {
        return Err(ServerFnError::new(
            "当前为 S3 模式，但 S3 上传尚未接入；请切回本地存储后再上传。",
        ));
    }
    if bytes.is_empty() || index >= total || total == 0 {
        return Err(ServerFnError::new("分片参数无效"));
    }
    // upload_id 只允许字母数字/连字符，防止路径穿越。
    let uid: String = upload_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    if uid.is_empty() {
        return Err(ServerFnError::new("上传标识无效"));
    }
    let dir = state.cfg.upload_dir.join(".chunks").join(&uid);
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| ServerFnError::new(format!("创建分片目录失败: {e}")))?;
    let part = dir.join(format!("{index:06}.part"));
    tokio::fs::write(&part, &bytes)
        .await
        .map_err(|e| ServerFnError::new(format!("保存分片失败: {e}")))?;
    Ok(true)
}

/// 完成分片上传：按序拼接所有分片为最终文件，返回可给 asset() 用的相对路径。
#[server(prefix = "/api")]
pub async fn finalize_upload(
    upload_id: String,
    name: String,
    total: usize,
) -> ServerFnResult<String> {
    let state = require_auth()?;
    if total == 0 {
        return Err(ServerFnError::new("分片数量无效"));
    }
    let ext = std::path::Path::new(&name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_video = matches!(ext.as_str(), "mp4" | "webm" | "ogg" | "m4v");
    if !is_video && !matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif" | "avif") {
        return Err(ServerFnError::new("不支持的文件类型"));
    }
    let max_bytes = if is_video { 2 * 1024 * 1024 * 1024 } else { 12 * 1024 * 1024 };
    let uid: String = upload_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    let dir = state.cfg.upload_dir.join(".chunks").join(&uid);

    let stem: String = std::path::Path::new(&name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("upload")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    let stem = if stem.is_empty() { "upload".to_string() } else { stem };
    let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S%3f").to_string();
    let file_name = format!("{stamp}-{stem}.{ext}");
    let out_path = state.cfg.upload_dir.join(&file_name);

    use tokio::io::AsyncWriteExt;
    let mut out = tokio::fs::File::create(&out_path)
        .await
        .map_err(|e| ServerFnError::new(format!("创建目标文件失败: {e}")))?;
    let mut written = 0u64;
    for i in 0..total {
        let part = dir.join(format!("{i:06}.part"));
        let data = tokio::fs::read(&part)
            .await
            .map_err(|e| ServerFnError::new(format!("读取分片 {i} 失败: {e}")))?;
        written += data.len() as u64;
        if written > max_bytes {
            let _ = tokio::fs::remove_file(&out_path).await;
            let _ = tokio::fs::remove_dir_all(&dir).await;
            return Err(ServerFnError::new(if is_video {
                "视频不能超过 2 GB"
            } else {
                "图片不能超过 12 MB"
            }));
        }
        out.write_all(&data)
            .await
            .map_err(|e| ServerFnError::new(format!("写入文件失败: {e}")))?;
    }
    out.flush()
        .await
        .map_err(|e| ServerFnError::new(format!("刷新文件失败: {e}")))?;
    drop(out);
    // 清理该上传的临时分片目录。
    let _ = tokio::fs::remove_dir_all(&dir).await;

    Ok(format!("uploads/{file_name}"))
}

/// 公开页只需要少量展示设置（无需登录）
/// 本地存储真实状态：上传目录、文件数、占用字节。供后台存储面板展示，不依赖假数据。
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
    Ok(out)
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
    Ok(all.into_iter().filter(|(k, _)| keys.contains(&k.as_str())).collect())
}
