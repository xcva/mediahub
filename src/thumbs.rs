//! 按需缩略图（服务端）。
//!
//! 首页卡片、后台列表和照片墙都请求 `/thumbs/<width>/<相对路径>`，由服务端
//! 生成并缓存 JPEG；原图只在需要时由浏览器单独请求。上传文件名带时间戳，
//! 内容不会原地变化；缓存键同时包含源文件 mtime 与大小，替换文件后自动失效。
//!
//! 支持本地 `uploads/...` 与 `assets/img/...`；GIF/AVIF/SVG 等格式直接回源，
//! 避免把动图压成静帧。生成失败也回源，不影响页面可用性。
use crate::config::Config;
use axum::{
    body::Body,
    extract::Path,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use image::{
    codecs::jpeg::JpegEncoder, imageops::FilterType, DynamicImage, ImageDecoder, ImageReader, Limits,
};
use sha2::{Digest, Sha256};
use std::path::{Path as FsPath, PathBuf};
use std::sync::OnceLock;

const ALLOWED_WIDTHS: &[u32] = &[320, 480, 640, 960, 1280, 1600];
const THUMB_QUALITY: u8 = 82;

#[derive(Clone)]
struct ThumbState {
    upload_dir: PathBuf,
    public_dir: PathBuf,
    cache_dir: PathBuf,
}

static STATE: OnceLock<ThumbState> = OnceLock::new();

/// 启动时初始化路径。缓存目录放在 uploads 同级，避免被静态文件服务暴露。
pub fn init(cfg: &Config) {
    let public_dir = std::env::var("DIOXUS_PUBLIC_PATH")
        .map(PathBuf::from)
        .ok()
        .filter(|p| p.join("assets").is_dir())
        .or_else(|| {
            ["public", "runtime/public", "target/dx/mediahub/release/web/public"]
                .iter()
                .map(PathBuf::from)
                .find(|p| p.join("assets").is_dir())
        })
        .unwrap_or_else(|| PathBuf::from("public"));
    let cache_dir = cfg
        .upload_dir
        .parent()
        .map(|p| p.join(".thumb_cache"))
        .unwrap_or_else(|| PathBuf::from(".thumb_cache"));
    let _ = std::fs::create_dir_all(&cache_dir);
    let _ = STATE.set(ThumbState {
        upload_dir: cfg.upload_dir.clone(),
        public_dir,
        cache_dir,
    });
}

pub fn router() -> Router {
    Router::new().route("/thumbs/{width}/{*path}", get(thumb))
}

/// 解析本地媒体路径（uploads/... 或 assets/img/...），供动态 favicon 使用。
pub(crate) fn source_for(rel: &str) -> Option<(PathBuf, String)> {
    let state = STATE.get()?;
    resolve_source(state, rel.trim_start_matches('/'))
}

/// 源文件内容版本：路径 + 大小 + mtime。文件被原地替换时版本也会变化。
pub(crate) fn version_for(rel: &str) -> Option<String> {
    let (source, _) = source_for(rel)?;
    let meta = std::fs::metadata(&source).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(rel.trim_start_matches('/').as_bytes());
    hasher.update(meta.len().to_le_bytes());
    hasher.update(modified.to_le_bytes());
    Some(format!("{:x}", hasher.finalize())[..16].to_string())
}

async fn thumb(
    Path((width, raw_path)): Path<(u32, String)>,
    headers: HeaderMap,
) -> Response {
    if !ALLOWED_WIDTHS.contains(&width) {
        return (StatusCode::BAD_REQUEST, "不支持的缩略图尺寸").into_response();
    }
    let Some(state) = STATE.get() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "缩略图服务未初始化").into_response();
    };
    let rel = raw_path.trim_start_matches('/');
    let Some((source, ext)) = resolve_source(state, rel) else {
        return (StatusCode::NOT_FOUND, "图片不存在").into_response();
    };
    if !matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp") {
        return serve_original(&source, &ext, &headers).await;
    }

    let Some(cache_key) = cache_key(&source, rel) else {
        return serve_original(&source, &ext, &headers).await;
    };
    let cache_path = state.cache_dir.join(width.to_string()).join(&cache_key);
    let etag = format!("\"thumb-{width}-{cache_key}\"");
    if let Some(value) = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) {
        if value.split(',').any(|v| v.trim() == etag) {
            return (
                StatusCode::NOT_MODIFIED,
                [(header::ETAG, etag.as_str())],
            )
                .into_response();
        }
    }

    if !cache_path.is_file() {
        let src = source.clone();
        let dst = cache_path.clone();
        let generated = tokio::task::spawn_blocking(move || generate_thumb(&src, &dst, width))
            .await
            .unwrap_or_else(|e| Err(format!("缩略图任务失败：{e}")));
        if let Err(e) = generated {
            tracing::warn!("生成缩略图失败 {}：{e}", source.display());
            return serve_original(&source, &ext, &headers).await;
        }
    }
    match tokio::fs::read(&cache_path).await {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, "image/jpeg"),
                (header::CACHE_CONTROL, "public, max-age=604800"),
                (header::ETAG, etag.as_str()),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => serve_original(&source, &ext, &headers).await,
    }
}

