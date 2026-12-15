#![allow(non_snake_case)]

mod api;
mod components;
mod models;
mod pages;
mod upload;

#[cfg(feature = "server")]
mod auth;
#[cfg(feature = "server")]
mod config;
#[cfg(feature = "server")]
mod db;
#[cfg(feature = "server")]
mod favicon;
#[cfg(feature = "server")]
mod storage;
#[cfg(feature = "server")]
mod thumbs;
#[cfg(feature = "server")]
mod upload_server;
#[cfg(feature = "server")]
mod video;

use dioxus::prelude::*;
use pages::Route;

#[cfg(feature = "server")]
use config::Config;
#[cfg(feature = "server")]
use std::sync::Arc;

#[component]
fn App() -> Element {
    // 子路径部署：wasm 端用带运行时 prefix 的 fullstack history 覆盖默认值，
    // 让 router 匹配前剥掉 /portfolio，避免子路径下 404。
    //
    // 关键点：SSR 端必须在同一位置调用同一个 use_hook，并且两端都要
    // provide_fullstack_history_context —— 它同时决定 hook 槽位和 hydration
    // 序列化 entry 的顺序。少一个会导致 use_effect 不执行或 server future
    // 永不 resolve，表现就是 admin 卡在「正在验证登录状态」。
    use_hook(|| {
        #[cfg(all(target_arch = "wasm32", feature = "web"))]
        {
            let base = crate::pages::showcase::runtime_base_path();
            let base = base.trim_matches('/').to_string();
            if !base.is_empty() {
                let history = dioxus::web::WebHistory::new(Some(base), true);
                dioxus::fullstack::history::provide_fullstack_history_context(history);
            }
        }
        // 服务端必须按同样顺序创建序列化 entry，否则客户端多出的 entry 会让
        // hydration 数据整体错位：use_server_future 永不 resolve，use_effect 不执行。
        #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
        {
            let base = crate::pages::showcase::runtime_base_path();
            let base = base.trim_matches('/').to_string();
            if !base.is_empty() {
                let current = dioxus::history::history().current_route();
                let history = dioxus::history::MemoryHistory::with_initial_path(&current)
                    .with_prefix(format!("/{base}"));
                dioxus::fullstack::history::provide_fullstack_history_context(history);
            }
        }
    });

    rsx! {
        Router::<Route> { }
    }
}

