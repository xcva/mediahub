//! 原始二进制上传接口（服务端）。
//!
//! server function 的参数默认走 JSON 序列化，`Vec<u8>` 会被展开成数字数组，
//! 体积约膨胀 3 倍且编解码消耗 CPU。上传接口改为 axum 原生路由：
//!   - `PUT /api/upload/file?name=...`              小文件一次写完
//!   - `PUT /api/upload/chunk/{uid}/{index}/{total}` 大文件分片写临时目录
//!   - `PUT /api/upload/abort/{uid}`                失败时清理临时分片
//!
//! 鉴权仍复用 HMAC 会话 Cookie；分片临时目录放在 uploads 之外，避免被静态服务暴露。
use crate::auth::AuthState;
use crate::config::Config;
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Path, Query},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::put,
    Router,
};
use futures_util::StreamExt;
use serde::Deserialize;
use std::path::{Path as FsPath, PathBuf};
use tokio::io::AsyncWriteExt;

/// 单次 HTTP 请求体上限。分片最大可选 16 MB，留一倍余量。
const MAX_REQUEST_BYTES: u64 = 32 * 1024 * 1024;
/// 单片写入上限，防止绕过前端直接构造超大分片。
const MAX_CHUNK_BYTES: u64 = 20 * 1024 * 1024;
const MAX_VIDEO_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_PHOTO_BYTES: u64 = 12 * 1024 * 1024;
const MAX_CHUNKS: usize = 4096;

struct ApiError(StatusCode, String);

impl ApiError {
    fn bad(msg: impl Into<String>) -> Self {
        Self(StatusCode::BAD_REQUEST, msg.into())
    }
    fn unauthorized() -> Self {
        Self(StatusCode::UNAUTHORIZED, "登录已过期，请重新登录".into())
    }
    fn internal(msg: impl Into<String>) -> Self {
        Self(StatusCode::INTERNAL_SERVER_ERROR, msg.into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, self.1).into_response()
    }
}

type ApiResult<T> = Result<T, ApiError>;

pub fn router() -> Router {
    Router::new()
        .route("/api/upload/file", put(upload_file))
        .route("/api/upload/chunk/{upload_id}/{index}/{total}", put(upload_chunk))
        .route("/api/upload/abort/{upload_id}", put(abort_upload))
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES as usize))
}

fn authed(headers: &HeaderMap) -> ApiResult<AuthState> {
    crate::api::authed_state_from_headers(headers).ok_or_else(ApiError::unauthorized)
}

fn require_local(auth: &AuthState) -> ApiResult<()> {
    let backend = auth
        .db
        .get_setting("storage_backend")
        .map_err(|e| ApiError::internal(format!("读取存储配置失败: {e}")))?
        .unwrap_or_else(|| "local".into());
    if backend != "local" {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "当前为 S3 模式，但 S3 上传尚未接入；请到「存储与上传」切回本地存储。".into(),
        ));
    }
    Ok(())
}

fn clean_uid(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.len() > 80 {
        return None;
    }
    if !raw
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    Some(raw.to_string())
}

fn file_ext(name: &str) -> ApiResult<(String, bool)> {
    let ext = std::path::Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_video = matches!(ext.as_str(), "mp4" | "webm" | "ogg" | "m4v");
    let is_photo = matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif" | "avif");
    if !is_video && !is_photo {
        return Err(ApiError::bad(
            "仅支持 jpg / png / webp / gif / avif 图片，或 mp4 / webm / ogg / m4v 视频",
        ));
    }
    Ok((ext, is_video))
}

fn safe_stem(name: &str) -> String {
    let stem = std::path::Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("upload")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>();
    if stem.is_empty() {
        "upload".to_string()
    } else {
        stem
    }
}

fn output_name(name: &str, ext: &str) -> String {
    let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S%3f");
    format!("{stamp}-{}.{ext}", safe_stem(name))
}

