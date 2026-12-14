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
mod upload_server;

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
    let uploads = tower_http::services::ServeDir::new(cfg.upload_dir.clone());
    // 上传接口使用原始二进制 body（不再走 server function 的 JSON 参数），
    // 路由自身的 body limit 是 32 MB；普通 server function 仍保留 300 MB 上限。
    let app_router = axum::Router::new()
        .serve_dioxus_application(serve_cfg, App)
        .merge(upload_server::router())
        .nest_service("/uploads", uploads)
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