#[cfg(feature = "server")]
#[tokio::main]
async fn main() {
    // ---- 配置 ----
    let cfg = Arc::new(Config::from_env());

    // dioxus-server 的 SSR 用 base_path() 剥离路由前缀并序列化初始路由；
    // 这里在启动时按运行时配置设置，无需在镜像构建期固定路径。
    if !cfg.base_path.is_empty() {
        std::env::set_var("DIOXUS_ASSET_ROOT", &cfg.base_path);
    }

    // ---- 数据层 ----
    let db = Arc::new(
        db::Database::open(&cfg.db_path).expect("打开数据库失败"),
    );
    db::seed_if_empty(&db).expect("初始化示例数据失败");

    // ---- 鉴权状态 ----
    let auth = auth::AuthState::new(db.clone(), cfg.clone());

    // 注入进程级共享状态（server functions 从全局读取）
    api::init_auth_state(auth.clone());

    tracing_subscriber_init();
    tracing::info!("MediaHub 启动: {}  base_path={:?}", cfg.addr, cfg.base_path);

    let serve_cfg = dioxus_server::ServeConfig::new();

    // ---- 组装 Axum router ----
    // serve_dioxus_application 注册 server functions、静态资源与 SSR fallback。
    // 上传目录单独挂载：写入后立即可访问，且随数据卷持久化。
    tokio::fs::create_dir_all(&cfg.upload_dir)
        .await
        .expect("创建上传目录失败");
    // 单进程部署：启动时清理上次异常退出留下的分片，避免占满磁盘。
    upload_server::cleanup_stale_chunks(&cfg).await;
    thumbs::init(&cfg);
    // 后台视频优化队列：没有 ffmpeg 时静默跳过，后台面板会明确提示。
    video::spawn_worker(db.clone(), cfg.clone());
    // 上传文件使用带时间戳的唯一文件名，内容不会原地变化，可以放心长缓存。
    // 配合 ServeDir 的 Range 支持，视频二次播放/拖动进度条不再重复下载整段。
    let uploads = tower_http::services::ServeDir::new(cfg.upload_dir.clone());
    // 上传接口使用原始二进制 body（不再走 server function 的 JSON 参数），
    // 路由自身的 body limit 是 32 MB；普通 server function 仍保留 300 MB 上限。
    let app_router = axum::Router::new()
        .serve_dioxus_application(serve_cfg, App)
        .merge(upload_server::router())
        .merge(thumbs::router())
        .merge(favicon::router())
        .nest_service("/uploads", uploads)
        .layer(axum::middleware::from_fn(cache_headers))
        // 只压缩文本/JS/WASM；图片、视频本身已压缩，跳过避免白耗 CPU。
        .layer(
            tower_http::compression::CompressionLayer::new()
                .quality(tower_http::compression::CompressionLevel::Fastest)
                .compress_when(compression_predicate()),
        )
        .layer(axum::middleware::from_fn(security_headers))
        .layer(axum::extract::DefaultBodyLimit::max(300 * 1024 * 1024));

    // 子路径：把整个应用（含 API / 静态资源 / SSR）nest 到 BASE_PATH 下，
    // 与 DIOXUS_ASSET_ROOT 保持一致。同时兼顾带/不带尾斜杠两种访问。
    let router = if cfg.base_path.is_empty() {
        app_router
    } else {
        let bp = cfg.base_path.clone();
        let nest_path = format!("{bp}/"); // axum nest 需带尾斜杠才能匹配 /portfolio/
        let redirect_to = nest_path.clone();
        axum::Router::new()
            .nest(&nest_path, app_router)
            .route(
                &bp,
                axum::routing::get(move || {
                    let target: &'static str = Box::leak(redirect_to.clone().into_boxed_str());
                    async move { axum::response::Redirect::temporary(target) }
                }),
            )
    };

    // ConnectInfo 让 server function 能读到真实 socket IP（X-Forwarded-For 优先）
    let router = router.into_make_service_with_connect_info::<std::net::SocketAddr>();

    let listener = tokio::net::TcpListener::bind(&cfg.addr)
        .await
        .expect("监听地址失败");
    axum::serve(listener, router).await.expect("服务异常退出");
}

/// 静态资源缓存策略：内容哈希过的 Dioxus bundle 可以永久缓存；
/// 固定文件名的 CSS 必须回源验证，避免部署后样式不更新；
/// 图片/字体/上传文件使用中长期缓存；HTML 与 API 永不缓存，保证后台设置即时生效。
#[cfg(feature = "server")]
async fn cache_headers(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let path = req.uri().path().to_string();
    let mut res = next.run(req).await;
    let is_html = res
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.starts_with("text/html"))
        .unwrap_or(false);
    let value = if path.contains("/api/") || path.ends_with("/api") {
        Some("no-store")
    } else if path.contains("/thumbs/") {
        // 缩略图 URL 不带内容版本，交给 thumbs 路由的 ETag + 7 天缓存，
        // 不能套用 /uploads 的一年 immutable，否则换图后长期不刷新。
        Some("public, max-age=604800")
    } else if path.contains("/uploads/") {
        // 上传文件名带时间戳，内容不会原地变化；Range 请求也走同一缓存策略。
        Some("public, max-age=31536000, immutable")
    } else if is_hashed_asset(&path) {
        Some("public, max-age=31536000, immutable")
    } else if path.ends_with("/assets/app.css")
        || path.ends_with("/assets/fonts.css")
        || path.ends_with(".css")
    {
        // 文件名固定，每次回源验证；未修改时 ServeDir 返回 304，几乎无开销。
        Some("no-cache")
    } else if path.contains("/assets/fonts/") {
        Some("public, max-age=604800")
    } else if path.contains("/assets/img/") {
        Some("public, max-age=86400")
    } else if is_html {
        // 作品和联系方式随时会在后台修改，HTML 不缓存。
        Some("no-store")
    } else if path.ends_with(".js") || path.ends_with(".wasm") {
        Some("no-cache")
    } else {
        None
    };
    if let Some(value) = value {
        res.headers_mut().insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static(value),
        );
    }
    res
}

