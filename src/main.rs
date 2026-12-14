#![allow(non_snake_case)]

mod api;
mod components;
mod models;
mod pages;

#[cfg(feature = "server")]
mod auth;
#[cfg(feature = "server")]
mod config;
#[cfg(feature = "server")]
mod db;

use dioxus::prelude::*;
use pages::Route;

#[cfg(feature = "server")]
use config::Config;
#[cfg(feature = "server")]
use std::sync::Arc;

#[component]
fn App() -> Element {
    rsx! {
        Router::<Route> { }
    }
}

#[cfg(feature = "server")]
#[tokio::main]
async fn main() {
    // ---- 配置 ----
    let cfg = Arc::new(Config::from_env());

    // debug 构建下 Dioxus 的 base_path() 在运行时读 DIOXUS_ASSET_ROOT；
    // release 构建下该值在编译期固化（构建镜像时必须传入，见 Dockerfile 的 ARG BASE_PATH）。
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
    api::init_auth_state(auth);

    tracing_subscriber_init();
    tracing::info!("MediaHub 启动: {}  base_path={:?}", cfg.addr, cfg.base_path);

    let serve_cfg = dioxus_server::ServeConfig::new();

    // ---- 组装 Axum router ----
    // serve_dioxus_application 注册 server functions、静态资源与 SSR fallback。
    // 上传目录单独挂载：写入后立即可访问，且随数据卷持久化。
    tokio::fs::create_dir_all(&cfg.upload_dir)
        .await
        .expect("创建上传目录失败");
    let uploads = tower_http::services::ServeDir::new(cfg.upload_dir.clone());
    // 图片通过 server function 以 CBOR 上传，放宽默认 2 MB 请求体限制；
    // 单张大小仍在 upload_asset 中限制为 12 MB。
    let app_router: axum::Router = axum::Router::new()
        .nest_service("/uploads", uploads)
        .serve_dioxus_application(serve_cfg, App)
        .layer(axum::extract::DefaultBodyLimit::max(48 * 1024 * 1024));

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

#[cfg(feature = "server")]
fn tracing_subscriber_init() {
    // 已由 dioxus 服务器初始化日志；这里只在需要时补一行
}

#[cfg(not(feature = "server"))]
fn main() {
    #[cfg(all(target_arch = "wasm32", feature = "web"))]
    {
        // Dioxus 0.7 的 LaunchBuilder 在有 base_path 时会执行
        // set_server_url(format!("{}/{}", get_server_url(), base_path))：
        // get_server_url() 默认为空，结果是没有 scheme 的相对 URL，server function 首次调用
        // 就会因 RelativeUrlWithoutBase panic。
        // 这里绕过 LaunchBuilder，直接启动 web renderer；wasm 的 fetch 只使用 URL 的 path，
        // 因此占位 origin 即可满足 URL 解析，同时保留二级路径前缀。
        // 注意：用运行时 base path（从 meta 读），实现一次构建任意子路径部署。
        let base = pages::showcase::runtime_base_path();
        let base = base.trim_matches('/');
        if !base.is_empty() {
            let url: &'static str =
                Box::leak(format!("http://localhost/{base}").into_boxed_str());
            dioxus::fullstack::set_server_url(url);
        }

        // 关键：给 router 注入带 prefix 的 WebHistory。
        // Dioxus router 自身不感知 base path，会拿完整 pathname（如 /portfolio/admin）去匹配
        // 路由表（/、/admin...），子路径下必然匹配失败而跳到 404。
        // WebHistory 的 prefix 会在路由匹配前剥掉 /portfolio，并在导航时加回去。
        // 不这么做的话，SSR 正常但 hydration 后「突然跳 404」。
        let prefix = if base.is_empty() { None } else { Some(base.to_string()) };
        let history = std::rc::Rc::new(dioxus::web::WebHistory::new(prefix, true));
        let cfg = dioxus::web::Config::default().history(history);
        dioxus::web::launch::launch_cfg(App, cfg);
    }
    #[cfg(not(all(target_arch = "wasm32", feature = "web")))]
    dioxus::launch(App);
}