fn resolve_source(state: &ThumbState, rel: &str) -> Option<(PathBuf, String)> {
    let ext = FsPath::new(rel)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext.is_empty() || rel.split('/').any(|s| s.is_empty() || s == "." || s == "..") {
        return None;
    }
    if let Some(rest) = rel.strip_prefix("uploads/") {
        let p = state.upload_dir.join(rest);
        return p.is_file().then_some((p, ext));
    }
    if let Some(rest) = rel.strip_prefix("assets/img/") {
        let candidates = [
            state.public_dir.join("assets").join("img").join(rest),
            PathBuf::from("assets/img").join(rest),
        ];
        if let Some(p) = candidates.into_iter().find(|p| p.is_file()) {
            return Some((p, ext));
        }
    }
    None
}

/// 缓存键 = 相对路径 + 源文件大小 + mtime；源文件替换后自然换键。
fn cache_key(source: &FsPath, rel: &str) -> Option<String> {
    let meta = std::fs::metadata(source).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(rel.as_bytes());
    hasher.update(meta.len().to_le_bytes());
    hasher.update(modified.to_le_bytes());
    let digest = format!("{:x}", hasher.finalize());
    Some(format!("{}.jpg", &digest[..32]))
}

/// 在阻塞线程中解码并缩放，避免大图占用 async runtime。
fn generate_thumb(source: &FsPath, dest: &FsPath, width: u32) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建缓存目录失败：{e}"))?;
    }
    let mut reader = ImageReader::open(source)
        .map_err(|e| format!("打开源图失败：{e}"))?
        .with_guessed_format()
        .map_err(|e| format!("识别图片格式失败：{e}"))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(20_000);
    limits.max_image_height = Some(20_000);
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| format!("创建解码器失败：{e}"))?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| format!("解码图片失败：{e}"))?;
    img.apply_orientation(orientation);
    if img.width() > width {
        let height = ((img.height() as u64 * width as u64) / img.width().max(1) as u64).max(1) as u32;
        img = img.resize(width, height, FilterType::CatmullRom);
    }
    let rgb = flatten_white(&img);
    let tmp = dest.with_extension(format!(
        "tmp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    ));
    let file = std::fs::File::create(&tmp).map_err(|e| format!("创建缩略图失败：{e}"))?;
    let mut writer = std::io::BufWriter::new(file);
    JpegEncoder::new_with_quality(&mut writer, THUMB_QUALITY)
        .encode_image(&image::DynamicImage::ImageRgb8(rgb))
        .map_err(|e| format!("编码缩略图失败：{e}"))?;
    use std::io::Write;
    writer.flush().map_err(|e| format!("写入缩略图失败：{e}"))?;
    std::fs::rename(&tmp, dest).map_err(|e| format!("保存缩略图失败：{e}"))?;
    Ok(())
}

/// JPEG 不支持透明通道；PNG 透明区域统一铺白，而不是变黑。
/// JPEG 解码后本来就是 RGB8，直接复用即可，省掉一次整图 RGBA 转换。
fn flatten_white(img: &DynamicImage) -> image::RgbImage {
    if let DynamicImage::ImageRgb8(rgb) = img {
        return rgb.clone();
    }
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut rgb = image::RgbImage::new(w, h);
    for (x, y, px) in rgba.enumerate_pixels() {
        let a = px[3] as u32;
        if a == 255 {
            rgb.put_pixel(x, y, image::Rgb([px[0], px[1], px[2]]));
            continue;
        }
        let blend = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
        rgb.put_pixel(x, y, image::Rgb([blend(px[0]), blend(px[1]), blend(px[2])]));
    }
    rgb
}

async fn serve_original(path: &FsPath, ext: &str, headers: &HeaderMap) -> Response {
    let content_type = match ext {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        _ => "application/octet-stream",
    };
    if let Ok(meta) = tokio::fs::metadata(path).await {
        let etag = format!("\"orig-{}-{}\"", meta.len(), meta.modified().ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or_default());
        if let Some(value) = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) {
            if value.split(',').any(|v| v.trim() == etag) {
                return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag.as_str())]).into_response();
            }
        }
        if let Ok(bytes) = tokio::fs::read(path).await {
            return (
                [
                    (header::CONTENT_TYPE, content_type),
                    (header::CACHE_CONTROL, "public, max-age=604800"),
                    (header::ETAG, etag.as_str()),
                ],
                Body::from(bytes),
            )
                .into_response();
        }
    }
    (StatusCode::NOT_FOUND, "图片不存在").into_response()
}