/// 分片/临时目录：放在 uploads 的同级目录，不通过静态文件服务暴露。
pub(crate) fn chunks_dir(cfg: &Config) -> PathBuf {
    cfg.upload_dir
        .parent()
        .map(|p| p.join(".upload_chunks"))
        .unwrap_or_else(|| PathBuf::from(".upload_chunks"))
}

/// 启动时清理上次异常退出的残留分片（单进程部署，重启时不会有进行中的上传）。
pub async fn cleanup_stale_chunks(cfg: &Config) {
    let dir = chunks_dir(cfg);
    let _ = tokio::fs::remove_dir_all(dir).await;
}

/// 统计临时分片占用，供后台存储面板展示。
pub async fn chunk_usage(cfg: &Config) -> (usize, u64) {
    async fn walk(path: &FsPath, files: &mut usize, bytes: &mut u64) {
        let mut rd = match tokio::fs::read_dir(path).await {
            Ok(rd) => rd,
            Err(_) => return,
        };
        while let Ok(Some(entry)) = rd.next_entry().await {
            match entry.file_type().await {
                Ok(t) if t.is_dir() => {
                    Box::pin(walk(&entry.path(), files, bytes)).await;
                }
                Ok(t) if t.is_file() => {
                    if let Ok(meta) = entry.metadata().await {
                        *files += 1;
                        *bytes += meta.len();
                    }
                }
                _ => {}
            }
        }
    }
    let mut files = 0usize;
    let mut bytes = 0u64;
    walk(&chunks_dir(cfg), &mut files, &mut bytes).await;
    (files, bytes)
}

/// 删除全部临时分片，返回删除的文件数。
pub async fn cleanup_all_chunks(cfg: &Config) -> usize {
    let (files, _) = chunk_usage(cfg).await;
    let _ = tokio::fs::remove_dir_all(chunks_dir(cfg)).await;
    files
}

async fn save_body(body: Body, path: &FsPath, max_bytes: u64) -> Result<u64, String> {
    let mut file = tokio::fs::File::create(path)
        .await
        .map_err(|e| format!("创建文件失败: {e}"))?;
    let mut stream = body.into_data_stream();
    let mut written = 0u64;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("读取上传数据失败: {e}"))?;
        written += chunk.len() as u64;
        if written > max_bytes {
            return Err(format!("文件超过上限（{}）", human_size(max_bytes)));
        }
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("写入文件失败: {e}"))?;
    }
    file.flush()
        .await
        .map_err(|e| format!("刷新文件失败: {e}"))?;
    Ok(written)
}

fn human_size(n: u64) -> String {
    if n >= 1024 * 1024 * 1024 {
        format!("{:.0} GB", n as f64 / (1024.0 * 1024.0 * 1024.0))
    } else {
        format!("{:.0} MB", n as f64 / (1024.0 * 1024.0))
    }
}

#[derive(Deserialize)]
struct FileQuery {
    name: String,
}

async fn upload_file(
    headers: HeaderMap,
    Query(q): Query<FileQuery>,
    body: Body,
) -> ApiResult<Response> {
    let auth = authed(&headers)?;
    require_local(&auth)?;
    let (ext, is_video) = file_ext(&q.name)?;
    let max_bytes = if is_video {
        MAX_CHUNK_BYTES
    } else {
        MAX_PHOTO_BYTES
    };

    tokio::fs::create_dir_all(&auth.cfg.upload_dir)
        .await
        .map_err(|e| ApiError::internal(format!("创建上传目录失败: {e}")))?;
    let file_name = output_name(&q.name, &ext);
    let path = auth.cfg.upload_dir.join(&file_name);
    let saved = save_body(body, &path, max_bytes).await;
    let size = match saved {
        Ok(n) => n,
        Err(e) => {
            let _ = tokio::fs::remove_file(&path).await;
            return Err(ApiError::bad(e));
        }
    };
    if size == 0 {
        let _ = tokio::fs::remove_file(&path).await;
        return Err(ApiError::bad("文件为空"));
    }
    Ok((StatusCode::OK, format!("uploads/{file_name}")).into_response())
}