/// 压缩白名单：文本、JS、WASM、JSON、SVG；图片/视频/音频/压缩包直接跳过。
#[cfg(feature = "server")]
fn compression_predicate() -> impl tower_http::compression::predicate::Predicate {
    use tower_http::compression::predicate::{NotForContentType, Predicate, SizeAbove};
    SizeAbove::new(512)
        .and(NotForContentType::GRPC)
        .and(NotForContentType::IMAGES)
        .and(NotForContentType::SSE)
        .and(NotForContentType::const_new("video/"))
        .and(NotForContentType::const_new("audio/"))
        .and(NotForContentType::const_new("application/zip"))
        .and(NotForContentType::const_new("application/gzip"))
        .and(NotForContentType::const_new("application/octet-stream"))
}

/// 统一安全响应头。CSP 允许 Dioxus hydration 的内联脚本与 WASM 编译，
/// 但限制资源来源；iframe 只允许同源嵌入（相册预览/管理页均不跨域）。
#[cfg(feature = "server")]
async fn security_headers(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::http::header;
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        axum::http::HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        axum::http::HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    h.insert(
        header::X_FRAME_OPTIONS,
        axum::http::HeaderValue::from_static("SAMEORIGIN"),
    );
    h.insert(
        header::HeaderName::from_static("permissions-policy"),
        axum::http::HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
    );
    h.insert(
        header::HeaderName::from_static("cross-origin-opener-policy"),
        axum::http::HeaderValue::from_static("same-origin"),
    );
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        axum::http::HeaderValue::from_static(
            "default-src 'self'; \
             script-src 'self' 'unsafe-inline' 'unsafe-eval' 'wasm-unsafe-eval'; \
             style-src 'self' 'unsafe-inline'; \
             img-src 'self' data: blob: https:; \
             media-src 'self' blob: https:; \
             font-src 'self'; \
             connect-src 'self'; \
             object-src 'none'; \
             base-uri 'self'; \
             form-action 'self'; \
             frame-ancestors 'self'",
        ),
    );
    res
}

/// Dioxus 的 JS/WASM 文件名带 `-dxh<内容哈希>`，部署后内容变化会换文件名。
#[cfg(feature = "server")]
fn is_hashed_asset(path: &str) -> bool {
    path.contains("/assets/")
        && path.contains("-dxh")
        && (path.ends_with(".js") || path.ends_with(".wasm"))
}

#[cfg(feature = "server")]
fn tracing_subscriber_init() {
    // 已由 dioxus 服务器初始化日志；这里只在需要时补一行
}

#[cfg(not(feature = "server"))]
fn main() {
    #[cfg(all(target_arch = "wasm32", feature = "web"))]
    {
        // 绕过 LaunchBuilder 直接启动 web renderer：它会在有 base_path 时拼出
        // 没有 scheme 的 server URL，导致 server function 首次调用 panic。
        // 这里用运行时 base path（从 meta 读）给 server function 路径加前缀，
        // 一次构建即可部署到任意子路径。wasm 的 fetch 只取 URL 的 path，
        // 因此占位 origin 不会影响实际同域请求。
        let base = pages::showcase::runtime_base_path();
        let base = base.trim_matches('/');
        if !base.is_empty() {
            let url: &'static str =
                Box::leak(format!("http://localhost/{base}").into_boxed_str());
            dioxus::fullstack::set_server_url(url);
        }

        dioxus::web::launch::launch_cfg(App, dioxus::web::Config::default());
    }
    #[cfg(not(all(target_arch = "wasm32", feature = "web")))]
    dioxus::launch(App);
}
