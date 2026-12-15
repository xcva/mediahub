//! 公开作品集页：还原设计稿的横版画廊 + 详情弹窗。
use crate::api::{list_works, public_settings};
use crate::components::{icon, BadgeTone, Icon};
use crate::models::{Shared, Work};
use dioxus::prelude::*;

/// 把原始 base path 规范化为 `/xxx` 或空串。
fn normalize(raw: &str) -> String {
    let s = raw.trim().trim_matches('/');
    if s.is_empty() { String::new() } else { format!("/{s}") }
}

/// 运行时读取 BASE_PATH（如 /portfolio，空串表示根路径）。
///
/// 关键：`dioxus::cli_config::base_path()` 在 release 下是编译期常量，无法运行时切换。
/// 这里改为运行时读取，实现「一次构建、任意子路径部署」：
///   - 浏览器（wasm）：读 index.html 的 <meta name="DIOXUS_ASSET_ROOT" content="/portfolio">，
///     该 meta 由容器 entrypoint 在启动时按 BASE_PATH 注入。
///   - 服务端（SSR）：读进程环境变量 BASE_PATH。
///
/// 结果缓存一次并返回静态引用，避免每次 asset()/thumb() 调用都克隆 base path。
pub(crate) fn runtime_base_path() -> &'static str {
    use std::sync::OnceLock;
    static BASE: OnceLock<String> = OnceLock::new();
    BASE.get_or_init(|| {
        #[cfg(all(target_arch = "wasm32", feature = "web"))]
        {
            normalize(&dioxus::cli_config::get_meta_contents("DIOXUS_ASSET_ROOT").unwrap_or_default())
        }
        #[cfg(not(all(target_arch = "wasm32", feature = "web")))]
        {
            normalize(&std::env::var("BASE_PATH").unwrap_or_default())
        }
    })
    .as_str()
}

/// 公开设置的会话级缓存：页面切换/重新拉取时先用上一次成功的值，
/// 避免联系方式（尤其邮箱）和头像在请求间隙短暂消失。
static PUBLIC_CFG_CACHE: GlobalSignal<Option<std::collections::HashMap<String, String>>> =
    GlobalSignal::new(|| None);

/// 把浏览器标签图标同步为当前头像。SSR 下 eval 是空操作，客户端即时生效。
/// `version` 来自服务端的头像内容版本，拼进查询串后浏览器会重新请求图标；
/// 首屏由模板里的 `/favicon` 直接返回当前头像，不依赖这段脚本。
pub(crate) fn sync_favicon(avatar: &str, version: &str) {
    let base = asset("favicon");
    let version = if version.trim().is_empty() { avatar } else { version };
    let js = format!(
        "(()=>{{let u={:?}+'?v='+encodeURIComponent({:?});\
         let l=document.getElementById('mh-favicon');\
         if(l){{if(l.getAttribute('href')===u)return;l.setAttribute('href',u);}}\
         else{{l=document.createElement('link');l.id='mh-favicon';\
         l.rel='icon';l.setAttribute('href',u);document.head.appendChild(l);}}}})()",
        base, version
    );
    let _ = dioxus::document::eval(&js);
}

/// 静态资源 URL：带运行时 BASE_PATH 前缀。
pub fn asset(path: &str) -> String {
    if path.starts_with("http://") || path.starts_with("https://") {
        return path.to_string();
    }
    let base = runtime_base_path();
    let base = base.trim_matches('/');
    let p = path.trim_start_matches('/');
    if base.is_empty() {
        format!("/{p}")
    } else {
        format!("/{base}/{p}")
    }
}

/// 是否能走服务端缩略图：仅本地 jpg/png/webp。GIF 保留动画，直接回源。
/// 入参需已去掉首尾空白、`./` 与前导 `/`。
fn thumbable(p: &str) -> bool {
    if !(p.starts_with("uploads/") || p.starts_with("assets/img/")) {
        return false;
    }
    let ext = p.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp")
}

/// 卡片/列表缩略图 URL；非本地图片或动图自动回退原地址。
pub fn thumb(path: &str, width: u32) -> String {
    let p = path.trim().trim_start_matches("./").trim_start_matches('/');
    if !thumbable(p) {
        return asset(path);
    }
    let base = runtime_base_path();
    let base = base.trim_matches('/');
    if base.is_empty() {
        format!("/thumbs/{width}/{p}")
    } else {
        format!("/{base}/thumbs/{width}/{p}")
    }
}