async fn upload_chunk(
    headers: HeaderMap,
    Path((upload_id, index, total)): Path<(String, usize, usize)>,
    body: Body,
) -> ApiResult<Response> {
    let auth = authed(&headers)?;
    require_local(&auth)?;
    let uid = clean_uid(&upload_id).ok_or_else(|| ApiError::bad("上传标识无效"))?;
    if total == 0 || total > MAX_CHUNKS || index >= total {
        return Err(ApiError::bad("分片参数无效"));
    }
    let dir = chunks_dir(&auth.cfg).join(&uid);
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| ApiError::internal(format!("创建分片目录失败: {e}")))?;

    // 先写临时文件再原子改名：网络重试时不会出现同一分片被并发写坏。
    let tmp = dir.join(format!(
        "{index:06}.part.tmp-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    let saved = save_body(body, &tmp, MAX_CHUNK_BYTES).await;
    if let Err(e) = saved {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(ApiError::bad(e));
    }
    let part = dir.join(format!("{index:06}.part"));
    tokio::fs::rename(&tmp, &part)
        .await
        .map_err(|e| ApiError::internal(format!("保存分片失败: {e}")))?;
    Ok((StatusCode::OK, "ok").into_response())
}

async fn abort_upload(
    headers: HeaderMap,
    Path(upload_id): Path<String>,
) -> ApiResult<Response> {
    let auth = authed(&headers)?;
    if let Some(uid) = clean_uid(&upload_id) {
        let dir = chunks_dir(&auth.cfg).join(uid);
        let _ = tokio::fs::remove_dir_all(dir).await;
    }
    Ok((StatusCode::OK, "ok").into_response())
}

/// 合并分片为最终文件。由 `finalize_upload` server function 调用。
pub(crate) async fn finalize(
    auth: &AuthState,
    upload_id: &str,
    name: &str,
    total: usize,
) -> Result<String, String> {
    if total == 0 || total > MAX_CHUNKS {
        return Err("分片数量无效".into());
    }
    let uid = clean_uid(upload_id).ok_or_else(|| "上传标识无效".to_string())?;
    let (ext, is_video) = file_ext(name).map_err(|e| e.1)?;
    let max_bytes = if is_video {
        MAX_VIDEO_BYTES
    } else {
        MAX_PHOTO_BYTES
    };
    let dir = chunks_dir(&auth.cfg).join(&uid);
    let file_name = output_name(name, &ext);
    let out_path = auth.cfg.upload_dir.join(&file_name);

    let result = async {
        tokio::fs::create_dir_all(&auth.cfg.upload_dir)
            .await
            .map_err(|e| format!("创建上传目录失败: {e}"))?;
        let file = tokio::fs::File::create(&out_path)
            .await
            .map_err(|e| format!("创建目标文件失败: {e}"))?;
        let mut out = tokio::io::BufWriter::new(file);
        let mut written = 0u64;
        for i in 0..total {
            let part_path = dir.join(format!("{i:06}.part"));
            let mut part = tokio::fs::File::open(&part_path)
                .await
                .map_err(|_| format!("分片 {} 缺失，请重新上传", i + 1))?;
            written += tokio::io::copy(&mut part, &mut out)
                .await
                .map_err(|e| format!("写入文件失败: {e}"))?;
            if written > max_bytes {
                return Err(if is_video {
                    "视频不能超过 2 GB".to_string()
                } else {
                    "图片不能超过 12 MB".to_string()
                });
            }
        }
        out.flush()
            .await
            .map_err(|e| format!("刷新文件失败: {e}"))?;
        Ok::<(), String>(())
    }
    .await;

    match result {
        Ok(()) => {
            let _ = tokio::fs::remove_dir_all(&dir).await;
            Ok(format!("uploads/{file_name}"))
        }
        Err(e) => {
            // 合并失败（超限、缺片等）时目标文件与临时分片都不应保留。
            let _ = tokio::fs::remove_file(&out_path).await;
            let _ = tokio::fs::remove_dir_all(&dir).await;
            Err(e)
        }
    }
}
