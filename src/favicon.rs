//! 动态 favicon：始终把浏览器标签图标指向后台当前头像。
//!
//! 模板里的 `<link rel="icon">` 固定写 `/favicon`，所以 SSR/首屏不用等
//! WASM 水合就能拿到正确头像；后台换头像后前端再带版本号改写 link，
//! 浏览器会重新请求，不会继续用旧图标。
use crate::api;
use crate::thumbs;
use axum::{
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Redirect, Response},
    routing::get,
    Router,
};

const DEFAULT_AVATAR: &str = "assets/img/avatar.jpg";

pub fn router() -> Router {
    Router::new()
        .route("/favicon", get(favicon))
        // 部分浏览器/旧客户端会无视 <link rel="icon">，直接请求根路径图标。
        .route("/favicon.ico", get(favicon))
}

async fn favicon() -> Response {
    let Some(state) = api::shared_state() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "服务未初始化").into_response();
    };
    let avatar = state
        .db
        .get_setting("avatar")
        .ok()
        .flatten()
        .unwrap_or_default();
    let target = target_for(&state.cfg.base_path, avatar.trim());
    let mut res = Redirect::temporary(&target).into_response();
    // 头像路径会变，不能让浏览器长期缓存这个跳转。
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

/// 把设置里的头像路径换成可直接访问的 URL：
/// - 本地可缩略图 → 320px JPEG，避免为了标签图标下载原图
/// - GIF/AVIF/SVG → 原图，保留动图或矢量格式
/// - 远程 URL → 原地址
fn target_for(base_path: &str, avatar: &str) -> String {
    let base = base_path.trim_end_matches('/');
    let default = default_target(base);
    if avatar.is_empty() {
        return default;
    }
    if avatar.starts_with("http://") || avatar.starts_with("https://") {
        return avatar.to_string();
    }
    let rel = avatar.trim_start_matches("./").trim_start_matches('/');
    if rel.is_empty()
        || rel
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..")
        || !rel
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '-' | '_'))
    {
        return default;
    }
    let Some((_, ext)) = thumbs::source_for(rel) else {
        return default;
    };
    if matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp") {
        format!("{base}/thumbs/320/{rel}")
    } else {
        format!("{base}/{rel}")
    }
}

fn default_target(base: &str) -> String {
    if thumbs::source_for(DEFAULT_AVATAR).is_some() {
        format!("{base}/thumbs/320/{DEFAULT_AVATAR}")
    } else {
        format!("{base}/{DEFAULT_AVATAR}")
    }
}
