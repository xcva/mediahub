//! 公开作品集页：还原设计稿的横版画廊 + 详情弹窗。
use crate::api::{list_works, public_settings};
use crate::components::{icon, BadgeTone, Icon};
use crate::models::Work;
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
/// 结果缓存一次，避免每次 asset() 调用都查 DOM。
pub(crate) fn runtime_base_path() -> String {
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
    .clone()
}

/// 把浏览器标签图标同步为当前头像。SSR 下 eval 是空操作，客户端即时生效。
pub(crate) fn sync_favicon(avatar: &str) {
    let url = asset(avatar);
    let js = format!(
        "(()=>{{let u={:?};let l=document.getElementById('mh-favicon');\
         if(l){{l.href=u;}}else{{l=document.createElement('link');l.id='mh-favicon';\
         l.rel='icon';l.href=u;document.head.appendChild(l);}}}})()",
        url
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

#[component]
pub fn Showcase() -> Element {
    let works_future = use_server_future(|| list_works(true))?;
    let settings_future = use_server_future(|| public_settings())?;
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

    // 视频预览：降级 + 懒加载。
    //  - 卡片视频 data-lazy=1：src 放在 data-src，进入视口才加载并播放，离开视口暂停，
    //    首屏因此不会并发拉取/解码所有视频，显著减轻「上传多个视频后首页很慢」。
    //  - 弹窗视频无 data-lazy：用户主动打开，立即播放。
    //  - 解码失败一律隐藏 video、露出底层封面图，不显示浏览器错误图标。
    // 只注册一次（window.__mhVideoReady），SSR 下 eval 为空操作。
    use_effect(|| {
        dioxus::document::eval(
            "window.__mhVideoReady || (window.__mhVideoReady = 1, (function(){\
             var SEL='video[data-video-preview]';\
             function ok(v){ v.setAttribute('data-ready','1'); try{ v.play().catch(function(){}); }catch(e){} }\
             function bad(v){ v.removeAttribute('data-ready'); v.style.display='none'; }\
             function start(v){ if(v.__mhStarted) return; v.__mhStarted=1;\
               var s=v.getAttribute('data-src'); if(s && !v.getAttribute('src')) v.setAttribute('src', s); }\
             var io = window.IntersectionObserver ? new IntersectionObserver(function(es){\
               es.forEach(function(e){ var v=e.target;\
                 if(e.isIntersecting){ start(v); ok(v); }\
                 else { try{ v.pause(); }catch(err){} } });\
             }, {rootMargin:'200px'}) : null;\
             function bind(v){ if(v.__mhBound) return; v.__mhBound=1;\
               v.addEventListener('loadeddata', function(){ ok(v); });\
               v.addEventListener('canplay', function(){ ok(v); });\
               v.addEventListener('playing', function(){ ok(v); });\
               v.addEventListener('error', function(){ bad(v); });\
               if(v.getAttribute('data-lazy')==='1'){ if(io) io.observe(v); else start(v); }\
               else { start(v); if(v.error) bad(v); } }\
             function scan(root){ if(n_select(root)) bind(root);\
               (root.querySelectorAll?root.querySelectorAll(SEL):[]).forEach(bind); }\
             function n_select(r){ return r.matches&&r.matches(SEL); }\
             document.addEventListener('loadeddata', function(e){ if(e.target.matches&&e.target.matches(SEL)) ok(e.target); }, true);\
             document.addEventListener('error', function(e){ if(e.target.matches&&e.target.matches(SEL)) bad(e.target); }, true);\
             new MutationObserver(function(ms){ ms.forEach(function(m){ m.addedNodes.forEach(function(n){\
               if(n.nodeType!==1) return; if(n.matches&&n.matches(SEL)) bind(n); scan(n); }); }); })\
               .observe(document.body, {childList:true, subtree:true});\
             scan(document);\
             })());",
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

    // memo 化派生数据：服务端结果不变时避免每次交互（弹窗、轮播、切换）
    // 都重复 clone 整个作品列表与设置表。
    let works = use_memo(move || {
        works_future()
            .and_then(|r| r.as_ref().ok().cloned())
            .unwrap_or_default()
    });
    let cfg = use_memo(move || {
        settings_future()
            .and_then(|r| r.as_ref().ok().cloned())
            .unwrap_or_default()
    });

    // 每次渲染只从 memo 取一次快照，避免多处重复 clone。
    let cfg = cfg();
    let works = works();
    let columns = cfg.get("columns").cloned().unwrap_or_else(|| "4".into());
    let grid_cols = if columns == "3" { "lg:grid-cols-3" } else { "lg:grid-cols-4" };
    let show_videos = cfg.get("show_videos").map(|v| v != "0").unwrap_or(true);
    let show_photos = cfg.get("show_photos").map(|v| v != "0").unwrap_or(true);

    let display_name = cfg.get("display_name").cloned().unwrap_or_else(|| "YourName".into());
    let title = cfg.get("title").cloned().unwrap_or_else(|| "摄影 / 摄像师 · 10年以上经验".into());
    let phone = cfg.get("phone").cloned().unwrap_or_default();
    let wechat = cfg.get("wechat").cloned().unwrap_or_default();
    let email = cfg.get("email").cloned().unwrap_or_default();
    let avatar = cfg.get("avatar").cloned().unwrap_or_else(|| "assets/img/avatar.jpg".into());

    // 浏览器标签 favicon 跟随后台头像：SSR 使用模板里的默认头像，
    // 客户端拿到设置后即时改写 <link rel="icon">，无需刷新。
    // 直接读取 server future 信号，设置重新拉取后标签图标才会跟着变。
    let icon_settings = settings_future;
    use_effect(move || {
        let icon = icon_settings()
            .and_then(|r| r.as_ref().ok().cloned())
            .and_then(|cfg| cfg.get("avatar").cloned())
            .unwrap_or_else(|| "assets/img/avatar.jpg".to_string());
        sync_favicon(&icon);
    });

    let videos: Vec<Work> = works.iter().filter(|w| w.media_type == "video").cloned().collect();
    let photos: Vec<Work> = works.iter().filter(|w| w.media_type == "photo").cloned().collect();

    // 弹窗数据与图片切换下标必须在 rsx! 之外算好（RSX 条件分支内不能写 let）。
    let modal = selected().map(|w| {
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
                            img { src: asset(&avatar), alt: "职业形象照", class: "w-full h-full object-cover object-top scale-110 origin-top" }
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
                if show_videos && !videos.is_empty() {
                    Section {
                        id: "section-videos", index: "01 / MOTION", heading: "视频作品",
                        grid_cols: grid_cols,
                        tone: BadgeTone::Primary,
                        works: videos.clone(),
                        on_open: move |w: Work| {
                            photo_index.set(0);
                            lightbox.set(true); // 视频单媒体，直接放大
                            selected.set(Some(w));
                        },
                    }
                }
                if show_photos && !photos.is_empty() {
                    Section {
                        id: "section-photos", index: "02 / STILLS", heading: "平面摄影",
                        grid_cols: grid_cols,
                        tone: BadgeTone::Secondary,
                        works: photos.clone(),
                        on_open: move |w: Work| {
                            photo_index.set(0);
                            // 多图先展示缩略图墙，单图直接放大。
                            lightbox.set(w.gallery().len() <= 1);
                            selected.set(Some(w));
                        },
                    }
                }
                if works.is_empty() {
                    p { class: "text-center text-light-on-surface-variant py-section", "暂无作品，请先在后台添加。" }
                }
            }

            footer { class: "w-full border-t border-light-outline-variant/60 bg-light-surface-container-low/60",
                div { class: "w-full max-w-7xl mx-auto px-gutter-md sm:px-gutter-lg py-gutter-md flex flex-col sm:flex-row sm:items-center justify-between gap-gutter-sm",
                    p { class: "font-body text-body-md text-light-on-surface-variant", "{display_name} · 作品集" }
                    p { class: "font-label text-label-sm text-light-on-surface-variant tabular-nums break-words",
                        "手机：{phone} · 微信：{wechat} · 邮箱：{email}"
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
                    "data-preview-panel": "1",
                    onclick: move |e: Event<MouseData>| e.stop_propagation(),

                    // 放大视图时才提供全屏按钮
                    if lightbox() {
                        button {
                            r#type: "button",
                            class: "absolute left-gutter-xs sm:left-gutter-sm top-gutter-xs sm:top-gutter-sm z-10 inline-flex items-center justify-center gap-1 px-gutter-xs sm:px-gutter-sm py-0.5 sm:py-gutter-xs text-white/90 hover:text-white drop-shadow-md transition-colors duration-state-change font-label text-label-sm",
                            "aria-label": "全屏预览",
                            onclick: move |_| {
                                let _ = dioxus::document::eval(
                                    "(()=>{const el=document.querySelector('[data-preview-panel]'); \
                                     if(!el)return; \
                                     if(document.fullscreenElement){document.exitFullscreen();} \
                                     else if(el.requestFullscreen){el.requestFullscreen();}})()",
                                );
                            },
                            "全屏"
                        }
                    }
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
                                            src: asset(p), alt: "", "aria-hidden": "true",
                                            loading: "lazy", decoding: "async",
                                            class: "absolute inset-0 w-full h-full object-cover scale-110 blur-sm opacity-60 pointer-events-none",
                                        }
                                        img {
                                            src: asset(p), alt: "{w.title} {i+1}",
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
                        // 多图时提供「返回缩略图」按钮
                        if w.media_type == "photo" && total > 1 {
                            button {
                                r#type: "button",
                                class: "absolute left-gutter-xs sm:left-20 top-gutter-xs sm:top-gutter-sm z-10 inline-flex items-center justify-center gap-1 px-gutter-xs sm:px-gutter-sm py-0.5 sm:py-gutter-xs text-white/90 hover:text-white drop-shadow-md transition-colors duration-state-change font-label text-label-sm",
                                "aria-label": "返回缩略图",
                                onclick: move |_| lightbox.set(false),
                                "‹ 全部"
                            }
                        }
                        div { class: "relative w-full aspect-video flex items-center justify-center overflow-hidden", "data-photo-frame": "1",
                            if w.media_type == "video" {
                                video {
                                    "data-video-preview": "1",
                                    src: asset(if w.s3_key.is_empty() { &w.image } else { &w.s3_key }),
                                    poster: asset(&w.image),
                                    controls: true,
                                    autoplay: true,
                                    playsinline: true,
                                    preload: "metadata",
                                    class: "w-full h-full object-contain",
                                }
                            } else {
                                img { src: asset(&current), alt: "{w.title}", class: "w-full h-full object-contain" }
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
#[component]
fn Section(
    id: &'static str,
    index: &'static str,
    heading: &'static str,
    grid_cols: &'static str,
    tone: BadgeTone,
    works: Vec<Work>,
    on_open: EventHandler<Work>,
) -> Element {
    let mut offset = use_signal(|| 0usize);
    let mut slide_dir = use_signal(|| "next");
    let total = works.len();
    let max_offset = total.saturating_sub(4);
    let visible: Vec<Work> = works.into_iter().skip(offset()).take(4).collect();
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
            div { class: "flex items-baseline gap-gutter-sm pb-gutter-sm border-b border-light-outline-variant/60",
                span { class: index_class, "{index}" }
                h2 { class: "font-headline text-headline-md text-light-on-surface", "{heading}" }
            }
            div { class: "relative px-6 sm:px-10",
                div { class: "grid grid-cols-2 {grid_cols} gap-gutter-sm sm:gap-gutter-lg items-stretch", "data-carousel-grid": id,
                    for w in visible {
                    article {
                        class: "media-card group cursor-pointer flex flex-col gap-gutter-sm sm:gap-gutter-md",
                        onclick: move |_| on_open.call(w.clone()),
                        if w.media_type == "video" {
                            div { class: "relative aspect-video rounded-md bg-light-surface-container overflow-hidden shadow-sm group-hover:shadow-md transition-shadow duration-surface-enter",
                                // 封面图打底：视频一旦加载失败，JS 移除 <video> 后仍能正确显示预览。
                                img {
                                    src: asset(&w.image),
                                    alt: "{w.title}",
                                    loading: "lazy",
                                    decoding: "async",
                                    class: "absolute inset-0 w-full h-full object-cover mh-card-img group-hover:scale-105 transition-transform duration-surface-enter",
                                }
                                // 真实视频画面：懒加载（进入视口才加载 src 并播放，离开视口暂停），
                                // 首屏只加载可见卡片，避免多个视频并发拉取/解码拖慢页面。
                                video {
                                    "data-video-preview": "1",
                                    "data-lazy": "1",
                                    "data-src": asset(if w.s3_key.is_empty() { &w.image } else { &w.s3_key }),
                                    poster: asset(&w.image),
                                    muted: true,
                                    loop: true,
                                    playsinline: true,
                                    preload: "none",
                                    class: "absolute inset-0 w-full h-full object-cover mh-video-preview",
                                }
                                div { class: "absolute inset-0 bg-gradient-to-t from-light-on-background/45 via-transparent to-transparent pointer-events-none" }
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
                                img { src: asset(&w.image), alt: "{w.title}", loading: "lazy", decoding: "async", class: "mh-card-img w-full h-full object-cover group-hover:scale-105 transition-transform duration-surface-enter" }
                                if w.gallery().len() > 1 {
                                    span { class: "absolute bottom-gutter-xs right-gutter-xs px-gutter-xs py-0.5 rounded bg-light-on-background/65 backdrop-blur-sm text-light-surface-container-lowest font-label text-label-sm tabular-nums",
                                        "{w.gallery().len()} 张"
                                    }
                                }
                            }
                        }
                        h3 { class: "font-title text-label-lg sm:text-title-md text-light-on-surface group-hover:text-light-primary transition-colors duration-state-change", "{w.title}" }
                        p { class: "font-body text-label-sm sm:text-body-md text-light-on-surface-variant", "{w.specs} · {w.year}" }
                    }
                }
            }
            if offset() > 0 {
                button {
                    r#type: "button",
                    class: "absolute left-0 top-8 sm:top-1/3 -translate-y-1/2 z-10 w-8 sm:w-6 py-2 sm:py-0 text-center text-3xl sm:text-4xl leading-none select-none text-light-on-surface-variant hover:text-light-primary transition-colors duration-state-change",
                    "aria-label": "向左查看",
                    onclick: move |_| { slide_dir.set("prev"); offset.set(offset().saturating_sub(1)); },
                    "‹"
                }
            }
            if offset() < max_offset {
                button {
                    r#type: "button",
                    class: "absolute right-0 top-8 sm:top-1/3 -translate-y-1/2 z-10 w-8 sm:w-6 py-2 sm:py-0 text-center text-3xl sm:text-4xl leading-none select-none text-light-on-surface-variant hover:text-light-primary transition-colors duration-state-change",
                    "aria-label": "向右查看更多",
                    onclick: move |_| { slide_dir.set("next"); offset.set((offset() + 1).min(max_offset)); },
                    "›"
                }
            }
            }
        }
    }
}