/// 响应式候选：480 / 960 / 1600 三档；浏览器按容器与 DPR 只下载合适的一档。
pub fn thumb_srcset(path: &str) -> String {
    let p = path.trim().trim_start_matches("./").trim_start_matches('/');
    if !thumbable(p) {
        return String::new();
    }
    // 一次拼接三档，避免连续调用三次 thumb() 带来的重复规范化与临时字符串。
    let base = runtime_base_path();
    let base = base.trim_matches('/');
    if base.is_empty() {
        format!("/thumbs/480/{p} 480w, /thumbs/960/{p} 960w, /thumbs/1600/{p} 1600w")
    } else {
        format!("/{base}/thumbs/480/{p} 480w, /{base}/thumbs/960/{p} 960w, /{base}/thumbs/1600/{p} 1600w")
    }
}

/// 首页作品视图：视频/照片列表与各自的系列分组（组内保存的是列表下标）。
#[derive(Clone, PartialEq)]
struct ShowcaseData {
    total: usize,
    videos: Shared<Vec<Work>>,
    photos: Shared<Vec<Work>>,
    video_series: Shared<Vec<(String, Vec<usize>)>>,
    photo_series: Shared<Vec<(String, Vec<usize>)>>,
}

#[component]
pub fn Showcase() -> Element {
    let works_future = use_server_future(|| list_works(true))?;
    let settings_future = use_server_future(public_settings)?;
    let mut selected = use_signal(|| None::<Work>);
    let mut photo_index = use_signal(|| 0usize);
    let mut photo_dir = use_signal(|| "next");
    // 预览两级：false = 缩略图墙（该作品所有图片），true = 放大观看单张。
    let mut lightbox = use_signal(|| false);

    // ESC 关闭弹窗：注册一次全局 keydown，按下 Escape 时点击弹窗关闭按钮。
    // 只在客户端生效（SSR 下 document::eval 是空操作）。
    use_effect(|| {
        dioxus::document::eval(
            "window.__mhEsc || (window.__mhEsc = 1, document.addEventListener('keydown', \
             function(e){ if(e.key==='Escape'){ var b=document.querySelector('[data-modal-close]'); \
             if(b) b.click(); } }));",
        );
    });

    // 照片组左右切换时重放滑动动画。
    use_effect(move || {
        let _ = photo_index();
        let cls = if photo_dir() == "prev" { "mh-slide-prev" } else { "mh-slide-next" };
        let js = format!(
            "requestAnimationFrame(()=>{{const el=document.querySelector('[data-photo-frame]'); \
             if(!el)return; el.classList.remove('mh-slide-next','mh-slide-prev'); \
             void el.offsetWidth; el.classList.add('{cls}');}})"
        );
        let _ = dioxus::document::eval(&js);
    });

    // 派生数据只随作品列表变化重算一次：视频/照片分组与系列索引共享同一份 Rc，
    // 交互（弹窗翻页、轮播、切换系列）时不再重复克隆整组作品。
    let data = use_memo(move || {
        let state = works_future.read();
        let works = state
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        let videos: Vec<Work> = works.iter().filter(|w| w.media_type == "video").cloned().collect();
        let photos: Vec<Work> = works.iter().filter(|w| w.media_type == "photo").cloned().collect();
        let video_series = group_by_series(&videos, "其他视频");
        let photo_series = group_by_series(&photos, "其他照片");
        ShowcaseData {
            total: works.len(),
            videos: Shared::new(videos),
            photos: Shared::new(photos),
            video_series: Shared::new(video_series),
            photo_series: Shared::new(photo_series),
        }
    });
    let live_cfg = use_memo(move || {
        let state = settings_future.read();
        state
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .cloned()
            .unwrap_or_default()
    });

    // 记住最后一次成功读取的设置。重新拉取或页面切换时 live_cfg 会短暂为空，
    // 此时继续用缓存渲染，邮箱/电话不会突然消失。
    use_effect(move || {
        let state = settings_future.read();
        if let Some(Ok(cfg)) = state.as_ref() {
            if cfg.is_empty() {
                return;
            }
            let same = PUBLIC_CFG_CACHE.read().as_ref() == Some(cfg);
            if !same {
                *PUBLIC_CFG_CACHE.write() = Some(cfg.clone());
            }
        }
    });

    // 回到这个标签页时重新拉取设置：后台改了邮箱/头像后，无需整页刷新。
    // 用 document::eval 监听 focus/visibilitychange，再触发 server future 重跑。
    #[allow(unused_mut, unused_variables)]
    let mut refresh_settings = settings_future;
    use_future(move || async move {
        #[cfg(all(target_arch = "wasm32", feature = "web"))]
        {
            let mut eval = dioxus::document::eval(
                r#"(async () => {
                    let last = 0;
                    window.__mhRefreshSettings = () => {
                        const now = Date.now();
                        if (now - last < 1200) return;
                        last = now;
                        try { dioxus.send('refresh'); } catch (_) {}
                    };
                    if (!window.__mhSettingsListeners) {
                        window.__mhSettingsListeners = true;
                        window.addEventListener('focus', () => {
                            if (window.__mhRefreshSettings) window.__mhRefreshSettings();
                        });
                        document.addEventListener('visibilitychange', () => {
                            if (document.visibilityState === 'visible' && window.__mhRefreshSettings) {
                                window.__mhRefreshSettings();
                            }
                        });
                    }
                    dioxus.send('ready');
                    while (true) { await dioxus.recv(); }
                })()"#,
            );
            if eval.recv::<String>().await.is_ok() {
                while eval.recv::<String>().await.is_ok() {
                    refresh_settings.restart();
                }
            }
        }
    });

    // 借读 memo 与设置缓存，不整表 clone：翻页/开关弹窗只重算视图，不重新分配数据。
    let data = data.read();
    let live_cfg = live_cfg.read();
    let cache_cfg = PUBLIC_CFG_CACHE.read();
    let cfg: Option<&std::collections::HashMap<String, String>> = if live_cfg.is_empty() {
        cache_cfg.as_ref()
    } else {
        Some(&*live_cfg)
    };
    let cfg_get = |key: &str| cfg.and_then(|m| m.get(key)).map(|s| s.as_str());
    let grid_cols = match cfg_get("columns").unwrap_or("4") {
        "2" => "lg:grid-cols-2",
        "3" => "lg:grid-cols-3",
        _ => "lg:grid-cols-4",
    };
    let show_videos = cfg_get("show_videos").map(|v| v != "0").unwrap_or(true);
    let show_photos = cfg_get("show_photos").map(|v| v != "0").unwrap_or(true);
    let minimal = cfg_get("minimal_cards").map(|v| v != "0").unwrap_or(true);

    let display_name = cfg_get("display_name").unwrap_or("YourName");
    let title = cfg_get("title").unwrap_or("摄影 / 摄像师 · 10年以上经验");
    let phone = cfg_get("phone").unwrap_or("");
    let wechat = cfg_get("wechat").unwrap_or("");
    let email = cfg_get("email").unwrap_or("");
    // 页脚只拼接非空项：留空的联系方式不再留下「邮箱：」这样的空标签。
    let mut contact_parts: Vec<String> = Vec::new();
    if !phone.trim().is_empty() {
        contact_parts.push(format!("手机：{}", phone.trim()));
    }
    if !wechat.trim().is_empty() {
        contact_parts.push(format!("微信：{}", wechat.trim()));
    }
    if !email.trim().is_empty() {
        contact_parts.push(format!("邮箱：{}", email.trim()));
    }
    let contact_line = contact_parts.join(" · ");
    let avatar = cfg_get("avatar").unwrap_or("assets/img/avatar.jpg");

    // 浏览器标签 favicon 跟随后台头像：模板里的 `/favicon` 负责首屏，
    // 客户端拿到设置后再带内容版本改写 <link rel="icon">，换头像立即生效。
    let icon_settings = settings_future;
    use_effect(move || {
        let state = icon_settings.read();
        let live = state
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .cloned();
        let cfg = live
            .or_else(|| PUBLIC_CFG_CACHE.read().clone())
            .unwrap_or_default();
        // 还没有任何设置时保留模板里的 `/favicon`，由服务端直接返回当前头像。
        if cfg.is_empty() {
            return;
        }
        let icon = cfg
            .get("avatar")
            .cloned()
            .unwrap_or_else(|| "assets/img/avatar.jpg".to_string());
        let version = cfg.get("avatar_version").cloned().unwrap_or_default();
        sync_favicon(&icon, &version);
    });

    // 弹窗数据与图片切换下标必须在 rsx! 之外算好（RSX 条件分支内不能写 let）。
    let selected_guard = selected.read();
    let modal = selected_guard.as_ref().map(|w| {
        let gallery = w.gallery();
        let total = gallery.len();
        let idx = if total == 0 { 0 } else { photo_index() % total };
        let current = gallery.get(idx).cloned().unwrap_or_else(|| w.image.clone());
        (w, gallery, total, idx, current)
    });

    // 浏览器标签显示作品集所有者名称，与后台「展示名称」同步。
    let page_title = format!("{} 的作品集", display_name);

    rsx! {
        document::Title { "{page_title}" }
        div { class: "min-h-screen w-full flex flex-col justify-between bg-light-surface text-light-on-surface font-body antialiased",
            // Header
            header { class: "w-full bg-light-surface/95 backdrop-blur-sm sm:bg-light-surface/90 sm:backdrop-blur-md border-b border-light-outline-variant/60 sticky top-0 z-30",
                div { class: "w-full max-w-7xl mx-auto px-gutter-md sm:px-gutter-lg min-h-16 py-gutter-sm sm:py-0 flex flex-wrap sm:flex-nowrap items-center justify-between gap-gutter-sm sm:gap-gutter-lg",
                    div { class: "flex items-center gap-gutter-sm sm:gap-gutter-md min-w-0",
                        div { class: "w-8 h-8 sm:w-9 sm:h-9 rounded-full overflow-hidden border border-light-outline-variant shrink-0 bg-light-surface-container",
                            img { src: thumb(avatar, 320), alt: "职业形象照", loading: "lazy", decoding: "async", class: "w-full h-full object-cover object-top scale-110 origin-top" }
                        }
                        div { class: "flex items-baseline gap-gutter-sm min-w-0",
                            h1 { class: "font-headline text-title-md sm:text-headline-md text-light-on-surface truncate", "{display_name} · 作品集" }
                            span { class: "hidden md:inline font-label text-label-sm text-light-on-surface-variant", "{title}" }
                        }
                    }
                    nav { class: "flex items-center gap-gutter-sm sm:gap-gutter-lg min-w-0 overflow-x-auto", "aria-label": "页面导航",
                        a { href: "#section-videos", class: "font-label text-label-sm text-light-on-surface-variant hover:text-light-primary transition-colors duration-state-change whitespace-nowrap", "01 · 视频" }
                        a { href: "#section-photos", class: "font-label text-label-sm text-light-on-surface-variant hover:text-light-primary transition-colors duration-state-change whitespace-nowrap", "02 · 摄影" }
                        a { href: asset("admin"), class: "font-label text-label-sm text-light-on-surface-variant hover:text-light-primary transition-colors duration-state-change whitespace-nowrap", "后台设置" }
                    }
                }
            }

            main { class: "w-full max-w-7xl mx-auto px-gutter-md sm:px-gutter-lg py-gutter-lg sm:py-gutter-xl flex-1 flex flex-col justify-center gap-section",
                if show_videos && !data.videos.is_empty() {
                    Section {
                        id: "section-videos", index: "01 / MOTION", heading: "视频作品",
                        grid_cols: grid_cols,
                        minimal: minimal,
                        tone: BadgeTone::Primary,
                        works: data.videos.clone(),
                        series: data.video_series.clone(),
                        on_open: {
                            let videos = data.videos.clone();
                            move |i: usize| {
                                if let Some(w) = videos.get(i) {
                                    photo_index.set(0);
                                    lightbox.set(true); // 视频单媒体，直接放大
                                    selected.set(Some(w.clone()));
                                }
                            }
                        },
                    }
                }
                if show_photos && !data.photos.is_empty() {
                    Section {
                        id: "section-photos", index: "02 / STILLS", heading: "平面摄影",
                        grid_cols: grid_cols,
                        minimal: minimal,
                        tone: BadgeTone::Secondary,
                        works: data.photos.clone(),
                        series: data.photo_series.clone(),
                        on_open: {
                            let photos = data.photos.clone();
                            move |i: usize| {
                                if let Some(w) = photos.get(i) {
                                    photo_index.set(0);
                                    // 多图先展示缩略图墙，单图直接放大。
                                    lightbox.set(w.gallery_count() <= 1);
                                    selected.set(Some(w.clone()));
                                }
                            }
                        },
                    }
                }
                if data.total == 0 {
                    p { class: "text-center text-light-on-surface-variant py-section", "暂无作品，请先在后台添加。" }
                }
            }

            footer { class: "w-full border-t border-light-outline-variant/60 bg-light-surface-container-low/60",
                div { class: "w-full max-w-7xl mx-auto px-gutter-md sm:px-gutter-lg py-gutter-md flex flex-col sm:flex-row sm:items-center justify-between gap-gutter-sm",
                    p { class: "font-body text-body-md text-light-on-surface-variant shrink-0", "{display_name} · 作品集" }
                    if !contact_line.is_empty() {
                        p { class: "min-w-0 font-label text-label-sm text-light-on-surface-variant tabular-nums break-all sm:text-right",
                            "{contact_line}"
                        }
                    }
                }
            }
        }

        // 详情弹窗：多图照片先看缩略图墙，点缩略图再放大；视频/单图直接放大。
        if let Some((w, gallery, total, idx, current)) = modal {
            div {
                class: "fixed inset-0 z-50 flex items-center justify-center p-gutter-sm sm:p-gutter-lg bg-black/30 backdrop-blur-sm sm:backdrop-blur-md",
                onclick: move |_| selected.set(None),
                div {
                    class: "relative w-full max-w-4xl max-h-[90vh] overflow-y-auto bg-transparent mh-modal-in",
                    onclick: move |e: Event<MouseData>| e.stop_propagation(),

                    // 关闭按钮（两种视图都有）；多图缩略图墙时关闭整个预览。
                    button {
                        r#type: "button",
                        class: "absolute right-gutter-xs sm:right-gutter-sm top-gutter-xs sm:top-gutter-sm z-10 inline-flex items-center justify-center w-9 h-9 text-white/90 hover:text-white drop-shadow-md transition-colors duration-state-change",
                        "aria-label": "关闭预览",
                        "data-modal-close": "1",
                        onclick: move |_| selected.set(None),
                        {icon(Icon::Close, "w-5 h-5")}
                    }

                    if !lightbox() && w.media_type == "photo" && total > 1 {
                        // ===== 缩略图墙：显示全部，点某张放大 =====
                        div { class: "bg-light-surface-container-lowest/95 rounded-lg p-gutter-md sm:p-gutter-lg",
                            h3 { class: "font-title text-title-md text-light-on-surface pb-gutter-sm border-b border-light-outline-variant", "{w.title}" }
                            p { class: "font-body text-label-sm text-light-on-surface-variant py-gutter-sm", "共 {total} 张 · 第一张为封面 · 点击缩略图放大观看" }
                            div { class: "grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 gap-gutter-sm py-gutter-sm",
                                for (i, p) in gallery.iter().enumerate() {
                                    button {
                                        r#type: "button",
                                        class: "group relative aspect-[4/3] rounded-md overflow-hidden border border-light-outline-variant bg-light-surface-container hover:border-light-primary transition-colors duration-state-change",
                                        onclick: move |_| { photo_index.set(i); lightbox.set(true); },
                                        // 背景用同一张图模糊铺满，主体完整显示不裁切，竖图也不留突兀白边。
                                        img {
                                            src: thumb(p, 480), srcset: thumb_srcset(p),
                                            sizes: "(min-width: 768px) 22vw, 45vw",
                                            alt: "", "aria-hidden": "true",
                                            loading: "lazy", decoding: "async",
                                            class: "absolute inset-0 w-full h-full object-cover scale-110 blur-sm opacity-60 pointer-events-none",
                                        }
                                        img {
                                            src: thumb(p, 480), srcset: thumb_srcset(p),
                                            sizes: "(min-width: 768px) 22vw, 45vw",
                                            alt: "{w.title} {i+1}",
                                            loading: "lazy", decoding: "async",
                                            class: "relative z-10 w-full h-full object-contain transition-transform duration-300 group-hover:scale-[1.02]",
                                        }
                                        div { class: "absolute inset-x-0 bottom-0 z-20 flex items-center justify-between gap-gutter-xs bg-gradient-to-t from-black/55 to-transparent px-gutter-xs pb-1 pt-gutter-md pointer-events-none",
                                            span { class: "font-label text-label-sm text-white/90 tabular-nums", "{i + 1} / {total}" }
                                            span { class: "font-label text-label-sm text-white/90 opacity-0 group-hover:opacity-100 transition-opacity duration-state-change", "放大" }
                                        }
                                        if i == 0 {
                                            span { class: "absolute left-1 top-1 z-20 px-1 rounded bg-light-primary text-light-on-primary font-label text-label-sm pointer-events-none", "封面" }
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        // ===== 放大视图 =====
                        div { class: "relative w-full aspect-video flex items-center justify-center overflow-hidden", "data-photo-frame": "1",
                            if w.media_type == "video" {
                                video {
                                    src: asset(w.video_src()),
                                    poster: thumb(&w.image, 960),
                                    controls: true,
                                    autoplay: true,
                                    playsinline: true,
                                    preload: "metadata",
                                    class: "w-full h-full object-contain",
                                }
                            } else {
                                img {
                                    src: thumb(&current, 960), srcset: thumb_srcset(&current),
                                    sizes: "90vw", alt: "{w.title}", decoding: "async",
                                    class: "w-full h-full object-contain",
                                }
                            }
                            if w.media_type == "photo" && total > 1 {
                                button {
                                    r#type: "button",
                                    class: "absolute left-gutter-xs sm:left-gutter-sm top-1/2 -translate-y-1/2 inline-flex items-center justify-center w-12 h-12 text-5xl leading-none select-none text-white/90 hover:text-white drop-shadow-md transition-colors duration-state-change",
                                    "aria-label": "上一张",
                                    onclick: move |_| { photo_dir.set("prev"); photo_index.set((photo_index() + total - 1) % total); },
                                    "‹"
                                }
                                button {
                                    r#type: "button",
                                    class: "absolute right-gutter-xs sm:right-gutter-sm top-1/2 -translate-y-1/2 inline-flex items-center justify-center w-12 h-12 text-5xl leading-none select-none text-white/90 hover:text-white drop-shadow-md transition-colors duration-state-change",
                                    "aria-label": "下一张",
                                    onclick: move |_| { photo_dir.set("next"); photo_index.set((photo_index() + 1) % total); },
                                    "›"
                                }
                                div { class: "absolute bottom-gutter-sm left-1/2 -translate-x-1/2 flex items-center gap-1.5",
                                    for i in 0..total {
                                        span { class: if i == idx { "w-2 h-2 rounded-full bg-light-primary" } else { "w-2 h-2 rounded-full bg-light-surface-container-lowest/60" } }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
/// 按系列给作品分组：空系列统一归到 `fallback`（如「其他视频」「其他照片」）并排在最后。
/// 组内只存 `works` 的下标，避免把整组作品再克隆一份。
fn group_by_series(works: &[Work], fallback: &str) -> Vec<(String, Vec<usize>)> {
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (i, w) in works.iter().enumerate() {
        let series = w.series.trim();
        let key = if series.is_empty() { fallback } else { series };
        if let Some(&g) = index.get(key) {
            groups[g].1.push(i);
        } else {
            index.insert(key.to_string(), groups.len());
            groups.push((key.to_string(), vec![i]));
        }
    }
    // 未分组固定排最后，其余系列保持作品排序中的首次出现顺序。
    groups.sort_by_key(|(name, _)| name == fallback);
    groups
}

#[component]
fn Section(
    id: &'static str,
    index: &'static str,
    heading: &'static str,
    grid_cols: &'static str,
    minimal: bool,
    tone: BadgeTone,
    works: Shared<Vec<Work>>,
    series: Shared<Vec<(String, Vec<usize>)>>,
    on_open: EventHandler<usize>,
) -> Element {
    let mut offset = use_signal(|| 0usize);
    let mut slide_dir = use_signal(|| "next");
    let mut active_series = use_signal(|| "全部".to_string());
    let has_series = series.len() > 1;
    let active_name = active_series.read();
    let all_selected = !has_series || active_name.as_str() == "全部";
    let group_indices: Option<&[usize]> = if all_selected {
        None
    } else {
        series
            .iter()
            .find(|(name, _)| name.as_str() == active_name.as_str())
            .map(|(_, idx)| idx.as_slice())
    };
    let total = group_indices.map_or(works.len(), |idx| idx.len());
    let max_offset = total.saturating_sub(4);
    // 切换系列后旧偏移可能越界；这里统一夹紧，避免出现空白网格。
    let offset_now = offset().min(max_offset);
    // 只借用可见的 4 个作品并提前算好元信息，不再克隆整组作品。
    let visible_base: Vec<(usize, &Work)> = match group_indices {
        Some(indices) => indices
            .iter()
            .skip(offset_now)
            .take(4)
            .filter_map(|&i| works.get(i).map(|w| (i, w)))
            .collect(),
        None => (offset_now..works.len().min(offset_now + 4))
            .filter_map(|i| works.get(i).map(|w| (i, w)))
            .collect(),
    };
    let visible: Vec<(usize, &Work, usize, String)> = visible_base
        .into_iter()
        .map(|(i, w)| (i, w, w.gallery_count(), if minimal { String::new() } else { w.meta_line() }))
        .collect();
    let tab_class = |on: bool| {
        if on {
            "px-gutter-sm py-0.5 rounded-full bg-light-primary text-light-on-primary font-label text-label-sm transition-colors duration-state-change"
        } else {
            "px-gutter-sm py-0.5 rounded-full border border-light-outline-variant text-light-on-surface-variant hover:text-light-primary font-label text-label-sm transition-colors duration-state-change"
        }
    };
    let index_class = if tone == BadgeTone::Primary {
        "font-label text-label-sm text-light-primary tabular-nums"
    } else {
        "font-label text-label-sm text-light-secondary tabular-nums"
    };

    // offset 每次变化后重放滑动动画；重复点击同一方向也会触发。
    use_effect(move || {
        let _ = offset();
        let cls = if slide_dir() == "prev" { "mh-slide-prev" } else { "mh-slide-next" };
        let js = format!(
            "requestAnimationFrame(()=>{{const el=document.querySelector('[data-carousel-grid=\"{id}\"]'); \
             if(!el)return; el.classList.remove('mh-slide-next','mh-slide-prev'); \
             void el.offsetWidth; el.classList.add('{cls}');}})"
        );
        let _ = dioxus::document::eval(&js);
    });

    rsx! {
        section { id: id, class: "mh-cv flex flex-col gap-gutter-md",
            div { class: "flex flex-col gap-gutter-sm pb-gutter-sm border-b border-light-outline-variant/60",
                div { class: "flex items-baseline gap-gutter-sm",
                    span { class: index_class, "{index}" }
                    h2 { class: "font-headline text-headline-md text-light-on-surface", "{heading}" }
                }
                if has_series {
                    div { class: "flex flex-wrap items-center gap-gutter-xs", role: "tablist", "aria-label": "作品系列",
                        button {
                            r#type: "button",
                            role: "tab",
                            "aria-selected": all_selected,
                            class: tab_class(all_selected),
                            onclick: move |_| { offset.set(0); active_series.set("全部".into()); },
                            "全部"
                            span { class: "ml-1 tabular-nums opacity-60", "{works.len()}" }
                        }
                        for (name, items) in series.iter() {
                            button {
                                r#type: "button",
                                role: "tab",
                                "aria-selected": active_name.as_str() == name.as_str(),
                                class: tab_class(active_name.as_str() == name.as_str()),
                                onclick: {
                                    let name = name.clone();
                                    move |_| { offset.set(0); active_series.set(name.clone()); }
                                },
                                "{name}"
                                span { class: "ml-1 tabular-nums opacity-60", "{items.len()}" }
                            }
                        }
                    }
                }
            }
            div { class: "relative px-6 sm:px-10",
                div { class: "grid grid-cols-2 {grid_cols} gap-gutter-sm sm:gap-gutter-lg items-stretch", "data-carousel-grid": id,
                    for (idx, w, gallery_count, meta) in visible {
                    article {
                        key: "{w.id}",
                        class: "media-card group cursor-pointer flex flex-col gap-gutter-sm sm:gap-gutter-md",
                        onclick: move |_| on_open.call(idx),
                        if w.media_type == "video" {
                            div { class: "relative aspect-video rounded-md bg-light-surface-container overflow-hidden shadow-sm group-hover:shadow-md transition-shadow duration-surface-enter",
                                // 卡片只显示封面，不加载也不播放视频；点击后才在预览弹窗里播放。
                                img {
                                    src: thumb(&w.image, 480),
                                    srcset: thumb_srcset(&w.image),
                                    sizes: "(min-width: 1024px) 25vw, (min-width: 640px) 50vw, 100vw",
                                    alt: "{w.title}",
                                    loading: "lazy",
                                    decoding: "async",
                                    class: "absolute inset-0 w-full h-full object-cover mh-card-img group-hover:scale-105 transition-transform duration-surface-enter",
                                }
                                div { class: "absolute inset-0 bg-gradient-to-t from-light-on-background/45 via-transparent to-transparent pointer-events-none" }
                                if !w.series.trim().is_empty() {
                                    span { class: "absolute left-gutter-xs top-gutter-xs z-10 px-gutter-xs py-0.5 rounded bg-light-on-background/65 backdrop-blur-sm text-light-surface-container-lowest font-label text-label-sm pointer-events-none",
                                        "{w.series}"
                                    }
                                }
                                div { class: "absolute inset-0 flex items-center justify-center",
                                    span { class: "w-11 h-11 rounded-full bg-light-on-background/45 backdrop-blur-sm border border-light-surface-container-lowest/40 text-light-surface-container-lowest inline-flex items-center justify-center group-hover:bg-light-primary group-hover:border-light-primary group-hover:scale-105 transition-all duration-state-change",
                                        {icon(Icon::Play, "w-6 h-6")}
                                    }
                                }
                                span { class: "absolute bottom-gutter-xs right-gutter-xs px-gutter-xs py-0.5 rounded bg-light-on-background/65 backdrop-blur-sm text-light-surface-container-lowest font-label text-label-sm tabular-nums",
                                    "{w.duration}"
                                }
                            }
                        } else {
                            div { class: "relative aspect-[16/10] rounded-md bg-light-surface-container overflow-hidden shadow-sm group-hover:shadow-md transition-shadow duration-surface-enter",
                                img {
                                    src: thumb(&w.image, 480),
                                    srcset: thumb_srcset(&w.image),
                                    sizes: "(min-width: 1024px) 25vw, (min-width: 640px) 50vw, 100vw",
                                    alt: "{w.title}",
                                    loading: "lazy", decoding: "async",
                                    class: "mh-card-img w-full h-full object-cover group-hover:scale-105 transition-transform duration-surface-enter",
                                }
                                if gallery_count > 1 {
                                    span { class: "absolute bottom-gutter-xs right-gutter-xs px-gutter-xs py-0.5 rounded bg-light-on-background/65 backdrop-blur-sm text-light-surface-container-lowest font-label text-label-sm tabular-nums",
                                        "{gallery_count} 张"
                                    }
                                }
                                if !w.series.trim().is_empty() {
                                    span { class: "absolute left-gutter-xs top-gutter-xs z-10 px-gutter-xs py-0.5 rounded bg-light-on-background/65 backdrop-blur-sm text-light-surface-container-lowest font-label text-label-sm pointer-events-none",
                                        "{w.series}"
                                    }
                                }
                            }
                        }
                        h3 { class: "font-title text-label-lg sm:text-title-md text-light-on-surface group-hover:text-light-primary transition-colors duration-state-change", "{w.title}" }
                        if !meta.is_empty() {
                            p { class: "font-body text-label-sm sm:text-body-md text-light-on-surface-variant", "{meta}" }
                        }
                    }
                }
            }
            if offset_now > 0 {
                button {
                    r#type: "button",
                    class: "absolute left-0 top-8 sm:top-1/3 -translate-y-1/2 z-10 w-8 sm:w-6 py-2 sm:py-0 text-center text-3xl sm:text-4xl leading-none select-none text-light-on-surface-variant hover:text-light-primary transition-colors duration-state-change",
                    "aria-label": "向左查看",
                    onclick: move |_| { slide_dir.set("prev"); offset.set(offset_now.saturating_sub(1)); },
                    "‹"
                }
            }
            if offset_now < max_offset {
                button {
                    r#type: "button",
                    class: "absolute right-0 top-8 sm:top-1/3 -translate-y-1/2 z-10 w-8 sm:w-6 py-2 sm:py-0 text-center text-3xl sm:text-4xl leading-none select-none text-light-on-surface-variant hover:text-light-primary transition-colors duration-state-change",
                    "aria-label": "向右查看更多",
                    onclick: move |_| { slide_dir.set("next"); offset.set((offset_now + 1).min(max_offset)); },
                    "›"
                }
            }
            }
        }
    }
}
