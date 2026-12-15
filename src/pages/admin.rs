//! 后台管理页：作品管理 / 基础信息 / 展示设置 / S3 配置。
//! 数据全部落 SQLite，修改实时反映到公开页。
use crate::api::{
    bulk_clear_series, bulk_create_works, bulk_delete_works, bulk_set_featured, bulk_set_series,
    check_auth, cleanup_orphan_uploads, cleanup_upload_chunks, delete_work,
    get_settings, list_works, logout, move_work, rename_series, retry_failed_transcodes,
    save_settings, scan_orphan_uploads, set_work_featured, storage_status, transcode_status,
    update_work, upload_asset,
};
use crate::components::{icon, BadgeLabel, BadgeTone, Icon};
use crate::models::{Shared, Work};
use crate::upload::{self, fmt_bytes, fmt_eta, fmt_speed, UploadConfig, UploadHandle, UploadStatus};
use dioxus::html::HasFileData;
use dioxus::prelude::*;
use std::collections::{HashMap, HashSet};

use crate::pages::Route;

fn parse_paths(raw: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    raw.lines()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        // 同一张图重复出现只会让联系表与封面计算混乱，按首次出现保留。
        .filter(|s| seen.insert(s.clone()))
        .collect()
}

fn join_paths(paths: &[String]) -> String {
    paths.join("\n")
}

/// 系列筛选的特殊值：未分组作品（首页归到「其他视频 / 其他照片」）。
const UNGROUPED_SERIES: &str = "__ungrouped__";
/// 素材库每页条目数。
const PAGE_SIZE: usize = 24;

/// 编辑抽屉的字段级校验结果；每项对应一处行内提示。
#[derive(Default, Clone, PartialEq)]
struct EditValidation {
    title: Option<String>,
    series: Option<String>,
    cover: Option<String>,
}

impl EditValidation {
    fn has_errors(&self) -> bool {
        self.title.is_some() || self.series.is_some() || self.cover.is_some()
    }
}

fn validate_edit_fields(title: &str, series: &str, cover: &str) -> EditValidation {
    let mut v = EditValidation::default();
    if title.trim().is_empty() {
        v.title = Some("请填写作品名称".into());
    }
    let series = series.trim();
    if series.chars().count() > 40 {
        v.series = Some("系列名不能超过 40 个字".into());
    }
    let cover = cover.trim();
    let looks_like_path = cover.starts_with("assets/")
        || cover.starts_with("uploads/")
        || cover.starts_with('/')
        || cover.starts_with("http://")
        || cover.starts_with("https://");
    if cover.is_empty() {
        v.cover = Some("请上传封面图片或填写封面路径".into());
    } else if !looks_like_path {
        v.cover = Some("封面路径应为 assets/、uploads/ 或 http(s):// 开头".into());
    }
    v
}

fn short_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

#[derive(Clone, Copy, PartialEq)]
enum Panel { Works, Profile, Display, Storage }

/// 存储设置的表单快照：用当前值与上次保存值比较，统一判断是否有未保存修改。
#[derive(Clone, PartialEq)]
struct StorageForm {
    endpoint: String,
    bucket: String,
    access_key: String,
    secret_key: String,
    cdn: String,
    photo_prefix: String,
    video_prefix: String,
    chunk_mb: u64,
    parallel: usize,
    video_transcode: bool,
}

impl StorageForm {
    fn from_cfg(cfg: &HashMap<String, String>) -> Self {
        Self {
            endpoint: cfg.get("s3_endpoint").cloned().unwrap_or_default(),
            bucket: cfg.get("s3_bucket").cloned().unwrap_or_default(),
            access_key: cfg.get("s3_access_key").cloned().unwrap_or_default(),
            secret_key: cfg.get("s3_secret_key").cloned().unwrap_or_default(),
            cdn: cfg.get("s3_cdn_domain").cloned().unwrap_or_default(),
            photo_prefix: cfg.get("s3_photo_prefix").cloned().unwrap_or_default(),
            video_prefix: cfg.get("s3_video_prefix").cloned().unwrap_or_default(),
            chunk_mb: cfg
                .get("upload_chunk_mb")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(upload::DEFAULT_CHUNK_MB),
            parallel: cfg
                .get("upload_parallel")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(upload::DEFAULT_PARALLEL),
            video_transcode: cfg.get("video_transcode").map(|v| v != "0").unwrap_or(true),
        }
    }
}

#[component]
pub fn AdminPage() -> Element {
    let nav = navigator();
    let mut authed = use_signal(|| None::<bool>);
    let mut panel = use_signal(|| Panel::Works);
    let mut filter = use_signal(|| "all".to_string());
    let mut search = use_signal(String::new);
    let mut show_add = use_signal(|| false);
    let mut editing = use_signal(|| None::<Shared<Work>>);
    let mut toast = use_signal(|| None::<String>);
    // 未保存状态提升到页面级：切换面板、关闭浏览器前统一拦截。
    let mut panel_dirty = use_signal(|| false);
    let mut add_dirty = use_signal(|| false);
    let mut editing_dirty = use_signal(|| false);
    let mut pending_panel = use_signal(|| None::<Panel>);
    let mut works = use_server_future(|| list_works(false))?;
    let mut settings = use_server_future(get_settings)?;

    // 统一键盘操作：ESC 关闭最上层浮层，Tab 在编辑抽屉内循环。
    // 各弹层把自己的「关闭 / 取消」按钮标记为 data-mh-esc-close。
    use_effect(move || {
        let _ = dioxus::document::eval(
            r#"(() => {
                if (window.__mhAdminKeys) return;
                window.__mhAdminKeys = 1;
                document.addEventListener('keydown', e => {
                    if (e.key === 'Escape') {
                        const nodes = document.querySelectorAll('[data-mh-esc-close]');
                        if (nodes.length) nodes[nodes.length - 1].click();
                        return;
                    }
                    if (e.key !== 'Tab') return;
                    const drawer = document.querySelector('[data-mh-drawer]');
                    if (!drawer) return;
                    const items = Array.from(drawer.querySelectorAll(
                        'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'
                    )).filter(el => el.offsetParent !== null);
                    if (!items.length) return;
                    const first = items[0], last = items[items.length - 1];
                    if (!drawer.contains(document.activeElement)) {
                        e.preventDefault(); first.focus();
                    } else if (e.shiftKey && document.activeElement === first) {
                        e.preventDefault(); last.focus();
                    } else if (!e.shiftKey && document.activeElement === last) {
                        e.preventDefault(); first.focus();
                    }
                });
            })()"#,
        );
    });

    // 作品与设置只在服务端数据变化时克隆一次；交互（搜索、选择、弹窗）直接复用
    // Shared 指针，避免每次渲染都整表克隆并逐字段比较 props。
    let all_works = use_memo(move || {
        let state = works.read();
        Shared::new(
            state
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .cloned()
                .unwrap_or_default(),
        )
    });
    let filtered_works = use_memo(move || {
        let state = works.read();
        let active_filter = filter.read();
        let query = search.read().trim().to_lowercase();
        let list: Vec<Work> = state
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map(|all| {
                all.iter()
                    .filter(|w| {
                        let by_type = match active_filter.as_str() {
                            "video" => w.media_type == "video",
                            "photo" => w.media_type == "photo",
                            "featured" => w.featured,
                            _ => true,
                        };
                        let by_query = query.is_empty()
                            || w.title.to_lowercase().contains(&query)
                            || w.full_title.to_lowercase().contains(&query)
                            || w.desc.to_lowercase().contains(&query);
                        by_type && by_query
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        Shared::new(list)
    });
    let settings_cfg = use_memo(move || {
        let state = settings.read();
        Shared::new(
            state
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .cloned()
                .unwrap_or_default(),
        )
    });

    // 设置表单不能在读取完成前用空值初始化：否则用户只改一项就保存，
    // 会把还没加载出来的邮箱/电话/头像写成空字符串。
    let mut settings_loaded = use_signal(|| false);
    use_effect(move || {
        if matches!(&*settings.read(), Some(Ok(_))) {
            settings_loaded.set(true);
        }
    });

    use_effect(move || {
        spawn(async move {
            match check_auth().await {
                Ok(true) => authed.set(Some(true)),
                _ => {
                    authed.set(Some(false));
                    nav.push(Route::Login {});
                }
            }
        });
    });

    if authed() != Some(true) {
        return rsx! {
            document::Title { "作品集" }
            div { class: "min-h-screen flex items-center justify-center bg-light-surface text-light-on-surface-variant font-body",
                "正在验证登录状态…"
            }
        };
    }

    let works_state = works.read();
    let loading = works_state.is_none();
    let load_error = works_state
        .as_ref()
        .and_then(|r| r.as_ref().err().map(|e| e.to_string()));
    let all = all_works.read();
    let filtered = filtered_works.read();
    let cfg = settings_cfg.read();
    let settings_error = settings
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().err().map(|e| e.to_string()));
    let active_filter = filter.read().clone();
    let search_text = search.read().clone();
    let video_count = all.iter().filter(|w| w.media_type == "video").count();
    let photo_count = all.iter().filter(|w| w.media_type == "photo").count();
    let featured_count = all.iter().filter(|w| w.featured).count();
    // 上传弹窗与批量工具条共用同一份系列列表，避免用户手打出重复系列。
    let upload_series_options = series_counts(&all);
    let avatar = cfg.get("avatar").cloned().unwrap_or_else(|| "assets/img/avatar.jpg".into());
    // 后台保存头像后 settings 会重新拉取；这里读取信号本身，图标即时同步。
    let icon_settings = settings;
    use_effect(move || {
        let state = icon_settings.read();
        let cfg = state
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .cloned()
            .unwrap_or_default();
        // 设置还没加载时保留模板里的 `/favicon`，不要先跳一次默认头像。
        if cfg.is_empty() {
            return;
        }
        let icon = cfg
            .get("avatar")
            .cloned()
            .unwrap_or_else(|| "assets/img/avatar.jpg".to_string());
        let version = cfg.get("avatar_version").cloned().unwrap_or_default();
        crate::pages::showcase::sync_favicon(&icon, &version);
    });
    let owner = cfg.get("display_name").map(String::as_str).unwrap_or("YourName");
    let page_title = format!("{} 的作品集", owner);
    // 上传参数来自后台「存储与上传」，所有入口共用，避免各处行为不一致。
    let upload_cfg = UploadConfig::from_settings(&cfg);

    // 徽章显示实际存储后端，不再展示误导性的「S3 已启用/已连接」：
    // 本地存储是真实可用的默认方式；S3 仅配置占位、上传对接未实现。
    let backend = cfg.get("storage_backend").map(String::as_str).unwrap_or("local");
    // key 随后端变化，强制 StoragePanel 重建以重新读取 cfg（避免本地状态缓存与数据库不一致）。
    let storage_key = format!("storage-{backend}");

    // 刷新/关闭浏览器时，如果还有未保存内容，让浏览器弹出原生离开确认。
    use_effect(move || {
        let dirty = panel_dirty() || add_dirty() || editing_dirty();
        let js = if dirty {
            r#"
            if (!window.__mhDirtyHandler) {
                window.__mhDirtyHandler = (event) => {
                    event.preventDefault();
                    event.returnValue = '';
                    return '';
                };
            }
            if (!window.__mhDirtyAttached) {
                window.addEventListener('beforeunload', window.__mhDirtyHandler);
                window.__mhDirtyAttached = true;
            }
            "#
        } else {
            r#"
            if (window.__mhDirtyAttached) {
                window.removeEventListener('beforeunload', window.__mhDirtyHandler);
                window.__mhDirtyAttached = false;
            }
            "#
        };
        let _ = dioxus::document::eval(js);
    });

    rsx! {
        document::Title { "{page_title}" }
        div { class: "min-h-screen w-full flex flex-col lg:flex-row bg-light-surface text-light-on-surface font-body antialiased",
            // Sidebar
            aside { class: "w-full lg:w-64 shrink-0 bg-light-surface-container-lowest border-b lg:border-b-0 lg:border-r border-light-outline-variant flex flex-col justify-between",
                div { class: "p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-lg",
                    div { class: "flex items-center gap-gutter-sm pb-gutter-md border-b border-light-outline-variant",
                        div { class: "w-9 h-9 rounded-full overflow-hidden border border-light-outline-variant shrink-0 bg-light-surface-container",
                            img { src: crate::pages::showcase::thumb(&avatar, 320), alt: "头像", loading: "lazy", decoding: "async", class: "w-full h-full object-cover object-top scale-110 origin-top" }
                        }
                        div { class: "flex flex-col",
                            span { class: "font-title text-title-md", "{cfg.get(\"display_name\").cloned().unwrap_or_else(|| \"YourName\".into())} · 后台" }
                            span { class: "font-label text-label-sm text-light-on-surface-variant", "作品集管理与设置" }
                        }
                    }
                    nav { class: "flex lg:flex-col gap-gutter-xs overflow-x-auto", "aria-label": "后台设置导航",
                        span { class: "hidden lg:block px-gutter-md pt-gutter-xs font-label text-label-sm text-light-on-surface-variant", "内容" }
                        NavBtn { label: "作品管理", ico: Icon::PhotoLibrary, active: panel() == Panel::Works, onclick: move |_| {
                            if panel() == Panel::Works { return; }
                            if panel_dirty() { pending_panel.set(Some(Panel::Works)); } else { panel.set(Panel::Works); panel_dirty.set(false); }
                        } }
                        span { class: "hidden lg:block px-gutter-md pt-gutter-md font-label text-label-sm text-light-on-surface-variant", "站点" }
                        NavBtn { label: "基础信息", ico: Icon::Badge, active: panel() == Panel::Profile, onclick: move |_| {
                            if panel() == Panel::Profile { return; }
                            if panel_dirty() { pending_panel.set(Some(Panel::Profile)); } else { panel.set(Panel::Profile); panel_dirty.set(false); }
                        } }
                        NavBtn { label: "展示设置", ico: Icon::Tune, active: panel() == Panel::Display, onclick: move |_| {
                            if panel() == Panel::Display { return; }
                            if panel_dirty() { pending_panel.set(Some(Panel::Display)); } else { panel.set(Panel::Display); panel_dirty.set(false); }
                        } }
                        span { class: "hidden lg:block px-gutter-md pt-gutter-md font-label text-label-sm text-light-on-surface-variant", "系统" }
                        NavBtn { label: "存储与上传", ico: Icon::CloudUpload, active: panel() == Panel::Storage, onclick: move |_| {
                            if panel() == Panel::Storage { return; }
                            if panel_dirty() { pending_panel.set(Some(Panel::Storage)); } else { panel.set(Panel::Storage); panel_dirty.set(false); }
                        } }
                    }
                }
                div { class: "p-gutter-lg border-t border-light-outline-variant hidden lg:flex flex-col gap-gutter-sm",
                    a { href: crate::pages::showcase::asset(""), class: "inline-flex items-center justify-center gap-gutter-xs px-gutter-md py-gutter-sm rounded border border-light-outline-variant bg-light-surface-container-low text-light-on-surface hover:border-light-primary hover:text-light-primary font-body text-label-lg transition-colors duration-state-change",
                        span { class: "text-2xl leading-none", "‹" }
                        span { "返回作品集" }
                    }
                    button {
                        class: "inline-flex items-center justify-center gap-gutter-xs px-gutter-md py-gutter-sm rounded text-light-on-surface-variant hover:text-light-error font-body text-label-lg transition-colors duration-state-change",
                        onclick: move |_| { spawn(async move { let _ = logout().await; nav.push(Route::Login {}); }); },
                        {icon(Icon::Logout, "w-5 h-5")}
                        span { "退出登录" }
                    }
                }
            }

            // Main
            div { class: "flex-1 flex flex-col min-w-0",
                header { class: "min-h-14 py-gutter-sm sm:py-0 bg-light-surface-container-lowest border-b border-light-outline-variant px-gutter-md sm:px-gutter-lg flex flex-wrap sm:flex-nowrap items-center justify-between gap-gutter-sm sm:gap-gutter-md",
                    div { class: "flex items-center gap-gutter-sm",
                        h1 { class: "font-headline text-headline-md", match panel() { Panel::Works => "作品管理", Panel::Profile => "基础信息", Panel::Display => "展示设置", Panel::Storage => "存储与上传" } }
                        if panel() == Panel::Works {
                            span { class: "px-gutter-sm py-gutter-xs rounded bg-light-surface-container text-light-on-surface-variant font-label text-label-sm", "首页已精选 {featured_count} / {all.len()} 项" }
                        }
                    }
                    div { class: "flex items-center gap-gutter-sm",
                        a {
                            href: crate::pages::showcase::asset(""),
                            class: "inline-flex items-center gap-gutter-xs px-gutter-sm py-gutter-xs rounded border border-light-outline-variant bg-light-surface-container-low text-light-on-surface font-body text-label-lg",
                            {icon(Icon::Visibility, "w-5 h-5")}
                            span { "预览作品集" }
                        }
                        if panel() == Panel::Works {
                            button {
                                class: "inline-flex items-center justify-center gap-gutter-xs px-gutter-md py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg hover:bg-light-primary-container transition-colors duration-state-change",
                                onclick: move |_| { add_dirty.set(false); show_add.set(true); },
                                {icon(Icon::Add, "w-5 h-5")}
                                span { "上传素材" }
                            }
                        }
                    }
                }

                main { class: "flex-1 p-gutter-md sm:p-gutter-lg max-w-6xl w-full mx-auto flex flex-col gap-gutter-lg",
                    match panel() {
                        Panel::Works => rsx! {
                            WorksPanel {
                                all: (*all).clone(), filtered: (*filtered).clone(),
                                filter: active_filter.clone(), video_count: video_count, photo_count: photo_count,
                                featured_count: featured_count, search: search_text.clone(), loading: loading, load_error: load_error,
                                on_search: move |v: String| search.set(v),
                                on_filter: move |f: String| filter.set(f),
                                on_edit: move |w: Work| { editing_dirty.set(false); editing.set(Some(Shared::new(w))); },
                                on_changed: move |_| works.restart(),
                                on_retry: move |_| works.restart(),
                                on_toast: move |m: String| toast.set(Some(m)),
                            }
                        },
                        Panel::Profile => rsx! {
                            if settings_loaded() {
                                ProfilePanel {
                                    cfg: (*cfg).clone(), upload_cfg,
                                    on_changed: move |_| settings.restart(),
                                    on_dirty: move |v| panel_dirty.set(v),
                                }
                            } else {
                                SettingsGate {
                                    error: settings_error.clone(),
                                    on_retry: move |_| settings.restart(),
                                }
                            }
                        },
                        Panel::Display => rsx! {
                            if settings_loaded() {
                                DisplayPanel {
                                    cfg: (*cfg).clone(),
                                    works: (*all).clone(),
                                    on_changed: move |_| settings.restart(),
                                    on_dirty: move |v| panel_dirty.set(v),
                                }
                            } else {
                                SettingsGate {
                                    error: settings_error.clone(),
                                    on_retry: move |_| settings.restart(),
                                }
                            }
                        },
                        Panel::Storage => rsx! {
                            if settings_loaded() {
                                StoragePanel {
                                    key: "{storage_key}", cfg: (*cfg).clone(),
                                    on_changed: move |_| settings.restart(),
                                    on_dirty: move |v| panel_dirty.set(v),
                                }
                            } else {
                                SettingsGate {
                                    error: settings_error.clone(),
                                    on_retry: move |_| settings.restart(),
                                }
                            }
                        },
                    }
                }
            }
        }

        if show_add() {
            AddWorkModal {
                upload_cfg,
                series_options: upload_series_options.clone(),
                on_close: move |_| { add_dirty.set(false); show_add.set(false); },
                on_added: move |_| { add_dirty.set(false); show_add.set(false); works.restart(); },
                on_refresh: move |_| works.restart(),
                on_dirty: move |v| add_dirty.set(v),
            }
        }

        if let Some(work) = editing() {
            EditWorkModal {
                work,
                upload_cfg,
                on_close: move |_| { editing_dirty.set(false); editing.set(None); },
                on_saved: move |_| { editing_dirty.set(false); editing.set(None); works.restart(); },
                on_dirty: move |v| editing_dirty.set(v),
            }
        }

        if let Some(target) = pending_panel() {
            ConfirmDialog {
                title: "放弃未保存的修改？",
                message: "切换到其他面板后，当前页面未保存的内容会丢失。",
                confirm_label: "放弃并切换",
                on_confirm: move |_| {
                    panel.set(target);
                    panel_dirty.set(false);
                    pending_panel.set(None);
                },
                on_cancel: move |_| pending_panel.set(None),
            }
        }

        if let Some(message) = toast() {
            Toast { message, on_done: move |_| toast.set(None) }
        }
    }
}

#[component]
fn NavBtn(label: &'static str, ico: Icon, active: bool, onclick: EventHandler<()>) -> Element {
    let class = if active {
        "flex items-center gap-gutter-sm px-gutter-md py-gutter-sm rounded bg-light-primary text-light-on-primary font-body text-label-lg whitespace-nowrap transition-colors duration-state-change"
    } else {
        "flex items-center gap-gutter-sm px-gutter-md py-gutter-sm rounded text-light-on-surface-variant hover:bg-light-surface-container-low hover:text-light-on-surface font-body text-label-lg whitespace-nowrap transition-colors duration-state-change"
    };
    rsx! {
        button { r#type: "button", class: class, onclick: move |_| onclick.call(()),
            {icon(ico, "w-5 h-5")}
            span { "{label}" }
        }
    }
}

/// 统一上传进度条：头像、作品批量上传、照片分组共用。
/// 展示整体字节进度、当前文件、已传/总量、速度与预计剩余时间。
#[component]
fn UploadProgressCard(mut status: Signal<UploadStatus>, handle: UploadHandle) -> Element {
    let st = status();
    if st.bytes_total == 0 && st.phase.is_empty() {
        return rsx! {};
    }
    let pct = st.percent();
    let bar = if st.cancelled {
        "h-full rounded-full bg-light-surface-container-highest transition-all duration-state-change"
    } else if st.failed {
        "h-full rounded-full bg-light-error transition-all duration-state-change"
    } else if !st.active {
        "h-full rounded-full bg-success transition-all duration-state-change"
    } else {
        "h-full rounded-full bg-light-primary transition-all duration-state-change"
    };
    let remaining = st.bytes_total.saturating_sub(st.bytes_done);
    let eta = fmt_eta(remaining, st.speed_bps);
    let speed = fmt_speed(st.speed_bps);
    let title = if st.cancelled {
        "上传已取消".to_string()
    } else if st.active {
        if st.phase.is_empty() { "正在上传".to_string() } else { st.phase.clone() }
    } else if st.failed {
        "上传失败".to_string()
    } else if !st.phase.is_empty() && st.phase != "上传完成" {
        // 部分成功时保留阶段文案，避免误导为「全部完成」。
        st.phase.clone()
    } else {
        "上传完成".to_string()
    };

    rsx! {
        div { class: "flex flex-col gap-gutter-xs rounded-lg border border-light-outline-variant bg-light-surface-container-low p-gutter-md",
            div { class: "flex flex-wrap items-center justify-between gap-gutter-sm",
                div { class: "flex items-center gap-gutter-sm min-w-0",
                    span {
                        class: if st.cancelled { "inline-block w-2 h-2 rounded-full bg-light-outline shrink-0" } else if st.failed { "inline-block w-2 h-2 rounded-full bg-light-error shrink-0" } else if st.active { "inline-block w-2 h-2 rounded-full bg-light-primary animate-pulse shrink-0" } else { "inline-block w-2 h-2 rounded-full bg-success shrink-0" }
                    }
                    span { class: if st.failed { "font-body text-body-md text-light-error truncate" } else { "font-body text-body-md text-light-on-surface truncate" }, "{title}" }
                    if !st.current.is_empty() {
                        span { class: "font-label text-label-sm text-light-on-surface-variant truncate", "{st.current}" }
                    }
                }
                if st.active {
                    button {
                        r#type: "button",
                        class: "px-gutter-sm py-0.5 rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-error hover:border-light-error font-body text-label-sm shrink-0",
                        onclick: move |_| {
                            let mut st = status();
                            st.mark_cancelled();
                            status.set(st);
                            handle.cancel();
                        },
                        "取消上传"
                    }
                }
                span { class: "font-label text-label-sm tabular-nums text-light-on-surface-variant", "{pct}%" }
            }
            div { class: "w-full h-2 rounded-full bg-light-surface-container overflow-hidden",
                div { class: bar, style: "width: {pct}%" }
            }
            div { class: "flex flex-wrap items-center justify-between gap-x-gutter-md gap-y-1 font-label text-label-sm text-light-on-surface-variant tabular-nums",
                span { "{fmt_bytes(st.bytes_done)} / {fmt_bytes(st.bytes_total)}" }
                span {
                    if st.file_count > 0 {
                        "文件 {st.file_index.max(st.files_done)} / {st.file_count}"
                    }
                    if !speed.is_empty() {
                        " · {speed}"
                    }
                    if !eta.is_empty() {
                        " · {eta}"
                    }
                }
            }
        }
    }
}

#[component]
fn SaveBar(
    label: &'static str,
    dirty: bool,
    saving: bool,
    saved: bool,
    error: Option<String>,
    on_save: EventHandler<()>,
) -> Element {
    rsx! {
        div { class: "sticky bottom-0 z-20 -mx-gutter-md sm:-mx-gutter-lg px-gutter-md sm:px-gutter-lg py-gutter-sm flex flex-wrap items-center justify-end gap-gutter-md border-t border-light-outline-variant bg-light-surface/95 backdrop-blur-sm",
            if saving {
                span { class: "font-body text-body-md text-light-on-surface-variant", "保存中…" }
            } else if let Some(e) = error {
                span { class: "font-body text-body-md text-light-error", "{e}" }
            } else if saved && !dirty {
                span { class: "mh-flash font-body text-body-md text-light-primary", "已保存" }
            } else if dirty {
                span { class: "font-body text-body-md text-light-on-surface-variant", "有未保存的修改" }
            }
            button {
                class: "px-gutter-lg py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg hover:bg-light-primary-container disabled:opacity-40 disabled:cursor-not-allowed",
                disabled: saving || !dirty,
                onclick: move |_| on_save.call(()),
                if saving { "保存中…" } else { "{label}" }
            }
        }
    }
}

/// 设置读取完成前的占位：避免表单先用空值初始化，保存时覆盖掉邮箱等字段。
#[component]
fn SettingsGate(error: Option<String>, on_retry: EventHandler<()>) -> Element {
    rsx! {
        div { class: "rounded-lg border border-light-outline-variant bg-light-surface-container-lowest p-gutter-lg flex flex-col items-start gap-gutter-sm",
            if let Some(e) = error {
                p { class: "font-body text-body-md text-light-error", "读取设置失败：{e}" }
                button {
                    class: "px-gutter-md py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg hover:bg-light-primary-container",
                    onclick: move |_| on_retry.call(()),
                    "重试"
                }
            } else {
                p { class: "font-body text-body-md text-light-on-surface-variant", "正在读取设置…" }
            }
        }
    }
}

/// 轻量操作反馈：2.2 秒后自动消失，不打断当前操作。
#[component]
fn Toast(message: String, on_done: EventHandler<()>) -> Element {
    // 用浏览器定时器触发关闭，server 与 wasm 都能编译；SSR 下 eval 是空操作。
    use_effect(move || {
        let _ = dioxus::document::eval(
            "setTimeout(()=>{const b=document.querySelector('[data-mh-toast-close]'); if(b) b.click();},2200)",
        );
    });
    rsx! {
        div { class: "fixed bottom-gutter-md left-1/2 -translate-x-1/2 z-[90] inline-flex items-center gap-gutter-sm px-gutter-md py-gutter-xs rounded-full bg-light-on-surface text-light-surface-container-lowest shadow-lg font-body text-label-lg",
            role: "status",
            "{message}"
            button {
                "data-mh-toast-close": true,
                r#type: "button",
                class: "text-light-surface-container-lowest/70 hover:text-light-surface-container-lowest",
                "aria-label": "关闭提示",
                onclick: move |_| on_done.call(()),
                "×"
            }
        }
    }
}

#[component]
fn ConfirmDialog(
    title: &'static str,
    message: String,
    confirm_label: &'static str,
    on_confirm: EventHandler<()>,
    on_cancel: EventHandler<()>,
) -> Element {
    rsx! {
        div {
            class: "fixed inset-0 z-[70] bg-light-on-surface/50 flex items-center justify-center p-gutter-sm",
            onclick: move |e: Event<MouseData>| {
                e.stop_propagation();
                on_cancel.call(());
            },
            div {
                class: "w-full max-w-sm rounded-lg border border-light-outline-variant bg-light-surface-container-lowest p-gutter-lg shadow-xl flex flex-col gap-gutter-md",
                onclick: move |e: Event<MouseData>| e.stop_propagation(),
                h3 { class: "font-title text-title-md", "{title}" }
                p { class: "font-body text-body-md text-light-on-surface-variant", "{message}" }
                div { class: "flex flex-wrap justify-end gap-gutter-sm pt-gutter-sm border-t border-light-outline-variant",
                    button {
                        r#type: "button",
                        "data-mh-esc-close": true,
                        class: "px-gutter-md py-gutter-xs rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-on-surface font-body text-label-lg",
                        onclick: move |_| on_cancel.call(()),
                        "继续编辑"
                    }
                    button {
                        r#type: "button",
                        class: "px-gutter-md py-gutter-xs rounded bg-light-error text-white font-body text-label-lg hover:opacity-90",
                        onclick: move |_| on_confirm.call(()),
                        "{confirm_label}"
                    }
                }
            }
        }
    }
}

#[component]
fn WorksPanel(
    all: Shared<Vec<Work>>,
    filtered: Shared<Vec<Work>>,
    filter: String,
    video_count: usize,
    photo_count: usize,
    featured_count: usize,
    search: String,
    loading: bool,
    load_error: Option<String>,
    on_search: EventHandler<String>,
    on_filter: EventHandler<String>,
    on_edit: EventHandler<Work>,
    on_changed: EventHandler<()>,
    on_retry: EventHandler<()>,
    on_toast: EventHandler<String>,
) -> Element {
    let mut selected = use_signal(HashSet::<i64>::new);
    let mut confirming_delete = use_signal(|| false);
    let mut confirming_clear_series = use_signal(|| None::<String>);
    let mut error = use_signal(|| None::<String>);
    // 素材库默认卡片视图，表格视图保留给需要密集信息的场景。
    let mut view = use_signal(|| "grid");
    // 系列筛选只作用于当前列表，便于「筛出一个系列 → 全选 → 批量改名/移出」。
    let mut series_filter = use_signal(String::new);
    let mut drag_over_series = use_signal(String::new);
    // 已有系列按首页 tab 的顺序（作品排序中的首次出现）展示，避免手打造成重复组。
    let ungrouped_count = all.iter().filter(|w| w.series.trim().is_empty()).count();
    let series_options = series_counts(&all);
    let rows_memo = use_memo(move || {
        let active = series_filter();
        Shared::new(if active.is_empty() {
            (*filtered).clone()
        } else if active == UNGROUPED_SERIES {
            filtered.iter().filter(|w| w.series.trim().is_empty()).cloned().collect()
        } else {
            filtered.iter().filter(|w| w.series == active).cloned().collect()
        })
    });
    let rows = rows_memo();
    // 长列表渐进加载：先渲染一屏，滚动到底部再追加，避免一次性渲染上千张缩略图。
    let mut visible = use_signal(|| PAGE_SIZE);
    let visible_count = visible().min(rows.len());
    let page_rows = Shared::new(rows.iter().take(visible_count).cloned().collect::<Vec<_>>());
    // 交叉观察器触底后追加一页；SSR 下不执行，保留「加载更多」按钮兜底。
    #[cfg(all(target_arch = "wasm32", feature = "web"))]
    let mut observer_visible = visible;
    #[cfg(all(target_arch = "wasm32", feature = "web"))]
    let observer_rows = rows_memo;
    use_future(move || async move {
        #[cfg(all(target_arch = "wasm32", feature = "web"))]
        {
            let mut eval = dioxus::document::eval(
                r#"(() => {
                    if (window.__mhAssetObserver) window.__mhAssetObserver.disconnect();
                    const target = document.getElementById('mh-asset-sentinel');
                    if (!target) return;
                    const io = new IntersectionObserver(entries => {
                        if (entries.some(e => e.isIntersecting)) {
                            try { dioxus.send('more'); } catch (_) {}
                        }
                    }, { rootMargin: '320px' });
                    io.observe(target);
                    window.__mhAssetObserver = io;
                })()"#,
            );
            while eval.recv::<String>().await.is_ok() {
                let current = observer_visible();
                let total = observer_rows().len();
                if current < total {
                    observer_visible.set((current + PAGE_SIZE).min(total));
                }
            }
        }
    });
    let ids: Vec<i64> = page_rows.iter().map(|w| w.id).collect();
    let scope_ids: Vec<i64> = rows.iter().map(|w| w.id).collect();
    let scope_for_all = scope_ids.clone();
    let scope_for_table = scope_ids.clone();
    // 网格卡片把 id 与作品各自拥有，事件闭包不用借用列表元素。
    let grid_items: Vec<(i64, Shared<Work>)> =
        page_rows.iter().map(|w| (w.id, Shared::new((*w).clone()))).collect();
    // 侧栏拖拽归组：拖来的作品若已在选中集合里，则整批一起移动。
    let assign_series = move |mut ids: Vec<i64>, series: String| {
        let picked: HashSet<i64> = selected.read().iter().copied().collect();
        if ids.len() == 1 && picked.contains(&ids[0]) {
            ids = picked.into_iter().collect();
        }
        let clear = series.is_empty();
        let series_label = if clear {
            "已移出系列".to_string()
        } else {
            format!("已归入「{series}」")
        };
        spawn(async move {
            let result = if clear {
                bulk_clear_series(ids).await.map(|_| ())
            } else {
                bulk_set_series(ids, series).await.map(|_| ())
            };
            match result {
                Ok(_) => {
                    selected.set(HashSet::new());
                    on_changed.call(());
                    on_toast.call(series_label);
                }
                Err(e) => error.set(Some(format!("归组失败：{e}"))),
            }
        });
    };
    // 借读一次选中集合，避免每个复选框/全选判断都克隆整个 HashSet。
    let selected_guard = selected.read();
    let selected_count = selected_guard.len();
    let all_selected = !ids.is_empty() && ids.iter().all(|id| selected_guard.contains(id));
    let chosen: Vec<i64> = selected_guard.iter().copied().collect();
    // 每个事件闭包都要拥有自己的副本，避免 move 后重复使用同一变量。
    let chosen_featured = chosen.clone();
    let chosen_unfeatured = chosen.clone();
    let chosen_delete = chosen.clone();
    let chosen_series = chosen.clone();
    let chosen_clear_series = chosen.clone();
    let filtered_shared = page_rows.clone();
    let mut series_input = use_signal(String::new);
    let search_label = search.trim().to_string();
    let has_query = !search_label.is_empty();
    // 视频与照片在首页是两个独立区块：排序只在同类作品内生效。
    // 「精选」是跨类型的混合筛选，无法确定同类相邻项，因此只在全部/视频/照片下开放排序。
    let sortable = !has_query
        && series_filter.read().is_empty()
        && matches!(filter.as_str(), "all" | "video" | "photo");
    // 同一类型的第一项 / 最后一项不能继续上移 / 下移。
    let mut type_first = HashSet::new();
    let mut type_last = HashSet::new();
    for media_type in ["video", "photo"] {
        let mut same = all.iter().filter(|w| w.media_type == media_type);
        if let Some(first) = same.next() {
            type_first.insert(first.id);
        }
        if let Some(last) = all.iter().rfind(|w| w.media_type == media_type) {
            type_last.insert(last.id);
        }
    }

    rsx! {
        section { class: "flex flex-col gap-gutter-md",
            div { class: "flex flex-wrap items-center justify-between gap-gutter-sm",
                div { class: "flex flex-wrap items-center gap-gutter-xs sm:gap-gutter-sm",
                    FilterBtn { text: format!("全部 ({})", all.len()), active: filter == "all", onclick: move |_| { selected.set(HashSet::new()); visible.set(PAGE_SIZE); on_filter.call("all".into()); } }
                    FilterBtn { text: format!("视频 ({video_count})"), active: filter == "video", onclick: move |_| { selected.set(HashSet::new()); visible.set(PAGE_SIZE); on_filter.call("video".into()); } }
                    FilterBtn { text: format!("照片 ({photo_count})"), active: filter == "photo", onclick: move |_| { selected.set(HashSet::new()); visible.set(PAGE_SIZE); on_filter.call("photo".into()); } }
                    FilterBtn { text: format!("精选 ({featured_count})"), active: filter == "featured", onclick: move |_| { selected.set(HashSet::new()); visible.set(PAGE_SIZE); on_filter.call("featured".into()); } }
                    if !series_options.is_empty() {
                        select {
                            class: "rounded border border-light-outline-variant bg-light-surface-container-lowest text-light-on-surface font-body text-label-sm px-gutter-xs py-gutter-xs focus:border-light-primary outline-none max-w-48",
                            "aria-label": "按系列筛选",
                            value: "{series_filter}",
                            onchange: move |e| {
                                series_filter.set(e.value());
                                visible.set(PAGE_SIZE);
                                selected.set(HashSet::new());
                            },
                            option { value: "", "全部系列" }
                            for (name, count) in series_options.iter() {
                                option { value: "{name}", "{name} ({count})" }
                            }
                        }
                    }
                }
                div { class: "relative w-full sm:w-64",
                    {icon(Icon::Search, "absolute left-3 top-1/2 -translate-y-1/2 w-4 h-4 text-light-on-surface-variant pointer-events-none")}
                    input {
                        r#type: "search",
                        value: "{search}",
                        placeholder: "搜索标题或描述",
                        class: "w-full rounded border border-light-outline-variant bg-light-surface-container-lowest text-light-on-surface font-body text-label-lg pl-9 pr-3 py-gutter-xs focus:border-light-primary outline-none",
                        oninput: move |e| { visible.set(PAGE_SIZE); on_search.call(e.value()); },
                    }
                }
                div { class: "flex items-center gap-gutter-xs",
                    button {
                        r#type: "button",
                        class: if view() == "grid" { "px-gutter-sm py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-sm" } else { "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant text-light-on-surface-variant font-body text-label-sm hover:text-light-primary" },
                        onclick: move |_| view.set("grid"),
                        "卡片"
                    }
                    button {
                        r#type: "button",
                        class: if view() == "list" { "px-gutter-sm py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-sm" } else { "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant text-light-on-surface-variant font-body text-label-sm hover:text-light-primary" },
                        onclick: move |_| view.set("list"),
                        "列表"
                    }
                }
            }

            if let Some(e) = error() {
                div { class: "flex items-center justify-between gap-gutter-sm rounded border border-light-error/40 bg-light-error/5 px-gutter-md py-gutter-sm",
                    span { class: "font-body text-label-lg text-light-error", "{e}" }
                    button {
                        r#type: "button",
                        class: "text-light-on-surface-variant hover:text-light-on-surface px-gutter-xs",
                        "aria-label": "关闭提示",
                        onclick: move |_| error.set(None),
                        "×"
                    }
                }
            }

            if let Some(e) = load_error {
                div { class: "flex flex-wrap items-center justify-between gap-gutter-sm rounded border border-light-error/40 bg-light-error/5 px-gutter-md py-gutter-sm",
                    span { class: "font-body text-label-lg text-light-error", "加载作品失败：{e}" }
                    button {
                        r#type: "button",
                        class: "px-gutter-sm py-gutter-xs rounded border border-light-error/40 font-body text-label-sm text-light-error hover:bg-light-error/10",
                        onclick: move |_| on_retry.call(()),
                        "重新加载"
                    }
                }
            }

            if selected_count > 0 {
                div { class: "flex flex-wrap items-center gap-gutter-sm bg-light-surface-container-low border border-light-outline-variant rounded-lg px-gutter-md py-gutter-sm",
                    span { class: "font-body text-body-md text-light-on-surface", "已选 {selected_count} 项" }
                    button {
                        r#type: "button",
                        class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant bg-light-surface-container-lowest font-body text-label-sm text-light-on-surface-variant hover:text-light-primary transition-colors duration-state-change",
                        onclick: move |_| { selected.set(HashSet::new()); },
                        "取消选择"
                    }
                    div { class: "flex items-center gap-gutter-xs",
                        input {
                            r#type: "text",
                            value: "{series_input}",
                            placeholder: "系列 / 合集名称",
                            "aria-label": "系列或合集名称",
                            class: "w-32 sm:w-40 rounded border border-light-outline-variant bg-light-surface-container-lowest font-body text-label-sm text-light-on-surface px-gutter-xs py-gutter-xs focus:border-light-primary outline-none",
                            oninput: move |e| series_input.set(e.value()),
                        }
                        button {
                            r#type: "button",
                            class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant bg-light-surface-container-lowest font-body text-label-sm text-light-on-surface-variant hover:text-light-primary transition-colors duration-state-change whitespace-nowrap",
                            onclick: move |_| {
                                let series = series_input().trim().to_string();
                                if series.is_empty() {
                                    error.set(Some("请输入系列名称".into()));
                                    return;
                                }
                                let ids = chosen_series.clone();
                                let label = format!("已归入「{series}」");
                                spawn(async move {
                                    match bulk_set_series(ids, series).await {
                                        Ok(_) => {
                                            selected.set(HashSet::new());
                                            series_input.set(String::new());
                                            on_changed.call(());
                                            on_toast.call(label);
                                        }
                                        Err(e) => error.set(Some(format!("设置系列失败：{e}"))),
                                    }
                                });
                            },
                            "归入系列"
                        }
                        button {
                            r#type: "button",
                            class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant bg-light-surface-container-lowest font-body text-label-sm text-light-on-surface-variant hover:text-light-error transition-colors duration-state-change",
                            onclick: move |_| {
                                let ids = chosen_clear_series.clone();
                                spawn(async move {
                                    match bulk_clear_series(ids).await {
                                        Ok(_) => {
                                            selected.set(HashSet::new());
                                            on_changed.call(());
                                            on_toast.call("已移出系列".into());
                                        }
                                        Err(e) => error.set(Some(format!("移出系列失败：{e}"))),
                                    }
                                });
                            },
                            "移出系列"
                        }
                    }
                    if !series_options.is_empty() {
                        div { class: "flex flex-wrap items-center gap-gutter-xs",
                            for (name, _) in series_options.iter().take(8) {
                                button {
                                    r#type: "button",
                                    class: "px-gutter-xs py-0.5 rounded-full border border-light-outline-variant text-light-on-surface-variant hover:border-light-primary hover:text-light-primary font-label text-label-sm",
                                    onclick: {
                                        let name = name.clone();
                                        move |_| series_input.set(name.clone())
                                    },
                                    "{name}"
                                }
                            }
                        }
                    }
                    button {
                        r#type: "button",
                        class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant bg-light-surface-container-lowest font-body text-label-sm text-light-on-surface-variant hover:text-light-primary transition-colors duration-state-change",
                        onclick: move |_| {
                            let ids = chosen_featured.clone();
                            spawn(async move {
                                match bulk_set_featured(ids, true).await {
                                    Ok(_) => { selected.set(HashSet::new()); on_changed.call(()); }
                                    Err(e) => error.set(Some(format!("批量精选失败：{e}"))),
                                }
                            });
                        },
                        "批量精选"
                    }
                    button {
                        r#type: "button",
                        class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant bg-light-surface-container-lowest font-body text-label-sm text-light-on-surface-variant hover:text-light-primary transition-colors duration-state-change",
                        onclick: move |_| {
                            let ids = chosen_unfeatured.clone();
                            spawn(async move {
                                match bulk_set_featured(ids, false).await {
                                    Ok(_) => { selected.set(HashSet::new()); on_changed.call(()); }
                                    Err(e) => error.set(Some(format!("取消精选失败：{e}"))),
                                }
                            });
                        },
                        "取消精选"
                    }
                    if confirming_delete() {
                        span { class: "inline-flex items-center gap-gutter-xs",
                            button {
                                r#type: "button",
                                class: "px-gutter-sm py-gutter-xs rounded bg-light-error text-white font-body text-label-sm",
                                onclick: move |_| {
                                    let ids = chosen_delete.clone();
                                    confirming_delete.set(false);
                                    spawn(async move {
                                        match bulk_delete_works(ids).await {
                                            Ok(_) => { selected.set(HashSet::new()); on_changed.call(()); }
                                            Err(e) => error.set(Some(format!("批量删除失败：{e}"))),
                                        }
                                    });
                                },
                                "确认删除 {selected_count} 项"
                            }
                            button {
                                r#type: "button",
                                class: "px-gutter-sm py-gutter-xs font-body text-label-sm text-light-on-surface-variant",
                                onclick: move |_| confirming_delete.set(false),
                                "取消"
                            }
                        }
                    } else {
                        button {
                            r#type: "button",
                            class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant bg-light-surface-container-lowest font-body text-label-sm text-light-on-surface-variant hover:text-light-error transition-colors duration-state-change",
                            onclick: move |_| confirming_delete.set(true),
                            "批量删除"
                        }
                    }
                }
            }

            if !series_filter.read().is_empty() {
                div { class: "flex flex-wrap items-center gap-gutter-sm rounded-lg border border-light-primary/40 bg-light-primary-container/30 px-gutter-md py-gutter-sm",
                    span { class: "font-body text-label-lg text-light-on-surface", "当前系列：{series_filter}" }
                    input {
                        r#type: "text",
                        value: "{series_input}",
                        placeholder: "新系列名（留空则移出该系列）",
                        "aria-label": "新系列名",
                        class: "w-40 sm:w-56 rounded border border-light-outline-variant bg-light-surface-container-lowest font-body text-label-sm text-light-on-surface px-gutter-xs py-gutter-xs outline-none",
                        oninput: move |e| series_input.set(e.value()),
                    }
                    button {
                        r#type: "button",
                        class: "px-gutter-sm py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-sm",
                        onclick: move |_| {
                            let from = series_filter();
                            let to = series_input().trim().to_string();
                            if from == to {
                                error.set(Some("新系列名与原名相同".into()));
                                return;
                            }
                            let label = if to.is_empty() {
                                "已移出系列".to_string()
                            } else {
                                format!("已重命名为「{to}」")
                            };
                            spawn(async move {
                                match rename_series(from, to).await {
                                    Ok(n) => {
                                        error.set(None);
                                        series_input.set(String::new());
                                        series_filter.set(String::new());
                                        visible.set(PAGE_SIZE);
                                        selected.set(HashSet::new());
                                        on_changed.call(());
                                        on_toast.call(label);
                                        let _ = n;
                                    }
                                    Err(e) => error.set(Some(format!("重命名系列失败：{e}"))),
                                }
                            });
                        },
                        "重命名 / 合并"
                    }
                    button {
                        r#type: "button",
                        class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-error font-body text-label-sm",
                        onclick: move |_| confirming_clear_series.set(Some(series_filter())),
                        "移出整个系列"
                    }
                }
            }

            div { class: "flex flex-col lg:flex-row gap-gutter-md items-start",
                aside { class: "w-full lg:w-56 shrink-0 rounded-lg border border-light-outline-variant bg-light-surface-container-lowest p-gutter-sm flex flex-col gap-1",
                    span { class: "font-label text-label-sm text-light-on-surface-variant px-gutter-xs pb-gutter-xs", "系列工作台" }
                    button {
                        r#type: "button",
                        class: if series_filter.read().is_empty() { "w-full text-left px-gutter-sm py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-sm" } else { "w-full text-left px-gutter-sm py-gutter-xs rounded text-light-on-surface-variant hover:text-light-primary font-body text-label-sm" },
                        onclick: move |_| { series_filter.set(String::new()); visible.set(PAGE_SIZE); selected.set(HashSet::new()); },
                        "全部素材 · {all.len()}"
                    }
                    button {
                        r#type: "button",
                        class: if series_filter.read().as_str() == UNGROUPED_SERIES { "w-full text-left px-gutter-sm py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-sm" } else { "w-full text-left px-gutter-sm py-gutter-xs rounded text-light-on-surface-variant hover:text-light-primary font-body text-label-sm" },
                        onclick: move |_| { series_filter.set(UNGROUPED_SERIES.into()); visible.set(PAGE_SIZE); selected.set(HashSet::new()); },
                        ondragover: move |e: DragEvent| { e.prevent_default(); drag_over_series.set(UNGROUPED_SERIES.into()); },
                        ondragleave: move |_| drag_over_series.set(String::new()),
                        ondrop: move |e: DragEvent| {
                            e.prevent_default();
                            drag_over_series.set(String::new());
                            let raw = e.data_transfer().get_as_text().unwrap_or_default();
                            if let Ok(id) = raw.parse::<i64>() { assign_series(vec![id], String::new()); }
                        },
                        "未分组 · {ungrouped_count}"
                    }
                    for (name, count) in series_options.iter() {
                        button {
                            r#type: "button",
                            class: if drag_over_series.read().as_str() == name.as_str() { "w-full text-left px-gutter-sm py-gutter-xs rounded border border-dashed border-light-primary bg-light-primary-container/40 font-body text-label-sm" } else if series_filter.read().as_str() == name.as_str() { "w-full text-left px-gutter-sm py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-sm" } else { "w-full text-left px-gutter-sm py-gutter-xs rounded text-light-on-surface-variant hover:text-light-primary font-body text-label-sm" },
                            onclick: {
                                let name = name.clone();
                                move |_| { series_filter.set(name.clone()); visible.set(PAGE_SIZE); selected.set(HashSet::new()); }
                            },
                            ondragover: {
                                let name = name.clone();
                                move |e: DragEvent| { e.prevent_default(); drag_over_series.set(name.clone()); }
                            },
                            ondragleave: move |_| drag_over_series.set(String::new()),
                            ondrop: {
                                let name = name.clone();
                                move |e: DragEvent| {
                                    e.prevent_default();
                                    drag_over_series.set(String::new());
                                    let raw = e.data_transfer().get_as_text().unwrap_or_default();
                                    if let Ok(id) = raw.parse::<i64>() { assign_series(vec![id], name.clone()); }
                                }
                            },
                            "{name} · {count}"
                        }
                    }
                    p { class: "px-gutter-xs pt-gutter-xs font-label text-label-sm text-light-on-surface-variant", "把素材卡片拖到系列上即可归组；选中多项后拖动其中一项会一起移动。" }
                }
                div { class: "flex-1 min-w-0 flex flex-col gap-gutter-sm",
            if loading {
                div { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md flex flex-col gap-gutter-sm",
                    for _ in 0..4 {
                        div { class: "flex items-center gap-gutter-md animate-pulse",
                            div { class: "w-16 h-12 rounded bg-light-surface-container shrink-0" }
                            div { class: "h-4 w-48 max-w-[40%] rounded bg-light-surface-container" }
                            div { class: "ml-auto h-4 w-20 rounded bg-light-surface-container" }
                        }
                    }
                }
            } else if view() == "grid" {
                div { class: "flex flex-wrap items-center justify-between gap-gutter-sm",
                    span { class: "font-body text-label-lg text-light-on-surface-variant", "共 {rows.len()} 项素材" }
                    div { class: "flex flex-wrap items-center gap-gutter-xs",
                        button {
                            r#type: "button",
                            class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-primary font-body text-label-sm",
                            onclick: move |_| {
                                let mut next = selected.write();
                                if all_selected {
                                    next.clear();
                                } else {
                                    next.extend(ids.iter().copied());
                                }
                            },
                            if all_selected { "取消全选" } else { "全选已加载 {ids.len()} 项" }
                        }
                        if scope_ids.len() > ids.len() {
                            button {
                                r#type: "button",
                                class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-primary font-body text-label-sm",
                                onclick: move |_| {
                                    selected.write().extend(scope_for_all.iter().copied());
                                },
                                "全选全部 {scope_ids.len()} 项"
                            }
                        }
                    }
                }
                if rows.is_empty() {
                    div { class: "rounded-lg border border-light-outline-variant bg-light-surface-container-lowest px-gutter-md py-12 text-center font-body text-body-md text-light-on-surface-variant",
                        if !series_filter.read().is_empty() { "该系列下没有素材" } else if has_query { "没有匹配的素材" } else { "还没有素材，点击右上角「上传素材」开始" }
                    }
                } else {
                    div { class: "grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 gap-gutter-sm",
                        for (work_id, w) in grid_items.clone() {
                            div {
                                class: "group relative flex flex-col rounded-lg border border-light-outline-variant bg-light-surface-container-lowest overflow-hidden hover:border-light-primary transition-colors duration-state-change cursor-grab",
                                draggable: true,
                                ondragstart: move |e: DragEvent| {
                                    let _ = e.data_transfer().set_data("text/plain", &work_id.to_string());
                                },
                                div { class: "relative aspect-[4/3] bg-light-surface-container overflow-hidden",
                                    img {
                                        src: crate::pages::showcase::thumb(&w.image, 480),
                                        srcset: crate::pages::showcase::thumb_srcset(&w.image),
                                        sizes: "(min-width: 1024px) 25vw, (min-width: 640px) 33vw, 50vw",
                                        alt: "{w.title}", loading: "lazy", decoding: "async",
                                        class: "w-full h-full object-contain bg-light-surface-container",
                                    }
                                    input {
                                        r#type: "checkbox",
                                        checked: selected_guard.contains(&work_id),
                                        "aria-label": "选择素材",
                                        class: "absolute left-gutter-xs top-gutter-xs z-10 w-5 h-5 accent-current",
                                        oninput: move |e| {
                                            let mut next = selected.write();
                                            if e.checked() { next.insert(work_id); } else { next.remove(&work_id); }
                                        },
                                    }
                                    span { class: "absolute right-gutter-xs top-gutter-xs z-10 px-gutter-xs py-0.5 rounded bg-light-on-background/70 text-white font-label text-label-sm",
                                        if w.media_type == "video" { "视频 · {w.duration}" } else { "照片 · {w.gallery_count()} 张" }
                                    }
                                    if !w.series.trim().is_empty() {
                                        span { class: "absolute left-gutter-xs bottom-gutter-xs z-10 px-gutter-xs py-0.5 rounded bg-light-on-background/70 text-white font-label text-label-sm truncate max-w-[80%]",
                                            "{w.series}"
                                        }
                                    }
                                }
                                div { class: "flex flex-col gap-1 p-gutter-xs min-w-0",
                                    span { class: "font-title text-title-md text-light-on-surface truncate", title: "{w.title}", "{w.title}" }
                                    if !w.meta_line().is_empty() {
                                        span { class: "font-label text-label-sm text-light-on-surface-variant truncate", "{w.meta_line()}" }
                                    }
                                    div { class: "flex items-center justify-between gap-gutter-xs",
                                        span { class: if w.featured { "font-label text-label-sm text-light-primary" } else { "font-label text-label-sm text-light-on-surface-variant" },
                                            if w.featured { "已精选" } else { "未精选" }
                                        }
                                        button {
                                            r#type: "button",
                                            class: "px-gutter-xs py-0.5 rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-primary font-label text-label-sm",
                                            onclick: move |_| on_edit.call((*w).clone()),
                                            "编辑"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                div { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg overflow-hidden",
                    div { class: "overflow-x-auto",
                        table { class: "w-full text-left border-collapse",
                            thead {
                                tr { class: "border-b border-light-outline-variant bg-light-surface-container-low",
                                    th { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md",
                                        input {
                                            r#type: "checkbox",
                                            checked: all_selected,
                                            "aria-label": "全选已加载的 {ids.len()} 项",
                                            oninput: move |e| {
                                                let mut next = selected.write();
                                                if e.checked() {
                                                    next.extend(ids.iter().copied());
                                                } else {
                                                    for id in &ids {
                                                        next.remove(id);
                                                    }
                                                }
                                            },
                                        }
                                        if scope_ids.len() > ids.len() {
                                            button {
                                                r#type: "button",
                                                class: "mt-1 w-full font-label text-label-sm text-light-primary hover:underline",
                                                onclick: move |_| {
                                                    selected.write().extend(scope_for_table.iter().copied());
                                                },
                                                "全选全部 {scope_ids.len()}"
                                            }
                                        }
                                    }
                                    th { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md font-label text-label-sm text-light-on-surface-variant", "作品" }
                                    th { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md font-label text-label-sm text-light-on-surface-variant", "类型" }
                                    th { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md font-label text-label-sm text-light-on-surface-variant text-center", title: if sortable { "在同类型作品（视频 / 照片）内调整首页显示顺序" } else { "清除搜索或「精选」筛选后可调整顺序" }, "排序" }
                                    th { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md font-label text-label-sm text-light-on-surface-variant", "首页展示" }
                                    th { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md font-label text-label-sm text-light-on-surface-variant", "操作" }
                                }
                            }
                            tbody { class: "divide-y divide-light-outline-variant",
                                if page_rows.is_empty() {
                                    tr {
                                        td { colspan: "6", class: "px-gutter-md py-12 text-center",
                                            div { class: "flex flex-col items-center gap-gutter-sm",
                                                {icon(Icon::PhotoLibrary, "w-8 h-8 text-light-on-surface-variant/60")}
                                                span { class: "font-body text-body-md text-light-on-surface-variant",
                                                    if !series_filter.read().is_empty() { "该系列下没有作品" }
                                                    else if has_query { "没有找到与“{search_label}”匹配的作品" }
                                                    else { "还没有作品" }
                                                }
                                                if has_query {
                                                    button {
                                                        r#type: "button",
                                                        class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant font-body text-label-sm text-light-on-surface-variant hover:text-light-primary",
                                                        onclick: move |_| on_search.call(String::new()),
                                                        "清空搜索"
                                                    }
                                                } else if !series_filter.read().is_empty() {
                                                    button {
                                                        r#type: "button",
                                                        class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant font-body text-label-sm text-light-on-surface-variant hover:text-light-primary",
                                                        onclick: move |_| { series_filter.set(String::new()); visible.set(PAGE_SIZE); },
                                                        "查看全部系列"
                                                    }
                                                } else {
                                                    span { class: "font-label text-label-sm text-light-on-surface-variant", "点击右上角「添加作品」开始" }
                                                }
                                            }
                                        }
                                    }
                                } else {
                                    for (idx, w) in page_rows.iter().enumerate() {
                                        WorkRow {
                                            key: "{w.id}",
                                            works: filtered_shared.clone(),
                                            index: idx,
                                            checked: selected_guard.contains(&w.id),
                                            sortable: sortable,
                                            can_move_up: sortable && !type_first.contains(&w.id),
                                            can_move_down: sortable && !type_last.contains(&w.id),
                                            on_toggle: move |(id, checked): (i64, bool)| {
                                                let mut next = selected.write();
                                                if checked { next.insert(id); } else { next.remove(&id); }
                                            },
                                            on_move: move |(id, up): (i64, bool)| {
                                                spawn(async move {
                                                    match move_work(id, up).await {
                                                        Ok(_) => on_changed.call(()),
                                                        Err(e) => error.set(Some(format!("调整排序失败：{e}"))),
                                                    }
                                                });
                                            },
                                            on_edit: move |work: Work| on_edit.call(work),
                                            on_changed: move |_| on_changed.call(()),
                                            on_error: move |e| error.set(Some(e)),
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            div { id: "mh-asset-sentinel", class: "h-4" }
            div { class: "flex flex-wrap items-center justify-between gap-gutter-sm",
                span { class: "font-label text-label-sm text-light-on-surface-variant",
                    "已显示 {visible_count} / {rows.len()} 项"
                }
                if visible_count < rows.len() {
                    button {
                        r#type: "button",
                        class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-primary font-body text-label-sm",
                        onclick: move |_| {
                            let current = visible();
                            visible.set((current + PAGE_SIZE).min(rows.len()));
                        },
                        "加载更多"
                    }
                }
            }
                }
            }

            if let Some(from) = confirming_clear_series() {
                ConfirmDialog {
                    title: "移出整个系列？",
                    message: format!("「{from}」下的作品不会删除，只会清空系列归属；之后会归入首页的「其他视频 / 其他照片」。"),
                    confirm_label: "确认移出",
                    on_confirm: move |_| {
                        confirming_clear_series.set(None);
                        let from = from.clone();
                        spawn(async move {
                            match rename_series(from, String::new()).await {
                                Ok(_) => {
                                    series_filter.set(String::new());
                                    visible.set(PAGE_SIZE);
                                    selected.set(HashSet::new());
                                    on_changed.call(());
                                    on_toast.call("已移出系列".into());
                                }
                                Err(e) => error.set(Some(format!("移出系列失败：{e}"))),
                            }
                        });
                    },
                    on_cancel: move |_| confirming_clear_series.set(None),
                }
            }
        }
    }
}

#[component]
fn FilterBtn(text: String, active: bool, onclick: EventHandler<()>) -> Element {
    let class = if active {
        "px-gutter-md py-gutter-xs rounded-full bg-light-primary text-light-on-primary font-body text-label-lg transition-colors duration-state-change"
    } else {
        "px-gutter-md py-gutter-xs rounded-full bg-light-surface-container-lowest border border-light-outline-variant text-light-on-surface-variant hover:text-light-on-surface font-body text-label-lg transition-colors duration-state-change"
    };
    rsx! { button { r#type: "button", class: class, onclick: move |_| onclick.call(()), "{text}" } }
}

#[component]
fn WorkRow(
    works: Shared<Vec<Work>>,
    index: usize,
    checked: bool,
    sortable: bool,
    can_move_up: bool,
    can_move_down: bool,
    on_toggle: EventHandler<(i64, bool)>,
    on_move: EventHandler<(i64, bool)>,
    on_edit: EventHandler<Work>,
    on_changed: EventHandler<()>,
    on_error: EventHandler<String>,
) -> Element {
    let work = &works[index];
    let mut featured = use_signal(|| work.featured);
    let mut confirming = use_signal(|| false);
    let work_id = work.id;
    let works_for_effect = works.clone();
    let gallery_count = work.gallery_count();
    let meta = work.meta_line();
    use_effect(move || {
        if let Some(w) = works_for_effect.get(index) {
            featured.set(w.featured);
        }
    });
    rsx! {
        tr {
            class: "hover:bg-light-surface-container-low transition-colors duration-state-change cursor-grab",
            draggable: true,
            ondragstart: move |e: DragEvent| {
                let _ = e.data_transfer().set_data("text/plain", &work_id.to_string());
            },
            td { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md",
                input {
                    r#type: "checkbox",
                    checked: checked,
                    "aria-label": "选择作品",
                    oninput: move |e| on_toggle.call((work_id, e.checked())),
                }
            }
            td { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md",
                div { class: "flex items-center gap-gutter-md min-w-0",
                    img {
                        src: crate::pages::showcase::thumb(&work.image, 320),
                        alt: "{work.title}", loading: "lazy", decoding: "async",
                        class: "w-14 h-10 sm:w-20 sm:h-12 object-cover rounded border border-light-outline-variant shrink-0 bg-light-surface-container",
                    }
                    div { class: "flex flex-col min-w-0",
                        span { class: "font-title text-title-md truncate", "{work.title}" }
                        if !meta.is_empty() {
                            span { class: "font-label text-label-sm text-light-on-surface-variant truncate", "{meta}" }
                        }
                        if !work.series.trim().is_empty() {
                            span { class: "font-label text-label-sm text-light-primary truncate", "系列 · {work.series}" }
                        }
                        if work.media_type == "video" && !work.video_optimized.is_empty() {
                            span { class: "font-label text-label-sm text-success truncate", "已优化 · H.264 / faststart" }
                        }
                    }
                }
            }
            td { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md",
                if work.media_type == "video" {
                    BadgeLabel { text: format!("视频 · {}", work.duration), tone: BadgeTone::Primary }
                } else {
                    BadgeLabel { text: format!("照片 · {gallery_count} 张"), tone: BadgeTone::Secondary }
                }
            }
            td { class: "py-gutter-sm px-gutter-xs sm:px-gutter-sm text-center whitespace-nowrap",
                div { class: "inline-flex items-center gap-0.5",
                    button {
                        r#type: "button",
                        disabled: !can_move_up,
                        title: if !sortable { "清除筛选和搜索后可调整排序" } else if !can_move_up { "已经在最前" } else { "上移" },
                        "aria-label": "上移",
                        class: "w-7 h-7 rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-primary hover:border-light-primary disabled:opacity-30 disabled:cursor-not-allowed transition-colors duration-state-change",
                        onclick: move |_| on_move.call((work_id, true)),
                        "↑"
                    }
                    button {
                        r#type: "button",
                        disabled: !can_move_down,
                        title: if !sortable { "清除筛选和搜索后可调整排序" } else if !can_move_down { "已经在最后" } else { "下移" },
                        "aria-label": "下移",
                        class: "w-7 h-7 rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-primary hover:border-light-primary disabled:opacity-30 disabled:cursor-not-allowed transition-colors duration-state-change",
                        onclick: move |_| on_move.call((work_id, false)),
                        "↓"
                    }
                }
            }
            td { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md",
                button {
                    r#type: "button", role: "switch", "aria-checked": featured(),
                    class: if featured() { "relative inline-flex h-6 w-11 items-center rounded-full bg-light-primary transition-colors duration-state-change" } else { "relative inline-flex h-6 w-11 items-center rounded-full bg-light-outline/40 transition-colors duration-state-change" },
                    onclick: move |_| {
                        let next = !featured();
                        let id = work_id;
                        featured.set(next);
                        spawn(async move {
                            match set_work_featured(id, next).await {
                                Ok(_) => on_changed.call(()),
                                Err(e) => {
                                    featured.set(!next);
                                    on_error.call(format!("更新精选失败：{e}"));
                                }
                            }
                        });
                    },
                    span { class: if featured() { "inline-block h-4 w-4 transform rounded-full bg-light-on-primary transition-transform translate-x-6" } else { "inline-block h-4 w-4 transform rounded-full bg-light-on-primary transition-transform translate-x-0" } }
                }
            }
            td { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md text-right",
                if confirming() {
                    span { class: "inline-flex items-center gap-gutter-xs",
                        button {
                            class: "px-gutter-xs sm:px-gutter-sm py-gutter-xs rounded bg-light-error text-white font-body text-label-sm sm:text-label-lg whitespace-nowrap",
                            onclick: move |_| {
                                let id = work_id;
                                spawn(async move {
                                    match delete_work(id).await {
                                        Ok(_) => on_changed.call(()),
                                        Err(e) => on_error.call(format!("删除失败：{e}")),
                                    }
                                });
                            }, "确认删除"
                        }
                        button { class: "px-gutter-xs sm:px-gutter-sm py-gutter-xs font-body text-label-sm sm:text-label-lg text-light-on-surface-variant whitespace-nowrap", onclick: move |_| confirming.set(false), "取消" }
                    }
                } else {
                    span { class: "inline-flex items-center gap-gutter-xs",
                        button {
                            class: "text-light-on-surface-variant hover:text-light-primary font-body text-label-sm sm:text-label-lg px-gutter-xs sm:px-gutter-sm py-gutter-xs rounded transition-colors duration-state-change whitespace-nowrap",
                            onclick: {
                                let works = works.clone();
                                move |_| {
                                    if let Some(w) = works.get(index) {
                                        on_edit.call(w.clone());
                                    }
                                }
                            }, "编辑"
                        }
                        button {
                            class: "text-light-on-surface-variant hover:text-light-error font-body text-label-sm sm:text-label-lg px-gutter-xs sm:px-gutter-sm py-gutter-xs rounded transition-colors duration-state-change whitespace-nowrap",
                            onclick: move |_| confirming.set(true), "移除"
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ProfilePanel(
    cfg: Shared<HashMap<String, String>>,
    upload_cfg: UploadConfig,
    on_changed: EventHandler<()>,
    on_dirty: EventHandler<bool>,
) -> Element {
    let mut display_name = use_signal(|| cfg.get("display_name").cloned().unwrap_or_default());
    let mut title = use_signal(|| cfg.get("title").cloned().unwrap_or_default());
    let mut phone = use_signal(|| cfg.get("phone").cloned().unwrap_or_default());
    let mut wechat = use_signal(|| cfg.get("wechat").cloned().unwrap_or_default());
    let mut email = use_signal(|| cfg.get("email").cloned().unwrap_or_default());
    let mut avatar = use_signal(|| cfg.get("avatar").cloned().unwrap_or_else(|| "assets/img/avatar.jpg".into()));
    let mut upload_status = use_signal(UploadStatus::default);
    let upload_handle = use_hook(UploadHandle::new);
    let mut avatar_error = use_signal(|| None::<String>);
    let mut saving = use_signal(|| false);
    let mut saved = use_signal(|| false);
    let mut save_error = use_signal(|| None::<String>);
    // 上次保存（或头像自动保存）后的快照；与当前表单比较得到未保存状态。
    let mut baseline = use_signal(|| (
        display_name(), title(), phone(), wechat(), email(), avatar(),
    ));
    let uploading = upload_status.read().active;
    let default_avatar = "assets/img/avatar.jpg";

    // 只借读比较，不克隆各输入框的字符串。
    let dirty = {
        let b = baseline.read();
        *display_name.read() != b.0
            || *title.read() != b.1
            || *phone.read() != b.2
            || *wechat.read() != b.3
            || *email.read() != b.4
            || *avatar.read() != b.5
    };

    use_effect(move || {
        let b = baseline.read();
        let dirty = *display_name.read() != b.0
            || *title.read() != b.1
            || *phone.read() != b.2
            || *wechat.read() != b.3
            || *email.read() != b.4
            || *avatar.read() != b.5;
        on_dirty.call(dirty);
    });

    rsx! {
        section { class: "flex flex-col gap-gutter-lg",
            div { class: "grid grid-cols-1 xl:grid-cols-[minmax(0,1fr)_340px] gap-gutter-lg items-start",
                div { class: "flex flex-col gap-gutter-lg min-w-0",
                    // 头像
                    div { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md",
                        div { class: "pb-gutter-sm border-b border-light-outline-variant",
                            h2 { class: "font-title text-title-md", "头像" }
                            span { class: "font-body text-body-md text-light-on-surface-variant", "公开页、后台侧栏与浏览器标签图标都会同步更新" }
                        }
                        div { class: "flex flex-col sm:flex-row items-start gap-gutter-md",
                            div { class: "w-24 h-24 rounded-full overflow-hidden border border-light-outline-variant bg-light-surface-container shrink-0",
                                img { src: crate::pages::showcase::thumb(&avatar(), 320), alt: "头像预览", loading: "lazy", decoding: "async", class: "w-full h-full object-cover object-top scale-110 origin-top" }
                            }
                            div { class: "flex-1 w-full min-w-0 flex flex-col gap-gutter-sm",
                                div { class: "flex flex-wrap items-center gap-gutter-sm",
                                    label { class: if uploading { "inline-flex items-center gap-gutter-xs px-gutter-md py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg opacity-60 cursor-not-allowed" } else { "inline-flex items-center gap-gutter-xs px-gutter-md py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg cursor-pointer hover:bg-light-primary-container" },
                                        {icon(Icon::CloudUpload, "w-4 h-4")}
                                        "上传新头像"
                                        input {
                                            r#type: "file", accept: "image/*",
                                            disabled: uploading,
                                            class: "sr-only",
                                            onchange: move |e: Event<FormData>| {
                                                if upload_status.read().active { return; }
                                                let files = e.files();
                                                if let Some(file) = files.into_iter().next() {
                                                    avatar_error.set(None);
                                                    saved.set(false);
                                                    save_error.set(None);
                                                    let handle = upload_handle.clone();
                                                    handle.reset();
                                                    spawn(async move {
                                                        let size = file.size();
                                                        match upload::upload_one(&file, upload_status, upload_cfg, 0, size, 1, 1, handle).await {
                                                            Ok(path) => {
                                                                // 与其他设置一致：只更新表单，点击底部保存后生效。
                                                                avatar.set(path);
                                                                let mut st = upload_status();
                                                                st.finish();
                                                                upload_status.set(st);
                                                            }
                                                            Err(e) if e == upload::UPLOAD_CANCELLED => {}
                                                            Err(e) => avatar_error.set(Some(e)),
                                                        }
                                                    });
                                                }
                                            },
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        disabled: uploading,
                                        class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant font-body text-label-lg text-light-on-surface-variant hover:text-light-primary disabled:opacity-50",
                                        onclick: move |_| { avatar.set(default_avatar.into()); saved.set(false); },
                                        "恢复默认头像"
                                    }
                                }
                                Field { label: "头像路径（assets/、uploads/ 或完整 URL）", value: avatar(), on_input: move |v| { saved.set(false); avatar.set(v); } }
                                p { class: "font-body text-label-sm text-light-on-surface-variant", "支持 jpg / png / webp / gif / avif。超过 12 MB 的图片会在浏览器内自动压缩；上传完成后点击底部「保存基础信息」生效。" }
                                UploadProgressCard { status: upload_status, handle: upload_handle.clone() }
                                if uploading {
                                    p { class: "font-body text-label-sm text-light-on-surface-variant", "上传期间请勿关闭页面。" }
                                }
                                if let Some(e) = avatar_error() { p { class: "font-body text-body-md text-light-error", "{e}" } }
                            }
                        }
                    }

                    // 公开身份
                    div { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md",
                        div { class: "pb-gutter-sm border-b border-light-outline-variant",
                            h2 { class: "font-title text-title-md", "公开身份" }
                            span { class: "font-body text-body-md text-light-on-surface-variant", "显示在作品集页顶部与浏览器标题" }
                        }
                        div { class: "grid grid-cols-1 sm:grid-cols-2 gap-gutter-md",
                            Field { label: "展示名称", value: display_name(), on_input: move |v| { saved.set(false); display_name.set(v); } }
                            Field { label: "职业头衔", value: title(), on_input: move |v| { saved.set(false); title.set(v); } }
                        }
                    }

                    // 联系方式
                    div { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md",
                        div { class: "pb-gutter-sm border-b border-light-outline-variant",
                            h2 { class: "font-title text-title-md", "联系方式" }
                            span { class: "font-body text-body-md text-light-on-surface-variant", "显示在公开页页脚，留空则该项不显示" }
                        }
                        div { class: "grid grid-cols-1 sm:grid-cols-3 gap-gutter-md",
                            Field { label: "手机号码", value: phone(), on_input: move |v| { saved.set(false); phone.set(v); } }
                            Field { label: "微信号", value: wechat(), on_input: move |v| { saved.set(false); wechat.set(v); } }
                            Field { label: "联系邮箱", value: email(), on_input: move |v| { saved.set(false); email.set(v); } }
                        }
                    }
                }

                // 名片预览：帮助确认公开页最终呈现，不用保存后再切前台。
                div { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md xl:sticky xl:top-gutter-lg",
                    div { class: "pb-gutter-sm border-b border-light-outline-variant",
                        h2 { class: "font-title text-title-md", "公开名片预览" }
                        span { class: "font-body text-body-md text-light-on-surface-variant", "保存后同步到作品集顶部与页脚" }
                    }
                    div { class: "rounded-lg bg-light-surface p-gutter-lg flex flex-col items-center text-center gap-gutter-sm",
                        img {
                            src: crate::pages::showcase::thumb(&avatar(), 320),
                            alt: "头像预览",
                            loading: "lazy", decoding: "async",
                            class: "w-20 h-20 rounded-full object-cover object-top border border-light-outline-variant bg-light-surface-container",
                        }
                        span { class: "font-title text-title-md text-light-on-surface", "{display_name()}" }
                        if !title().trim().is_empty() {
                            span { class: "font-label text-label-sm text-light-on-surface-variant", "{title()}" }
                        }
                        div { class: "flex flex-col gap-1 pt-gutter-xs",
                            if !phone().trim().is_empty() {
                                span { class: "font-label text-label-sm text-light-on-surface-variant", "手机：{phone()}" }
                            }
                            if !wechat().trim().is_empty() {
                                span { class: "font-label text-label-sm text-light-on-surface-variant", "微信：{wechat()}" }
                            }
                            if !email().trim().is_empty() {
                                span { class: "font-label text-label-sm text-light-on-surface-variant", "邮箱：{email()}" }
                            }
                        }
                    }
                    p { class: "font-label text-label-sm text-light-on-surface-variant", "这是近似预览；最终排版以公开页为准。" }
                }
            }

            SaveBar {
                label: "保存基础信息",
                dirty: dirty,
                saving: saving(),
                saved: saved(),
                error: save_error(),
                on_save: move |_| {
                    saving.set(true); save_error.set(None); saved.set(false);
                    let mut m = HashMap::new();
                    m.insert("display_name".into(), display_name());
                    m.insert("title".into(), title());
                    m.insert("phone".into(), phone());
                    m.insert("wechat".into(), wechat());
                    m.insert("email".into(), email());
                    m.insert("avatar".into(), avatar());
                    let snapshot = (display_name(), title(), phone(), wechat(), email(), avatar());
                    let cb = on_changed;
                    spawn(async move {
                        match save_settings(m).await {
                            Ok(_) => {
                                baseline.set(snapshot);
                                saved.set(true);
                                cb.call(());
                            }
                            Err(e) => save_error.set(Some(format!("保存失败：{e}"))),
                        }
                        saving.set(false);
                    });
                },
            }
        }
    }
}

#[component]
fn Field(label: &'static str, value: String, on_input: EventHandler<String>) -> Element {
    rsx! {
        label { class: "flex flex-col gap-gutter-xs",
            span { class: "font-label text-label-sm text-light-on-surface-variant", "{label}" }
            input {
                class: "w-full rounded border border-light-outline-variant bg-light-surface text-light-on-surface font-body text-body-md px-gutter-md py-gutter-sm focus:border-light-primary focus:ring-light-primary outline-none",
                r#type: "text", value: value,
                oninput: move |e| on_input.call(e.value()),
            }
        }
    }
}

#[component]
fn DisplayPanel(
    cfg: Shared<HashMap<String, String>>,
    works: Shared<Vec<Work>>,
    on_changed: EventHandler<()>,
    on_dirty: EventHandler<bool>,
) -> Element {
    let mut columns = use_signal(|| cfg.get("columns").cloned().unwrap_or_else(|| "4".into()));
    let mut show_videos = use_signal(|| cfg.get("show_videos").map(|v| v != "0").unwrap_or(true));
    let mut show_photos = use_signal(|| cfg.get("show_photos").map(|v| v != "0").unwrap_or(true));
    let mut minimal = use_signal(|| cfg.get("minimal_cards").map(|v| v != "0").unwrap_or(true));
    let mut saving = use_signal(|| false);
    let mut saved = use_signal(|| false);
    let mut save_error = use_signal(|| None::<String>);
    let mut baseline = use_signal(|| (columns(), show_videos(), show_photos(), minimal()));

    let cols_now = columns.read().clone();
    let show_v = *show_videos.read();
    let show_p = *show_photos.read();
    let minimal_now = *minimal.read();
    let dirty = {
        let b = baseline.read();
        cols_now != b.0 || show_v != b.1 || show_p != b.2 || minimal_now != b.3
    };
    use_effect(move || {
        let b = baseline.read();
        let dirty = *columns.read() != b.0
            || *show_videos.read() != b.1
            || *show_photos.read() != b.2
            || *minimal.read() != b.3;
        on_dirty.call(dirty);
    });

    // 预览只借用当前设置下会出现的作品，最多 8 个；没有作品时画占位块。
    let preview: Vec<(&Work, String)> = works
        .iter()
        .take(12)
        .filter(|w| (w.media_type == "video" && show_v) || (w.media_type != "video" && show_p))
        .take(8)
        .map(|w| (w, if minimal_now { String::new() } else { w.meta_line() }))
        .collect();
    let preview_cols = cols_now.parse::<usize>().unwrap_or(4).clamp(2, 4);
    let preview_style = format!("grid-template-columns: repeat({preview_cols}, minmax(0, 1fr));");
    let card_mode_label = if minimal_now { "极简" } else { "完整信息" };
    let public_href = crate::pages::showcase::asset("");

    rsx! {
        section { class: "flex flex-col gap-gutter-lg",
            div { class: "grid grid-cols-1 xl:grid-cols-[minmax(0,1fr)_360px] gap-gutter-lg items-start",
                div { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md min-w-0",
                    div { class: "pb-gutter-sm border-b border-light-outline-variant",
                        h2 { class: "font-title text-title-md", "首页排版" }
                        span { class: "font-body text-body-md text-light-on-surface-variant", "控制作品集首屏的密度与卡片信息量，保存后立即生效" }
                    }

                    ToggleRow {
                        title: "桌面端每行展示列数", desc: "数字越大，单屏可看到越多作品；窄屏始终为两列",
                        body: rsx! {
                            div { class: "flex items-center gap-gutter-xs bg-light-surface-container p-gutter-xs rounded",
                                for c in ["2", "3", "4"] {
                                    button {
                                        r#type: "button",
                                        class: if cols_now == c { "px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest text-light-primary shadow-sm font-body text-label-lg" } else { "px-gutter-md py-gutter-xs rounded text-light-on-surface-variant font-body text-label-lg" },
                                        onclick: move |_| { saved.set(false); columns.set(c.to_string()); },
                                        "{c} 列"
                                    }
                                }
                            }
                        }
                    }
                    SwitchRow { title: "显示视频作品区块", desc: "在首页展示 16:9 横版视频卡片", value: show_v, on_toggle: move |v| { saved.set(false); show_videos.set(v); } }
                    SwitchRow { title: "显示平面摄影区块", desc: "在首页展示 16:10 照片作品卡片", value: show_p, on_toggle: move |v| { saved.set(false); show_photos.set(v); } }
                    SwitchRow { title: "极简卡片", desc: "隐藏器材与年份说明，只保留作品标题", value: minimal_now, on_toggle: move |v| { saved.set(false); minimal.set(v); } }
                }

                // 即时预览：调整列数、开关后不用保存再切前台确认。
                div { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md xl:sticky xl:top-gutter-lg",
                    div { class: "flex items-start justify-between gap-gutter-sm pb-gutter-sm border-b border-light-outline-variant",
                        div { class: "flex flex-col",
                            h2 { class: "font-title text-title-md", "实时预览" }
                            span { class: "font-label text-label-sm text-light-on-surface-variant", "桌面端效果 · 最多 8 个作品" }
                        }
                        a {
                            href: public_href,
                            target: "_blank",
                            rel: "noopener",
                            class: "inline-flex items-center gap-gutter-xs text-light-primary font-body text-label-sm hover:underline",
                            {icon(Icon::Visibility, "w-4 h-4")}
                            "打开"
                        }
                    }
                    if preview.is_empty() {
                        div {
                            class: "grid gap-2",
                            style: "{preview_style}",
                            for i in 0..(preview_cols * 2) {
                                div {
                                    class: if i % 3 == 0 { "aspect-[4/3] rounded bg-light-surface-container" } else { "aspect-[4/3] rounded bg-light-surface-container-low border border-light-outline-variant" },
                                }
                            }
                        }
                        p { class: "font-body text-label-sm text-light-on-surface-variant", "当前筛选下没有可预览的作品；调整开关或先添加作品。" }
                    } else {
                        div {
                            class: "grid gap-2",
                            style: "{preview_style}",
                            for (w, meta) in preview {
                                div { class: "flex flex-col gap-1 min-w-0",
                                    div { class: "aspect-[4/3] rounded overflow-hidden bg-light-surface-container border border-light-outline-variant",
                                        img {
                                            src: crate::pages::showcase::thumb(&w.image, 480),
                                            srcset: crate::pages::showcase::thumb_srcset(&w.image),
                                            sizes: "(min-width: 1280px) 20vw, 45vw",
                                            alt: "{w.title}",
                                            loading: "lazy",
                                            decoding: "async",
                                            class: "w-full h-full object-cover",
                                        }
                                    }
                                    span { class: "font-label text-label-sm text-light-on-surface truncate", "{w.title}" }
                                    if !meta.is_empty() {
                                        span { class: "font-label text-label-sm text-light-on-surface-variant truncate", "{meta}" }
                                    }
                                }
                            }
                        }
                    }
                    div { class: "flex flex-wrap items-center justify-between gap-gutter-xs pt-gutter-xs border-t border-light-outline-variant",
                        span { class: "font-label text-label-sm text-light-on-surface-variant", "{preview_cols} 列 · {card_mode_label}" }
                        if dirty {
                            span { class: "font-label text-label-sm text-light-secondary", "预览含未保存修改" }
                        }
                    }
                }
            }

            SaveBar {
                label: "保存展示设置",
                dirty: dirty,
                saving: saving(),
                saved: saved(),
                error: save_error(),
                on_save: move |_| {
                    saving.set(true); saved.set(false); save_error.set(None);
                    let mut m = HashMap::new();
                    m.insert("columns".into(), columns());
                    m.insert("show_videos".into(), if show_videos() { "1" } else { "0" }.into());
                    m.insert("show_photos".into(), if show_photos() { "1" } else { "0" }.into());
                    m.insert("minimal_cards".into(), if minimal() { "1" } else { "0" }.into());
                    let snapshot = (columns(), show_videos(), show_photos(), minimal());
                    let cb = on_changed;
                    spawn(async move {
                        match save_settings(m).await {
                            Ok(_) => {
                                baseline.set(snapshot);
                                saved.set(true);
                                cb.call(());
                            }
                            Err(e) => save_error.set(Some(format!("保存失败：{e}"))),
                        }
                        saving.set(false);
                    });
                },
            }
        }
    }
}

#[component]
fn ToggleRow(title: &'static str, desc: &'static str, body: Element) -> Element {
    rsx! {
        div { class: "flex flex-col sm:flex-row sm:items-center sm:justify-between gap-gutter-sm sm:gap-gutter-md py-gutter-xs",
            div { class: "flex flex-col min-w-0",
                span { class: "font-title text-title-md", "{title}" }
                span { class: "font-body text-body-md text-light-on-surface-variant", "{desc}" }
            }
            {body}
        }
    }
}

#[component]
fn SwitchRow(title: &'static str, desc: &'static str, value: bool, on_toggle: EventHandler<bool>) -> Element {
    rsx! {
        div { class: "flex items-center justify-between gap-gutter-md py-gutter-xs border-t border-light-outline-variant",
            div { class: "flex flex-col min-w-0",
                span { class: "font-title text-title-md", "{title}" }
                span { class: "font-body text-body-md text-light-on-surface-variant", "{desc}" }
            }
            button {
                r#type: "button", role: "switch", "aria-checked": value,
                class: if value { "relative inline-flex h-6 w-11 items-center rounded-full bg-light-primary transition-colors duration-state-change" } else { "relative inline-flex h-6 w-11 items-center rounded-full bg-light-outline/40 transition-colors duration-state-change" },
                onclick: move |_| on_toggle.call(!value),
                span { class: if value { "inline-block h-4 w-4 transform rounded-full bg-light-on-primary transition-transform translate-x-6" } else { "inline-block h-4 w-4 transform rounded-full bg-light-on-primary transition-transform translate-x-0" } }
            }
        }
    }
}

#[component]
fn StoragePanel(
    cfg: Shared<HashMap<String, String>>,
    on_changed: EventHandler<()>,
    on_dirty: EventHandler<bool>,
) -> Element {
    // backend 从 cfg 初始化；切换后父组件 restart settings 刷新 cfg，
    // 调用处用 key=backend 让本组件重建，signal 随之重新读取，保持与数据库一致。
    let is_local = cfg.get("storage_backend").map(String::as_str).unwrap_or("local") == "local";
    let mut endpoint = use_signal(|| cfg.get("s3_endpoint").cloned().unwrap_or_default());
    let mut bucket = use_signal(|| cfg.get("s3_bucket").cloned().unwrap_or_default());
    let mut access_key = use_signal(|| cfg.get("s3_access_key").cloned().unwrap_or_default());
    let mut secret_key = use_signal(|| cfg.get("s3_secret_key").cloned().unwrap_or_default());
    let mut cdn = use_signal(|| cfg.get("s3_cdn_domain").cloned().unwrap_or_default());
    let mut photo_prefix = use_signal(|| cfg.get("s3_photo_prefix").cloned().unwrap_or_default());
    let mut video_prefix = use_signal(|| cfg.get("s3_video_prefix").cloned().unwrap_or_default());
    let mut chunk_mb = use_signal(|| {
        cfg.get("upload_chunk_mb")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(upload::DEFAULT_CHUNK_MB)
    });
    let mut parallel = use_signal(|| {
        cfg.get("upload_parallel")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(upload::DEFAULT_PARALLEL)
    });
    let mut video_transcode = use_signal(|| {
        cfg.get("video_transcode").map(|v| v != "0").unwrap_or(true)
    });
    let mut saving = use_signal(|| false);
    let mut saved = use_signal(|| false);
    let mut save_error = use_signal(|| None::<String>);
    let mut switching = use_signal(|| false);
    let mut status = use_signal(|| None::<HashMap<String, String>>);
    let mut loading_status = use_signal(|| false);
    let mut cleaning = use_signal(|| false);
    let mut cleanup_msg = use_signal(|| None::<String>);
    // 未引用文件扫描 / 清理
    let mut orphans = use_signal(|| None::<HashMap<String, String>>);
    let mut scanning_orphans = use_signal(|| false);
    let mut cleaning_orphans = use_signal(|| false);
    let mut orphan_msg = use_signal(|| None::<String>);
    let mut confirm_orphan_cleanup = use_signal(|| false);
    // 视频优化队列
    let mut transcode = use_signal(|| None::<HashMap<String, String>>);
    let mut loading_transcode = use_signal(|| false);
    let mut retrying_transcode = use_signal(|| false);
    let mut transcode_msg = use_signal(|| None::<String>);
    // 上次保存后的表单快照：切换面板或关闭页面前据此提示未保存修改。
    let mut baseline = use_signal(|| StorageForm::from_cfg(&cfg));

    // 借读比较是否有未保存修改，避免每次渲染都构造一份带 10 个 String 的表单快照。
    let dirty = {
        let b = baseline.read();
        *endpoint.read() != b.endpoint
            || *bucket.read() != b.bucket
            || *access_key.read() != b.access_key
            || *secret_key.read() != b.secret_key
            || *cdn.read() != b.cdn
            || *photo_prefix.read() != b.photo_prefix
            || *video_prefix.read() != b.video_prefix
            || *chunk_mb.read() != b.chunk_mb
            || *parallel.read() != b.parallel
            || *video_transcode.read() != b.video_transcode
    };
    use_effect(move || {
        let b = baseline.read();
        let dirty = *endpoint.read() != b.endpoint
            || *bucket.read() != b.bucket
            || *access_key.read() != b.access_key
            || *secret_key.read() != b.secret_key
            || *cdn.read() != b.cdn
            || *photo_prefix.read() != b.photo_prefix
            || *video_prefix.read() != b.video_prefix
            || *chunk_mb.read() != b.chunk_mb
            || *parallel.read() != b.parallel
            || *video_transcode.read() != b.video_transcode;
        on_dirty.call(dirty);
    });

    // 拉取本地存储真实状态（目录/文件数/占用/临时分片）。
    {
        use_effect(move || {
            spawn(async move {
                loading_status.set(true);
                if let Ok(r) = storage_status().await {
                    status.set(Some(r));
                }
                loading_status.set(false);
            });
        });
    }

    // 读取视频优化队列状态；转码进度由后台 worker 自动推进。
    {
        use_effect(move || {
            spawn(async move {
                loading_transcode.set(true);
                if let Ok(r) = transcode_status().await {
                    transcode.set(Some(r));
                }
                loading_transcode.set(false);
            });
        });
    }

    // 每个状态只借读一次，避免同一份 HashMap 在一帧里被反复克隆。
    let st = status.read();
    let dir = st.as_ref().and_then(|m| m.get("dir")).map(String::as_str).unwrap_or("");
    let files = st.as_ref().and_then(|m| m.get("files")).map(String::as_str).unwrap_or("0");
    let used = st
        .as_ref()
        .and_then(|m| m.get("bytes"))
        .and_then(|v| v.parse::<u64>().ok())
        .map(fmt_bytes)
        .unwrap_or_else(|| "0 B".into());
    let chunk_files = st
        .as_ref()
        .and_then(|m| m.get("chunk_files"))
        .map(String::as_str)
        .unwrap_or("0");
    let chunk_bytes = st
        .as_ref()
        .and_then(|m| m.get("chunk_bytes"))
        .and_then(|v| v.parse::<u64>().ok())
        .map(fmt_bytes)
        .unwrap_or_else(|| "0 B".into());

    let orphans_guard = orphans.read();
    let orphan_files = orphans_guard
        .as_ref()
        .and_then(|m| m.get("files"))
        .map(String::as_str)
        .unwrap_or("0");
    let orphan_bytes = orphans_guard
        .as_ref()
        .and_then(|m| m.get("bytes"))
        .and_then(|v| v.parse::<u64>().ok())
        .map(fmt_bytes)
        .unwrap_or_else(|| "0 B".into());
    let orphan_summary = orphans_guard
        .as_ref()
        .and_then(|m| m.get("summary"))
        .map(String::as_str)
        .unwrap_or("");
    let tc = transcode.read();
    let ffmpeg_line = tc.as_ref().and_then(|m| m.get("ffmpeg")).map(String::as_str).unwrap_or("");
    let ffmpeg_ok = !ffmpeg_line.is_empty();
    let tc_pending = tc.as_ref().and_then(|m| m.get("pending")).map(String::as_str).unwrap_or("0");
    let tc_running = tc.as_ref().and_then(|m| m.get("running")).map(String::as_str).unwrap_or("0");
    let tc_done = tc.as_ref().and_then(|m| m.get("done")).map(String::as_str).unwrap_or("0");
    let tc_failed = tc.as_ref().and_then(|m| m.get("failed")).map(String::as_str).unwrap_or("0");
    let video_transcode_now = *video_transcode.read();
    let tc_desc: &'static str = if video_transcode_now {
        "已开启；已有与后续本地视频都会逐个排队处理"
    } else {
        "已关闭；暂停队列，已生成的优化版本仍继续使用"
    };

    rsx! {
        section { class: "flex flex-col gap-gutter-lg",
            // 存储方式
            div { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md",
                div { class: "pb-gutter-sm border-b border-light-outline-variant",
                    h2 { class: "font-title text-title-md", "存储方式" }
                    span { class: "font-body text-body-md text-light-on-surface-variant", "当前只有本地存储可用；S3 参数可提前填写，上传对接完成后再启用" }
                }

                div { class: "grid grid-cols-1 sm:grid-cols-2 gap-gutter-md",
                    button {
                        r#type: "button",
                        disabled: is_local || switching(),
                        class: if is_local { "flex flex-col items-start gap-gutter-xs rounded-lg border-2 border-light-primary bg-light-primary-container/15 p-gutter-md text-left" } else { "flex flex-col items-start gap-gutter-xs rounded-lg border border-light-outline-variant bg-light-surface-container-low p-gutter-md text-left hover:border-light-primary" },
                        onclick: move |_| {
                            if switching() { return; }
                            switching.set(true);
                            let cb = on_changed;
                            spawn(async move {
                                let _ = save_settings(HashMap::from([("storage_backend".into(), "local".into())])).await;
                                cb.call(());
                                switching.set(false);
                            });
                        },
                        span { class: "font-title text-title-md text-light-on-surface", "本地存储" }
                        span { class: "font-body text-label-sm text-light-on-surface-variant", "文件保存到服务器 uploads 目录，随数据卷持久化。开箱即用。" }
                        span { class: "font-label text-label-sm text-light-primary", if is_local { "● 当前使用" } else { "点击切回本地" } }
                    }
                    div { class: "flex flex-col items-start gap-gutter-xs rounded-lg border border-light-outline-variant bg-light-surface-container-low p-gutter-md opacity-75",
                        div { class: "flex items-center gap-gutter-sm",
                            span { class: "font-title text-title-md text-light-on-surface", "S3 对象存储" }
                            BadgeLabel { text: "未接入", tone: BadgeTone::Secondary }
                        }
                        span { class: "font-body text-label-sm text-light-on-surface-variant", "AWS S3 / R2 / OSS 兼容协议。参数会保存，但上传仍走本地；接入后再开放选择。" }
                        span { class: "font-label text-label-sm text-light-on-surface-variant", "暂不可选" }
                    }
                }

                if !is_local {
                    div { class: "rounded-lg border border-light-error/40 bg-light-error/5 p-gutter-md flex flex-wrap items-center justify-between gap-gutter-sm",
                        span { class: "font-body text-body-md text-light-error", "当前为旧 S3 模式，上传会失败。点击右侧按钮切回本地存储。" }
                        button {
                            class: "px-gutter-md py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg",
                            onclick: move |_| {
                                let cb = on_changed;
                                spawn(async move {
                                    let _ = save_settings(HashMap::from([("storage_backend".into(), "local".into())])).await;
                                    cb.call(());
                                });
                            },
                            "切回本地存储"
                        }
                    }
                }
            }

            // 本地状态
            if is_local {
                div { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-sm",
                    div { class: "flex flex-wrap items-center justify-between gap-gutter-sm pb-gutter-xs",
                        div { class: "flex flex-col",
                            h2 { class: "font-title text-title-md", "本地存储状态" }
                            span { class: "font-label text-label-sm text-light-on-surface-variant break-all", "目录：{dir}" }
                        }
                        div { class: "flex items-center gap-gutter-sm",
                            button {
                                r#type: "button",
                                disabled: loading_status(),
                                class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant font-body text-label-sm text-light-on-surface hover:border-light-primary disabled:opacity-50",
                                onclick: move |_| {
                                    spawn(async move {
                                        loading_status.set(true);
                                        if let Ok(r) = storage_status().await { status.set(Some(r)); }
                                        loading_status.set(false);
                                    });
                                },
                                if loading_status() { "刷新中…" } else { "刷新" }
                            }
                        }
                    }
                    div { class: "grid grid-cols-2 sm:grid-cols-3 gap-gutter-sm",
                        div { class: "rounded bg-light-surface-container-low px-gutter-sm py-gutter-xs",
                            div { class: "font-label text-label-sm text-light-on-surface-variant", "已保存文件" }
                            div { class: "font-title text-title-md tabular-nums", "{files} 个" }
                        }
                        div { class: "rounded bg-light-surface-container-low px-gutter-sm py-gutter-xs",
                            div { class: "font-label text-label-sm text-light-on-surface-variant", "媒体占用" }
                            div { class: "font-title text-title-md tabular-nums", "{used}" }
                        }
                        div { class: "rounded bg-light-surface-container-low px-gutter-sm py-gutter-xs",
                            div { class: "font-label text-label-sm text-light-on-surface-variant", "临时分片" }
                            div { class: "font-title text-title-md tabular-nums", "{chunk_files} 个 · {chunk_bytes}" }
                        }
                    }
                    div { class: "flex flex-wrap items-center justify-between gap-gutter-sm",
                        span { class: "font-body text-label-sm text-light-on-surface-variant", "临时分片会在上传完成或服务重启时自动清理；也可手动清理失败上传的残留。" }
                        button {
                            r#type: "button",
                            disabled: cleaning(),
                            class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant font-body text-label-sm text-light-on-surface-variant hover:text-light-primary disabled:opacity-50",
                            onclick: move |_| {
                                spawn(async move {
                                    cleaning.set(true);
                                    cleanup_msg.set(None);
                                    match cleanup_upload_chunks().await {
                                        Ok(n) => {
                                            cleanup_msg.set(Some(format!("已清理 {n} 个临时分片")));
                                            if let Ok(r) = storage_status().await { status.set(Some(r)); }
                                        }
                                        Err(e) => cleanup_msg.set(Some(format!("清理失败：{e}"))),
                                    }
                                    cleaning.set(false);
                                });
                            },
                            if cleaning() { "清理中…" } else { "清理临时分片" }
                        }
                    }
                    if let Some(msg) = cleanup_msg() {
                        p { class: "font-body text-label-sm text-light-primary", "{msg}" }
                    }
                }
            }

            // 未引用文件：删除作品/换封面后旧文件不会自动消失，显式扫描再清理。
            if is_local {
                div { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-sm",
                    div { class: "flex flex-wrap items-center justify-between gap-gutter-sm pb-gutter-xs",
                        div { class: "flex flex-col",
                            h2 { class: "font-title text-title-md", "未引用文件" }
                            span { class: "font-body text-label-sm text-light-on-surface-variant", "删除作品、替换封面或移除组图后遗留的上传文件；只清理超过 24 小时且未被引用的文件。" }
                        }
                        button {
                            r#type: "button",
                            disabled: scanning_orphans(),
                            class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant font-body text-label-sm text-light-on-surface hover:border-light-primary disabled:opacity-50",
                            onclick: move |_| {
                                spawn(async move {
                                    scanning_orphans.set(true);
                                    orphan_msg.set(None);
                                    match scan_orphan_uploads().await {
                                        Ok(r) => orphans.set(Some(r)),
                                        Err(e) => orphan_msg.set(Some(format!("扫描失败：{e}"))),
                                    }
                                    scanning_orphans.set(false);
                                });
                            },
                            if scanning_orphans() { "扫描中…" } else { "扫描未引用文件" }
                        }
                    }
                    if orphans_guard.is_some() {
                        div { class: "grid grid-cols-2 gap-gutter-sm",
                            div { class: "rounded bg-light-surface-container-low px-gutter-sm py-gutter-xs",
                                div { class: "font-label text-label-sm text-light-on-surface-variant", "可清理文件" }
                                div { class: "font-title text-title-md tabular-nums", "{orphan_files} 个" }
                            }
                            div { class: "rounded bg-light-surface-container-low px-gutter-sm py-gutter-xs",
                                div { class: "font-label text-label-sm text-light-on-surface-variant", "可释放空间" }
                                div { class: "font-title text-title-md tabular-nums", "{orphan_bytes}" }
                            }
                        }
                        p { class: "font-body text-label-sm text-light-on-surface-variant break-all", "{orphan_summary}" }
                        if orphan_files != "0" {
                            button {
                                r#type: "button",
                                disabled: cleaning_orphans(),
                                class: "self-start px-gutter-sm py-gutter-xs rounded border border-light-error/40 font-body text-label-sm text-light-error hover:bg-light-error/10 disabled:opacity-50",
                                onclick: move |_| confirm_orphan_cleanup.set(true),
                                if cleaning_orphans() { "清理中…" } else { "清理 {orphan_files} 个未引用文件" }
                            }
                        }
                    }
                    if let Some(msg) = orphan_msg() {
                        p { class: "font-body text-label-sm text-light-primary", "{msg}" }
                    }
                }
            }

            // 视频优化：ffmpeg 自动转 H.264/AAC + faststart，后台单并发处理。
            div { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-sm",
                div { class: "flex flex-wrap items-center justify-between gap-gutter-sm pb-gutter-xs border-b border-light-outline-variant",
                    div { class: "flex flex-col",
                        div { class: "flex items-center gap-gutter-sm",
                            h2 { class: "font-title text-title-md", "视频优化" }
                            if ffmpeg_ok {
                                BadgeLabel { text: "ffmpeg 已就绪", tone: BadgeTone::Primary }
                            } else {
                                BadgeLabel { text: "未检测到 ffmpeg", tone: BadgeTone::Secondary }
                            }
                        }
                        span { class: "font-body text-label-sm text-light-on-surface-variant", "自动把手机视频转成 H.264/AAC + faststart，首播更快、Chrome 兼容更好；原文件保留，失败自动回退。" }
                    }
                    button {
                        r#type: "button",
                        disabled: loading_transcode(),
                        class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant font-body text-label-sm text-light-on-surface hover:border-light-primary disabled:opacity-50",
                        onclick: move |_| {
                            spawn(async move {
                                loading_transcode.set(true);
                                if let Ok(r) = transcode_status().await { transcode.set(Some(r)); }
                                loading_transcode.set(false);
                            });
                        },
                        if loading_transcode() { "刷新中…" } else { "刷新状态" }
                    }
                }
                if !ffmpeg_ok {
                    p { class: "rounded bg-light-surface-container-low px-gutter-sm py-gutter-xs font-body text-label-sm text-light-on-surface-variant", "当前环境未安装 ffmpeg，视频会继续使用原文件。官方 Docker 镜像已内置；本机可安装 ffmpeg 后重启服务。" }
                } else {
                    div { class: "grid grid-cols-2 sm:grid-cols-4 gap-gutter-sm",
                        div { class: "rounded bg-light-surface-container-low px-gutter-sm py-gutter-xs",
                            div { class: "font-label text-label-sm text-light-on-surface-variant", "待处理" }
                            div { class: "font-title text-title-md tabular-nums", "{tc_pending}" }
                        }
                        div { class: "rounded bg-light-surface-container-low px-gutter-sm py-gutter-xs",
                            div { class: "font-label text-label-sm text-light-on-surface-variant", "处理中" }
                            div { class: "font-title text-title-md tabular-nums", "{tc_running}" }
                        }
                        div { class: "rounded bg-light-surface-container-low px-gutter-sm py-gutter-xs",
                            div { class: "font-label text-label-sm text-light-on-surface-variant", "已优化" }
                            div { class: "font-title text-title-md tabular-nums", "{tc_done}" }
                        }
                        div { class: "rounded bg-light-surface-container-low px-gutter-sm py-gutter-xs",
                            div { class: "font-label text-label-sm text-light-on-surface-variant", "失败" }
                            div { class: "font-title text-title-md tabular-nums text-light-error", "{tc_failed}" }
                        }
                    }
                    p { class: "font-label text-label-sm text-light-on-surface-variant truncate", title: "{ffmpeg_line}", "{ffmpeg_line}" }
                }
                SwitchRow {
                    title: "自动优化本地视频",
                    desc: tc_desc,
                    value: video_transcode_now,
                    on_toggle: move |v| { saved.set(false); video_transcode.set(v); },
                }
                if tc_failed != "0" {
                    button {
                        r#type: "button",
                        disabled: retrying_transcode(),
                        class: "self-start px-gutter-sm py-gutter-xs rounded border border-light-outline-variant font-body text-label-sm text-light-on-surface-variant hover:text-light-primary disabled:opacity-50",
                        onclick: move |_| {
                            spawn(async move {
                                retrying_transcode.set(true);
                                transcode_msg.set(None);
                                match retry_failed_transcodes().await {
                                    Ok(n) => {
                                        transcode_msg.set(Some(format!("已重新排队 {n} 个失败任务")));
                                        if let Ok(r) = transcode_status().await { transcode.set(Some(r)); }
                                    }
                                    Err(e) => transcode_msg.set(Some(format!("重新排队失败：{e}"))),
                                }
                                retrying_transcode.set(false);
                            });
                        },
                        if retrying_transcode() { "重新排队中…" } else { "重新处理失败的视频" }
                    }
                }
                if let Some(msg) = transcode_msg() {
                    p { class: "font-body text-label-sm text-light-primary", "{msg}" }
                }
            }

            // 上传性能
            div { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md",
                div { class: "pb-gutter-sm border-b border-light-outline-variant",
                    h2 { class: "font-title text-title-md", "上传性能" }
                    span { class: "font-body text-body-md text-light-on-surface-variant", "网络稳定时并发越高越快；弱网或代理限制严格时可适当降低" }
                }
                ToggleRow {
                    title: "分片大小", desc: "大文件按此大小切片上传，单片越小越不容易被反向代理拦截",
                    body: rsx! {
                        div { class: "flex items-center gap-gutter-xs bg-light-surface-container p-gutter-xs rounded",
                            for mb in [4u64, 8, 16] {
                                button {
                                    class: if chunk_mb() == mb { "px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest text-light-primary shadow-sm font-body text-label-lg" } else { "px-gutter-md py-gutter-xs rounded text-light-on-surface-variant font-body text-label-lg" },
                                    onclick: move |_| { saved.set(false); chunk_mb.set(mb); },
                                    "{mb} MB"
                                }
                            }
                        }
                    }
                }
                ToggleRow {
                    title: "并发上传分片", desc: "同时上传的分片数量；默认 6 路，对大多数网络是速度与稳定性的平衡点",
                    body: rsx! {
                        div { class: "flex items-center gap-gutter-xs bg-light-surface-container p-gutter-xs rounded",
                            for n in [3usize, 6, 9] {
                                button {
                                    class: if parallel() == n { "px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest text-light-primary shadow-sm font-body text-label-lg" } else { "px-gutter-md py-gutter-xs rounded text-light-on-surface-variant font-body text-label-lg" },
                                    onclick: move |_| { saved.set(false); parallel.set(n); },
                                    "{n} 路"
                                }
                            }
                        }
                    }
                }
                p { class: "font-body text-label-sm text-light-on-surface-variant", "图片上限 12 MB（超出会在浏览器内自动压缩为 WebP）、视频上限 2 GB。超过 8 MB 的文件自动分片，上传进度按真实字节实时显示。" }
            }

            // S3 预配置
            details { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md sm:p-gutter-lg",
                summary { class: "cursor-pointer font-title text-title-md", "S3 参数（预配置，暂不参与上传）" }
                div { class: "flex flex-col gap-gutter-md pt-gutter-md",
                    div { class: "grid grid-cols-1 sm:grid-cols-2 gap-gutter-md",
                        Field { label: "Endpoint / 区域节点", value: endpoint(), on_input: move |v| { saved.set(false); endpoint.set(v); } }
                        Field { label: "Bucket 存储桶名称", value: bucket(), on_input: move |v| { saved.set(false); bucket.set(v); } }
                    }
                    div { class: "grid grid-cols-1 sm:grid-cols-2 gap-gutter-md",
                        Field { label: "Access Key ID", value: access_key(), on_input: move |v| { saved.set(false); access_key.set(v); } }
                        Field { label: "Secret Access Key", value: secret_key(), on_input: move |v| { saved.set(false); secret_key.set(v); } }
                    }
                    Field { label: "自定义 CDN / 访问域名", value: cdn(), on_input: move |v| { saved.set(false); cdn.set(v); } }
                    div { class: "grid grid-cols-1 sm:grid-cols-2 gap-gutter-md",
                        Field { label: "照片存储路径前缀", value: photo_prefix(), on_input: move |v| { saved.set(false); photo_prefix.set(v); } }
                        Field { label: "视频存储路径前缀", value: video_prefix(), on_input: move |v| { saved.set(false); video_prefix.set(v); } }
                    }
                }
            }

            SaveBar {
                label: "保存存储与上传配置",
                dirty: dirty,
                saving: saving(),
                saved: saved(),
                error: save_error(),
                on_save: move |_| {
                    saving.set(true); saved.set(false); save_error.set(None);
                    let mut m = HashMap::new();
                    m.insert("s3_endpoint".into(), endpoint());
                    m.insert("s3_bucket".into(), bucket());
                    m.insert("s3_access_key".into(), access_key());
                    m.insert("s3_secret_key".into(), secret_key());
                    m.insert("s3_cdn_domain".into(), cdn());
                    m.insert("s3_photo_prefix".into(), photo_prefix());
                    m.insert("s3_video_prefix".into(), video_prefix());
                    m.insert("upload_chunk_mb".into(), chunk_mb().to_string());
                    m.insert("upload_parallel".into(), parallel().to_string());
                    m.insert(
                        "video_transcode".into(),
                        if video_transcode() { "1" } else { "0" }.into(),
                    );
                    let snapshot = StorageForm {
                        endpoint: endpoint(),
                        bucket: bucket(),
                        access_key: access_key(),
                        secret_key: secret_key(),
                        cdn: cdn(),
                        photo_prefix: photo_prefix(),
                        video_prefix: video_prefix(),
                        chunk_mb: chunk_mb(),
                        parallel: parallel(),
                        video_transcode: video_transcode(),
                    };
                    let cb = on_changed;
                    spawn(async move {
                        match save_settings(m).await {
                            Ok(_) => {
                                baseline.set(snapshot);
                                saved.set(true);
                                cb.call(());
                            }
                            Err(e) => save_error.set(Some(format!("保存失败：{e}"))),
                        }
                        saving.set(false);
                    });
                },
            }

            if confirm_orphan_cleanup() {
                ConfirmDialog {
                    title: "清理未引用文件？",
                    message: format!(
                        "将永久删除 {} 个、约 {} 的上传文件。扫描会重新执行，只删除超过 24 小时且仍未被作品引用的文件。",
                        orphan_files, orphan_bytes
                    ),
                    confirm_label: "确认清理",
                    on_confirm: move |_| {
                        confirm_orphan_cleanup.set(false);
                        cleaning_orphans.set(true);
                        orphan_msg.set(None);
                        spawn(async move {
                            match cleanup_orphan_uploads(true).await {
                                Ok(r) => {
                                    let summary = r.get("summary").cloned().unwrap_or_default();
                                    orphan_msg.set(Some(format!("清理完成：{summary}")));
                                    orphans.set(None);
                                    if let Ok(s) = storage_status().await { status.set(Some(s)); }
                                }
                                Err(e) => orphan_msg.set(Some(format!("清理失败：{e}"))),
                            }
                            cleaning_orphans.set(false);
                        });
                    },
                    on_cancel: move |_| confirm_orphan_cleanup.set(false),
                }
            }
        }
    }
}

fn set_group(mut images: Signal<String>, mut cover: Signal<String>, paths: Vec<String>) {
    if let Some(first) = paths.first() {
        cover.set(first.clone());
    }
    images.set(join_paths(&paths));
}

/// 照片分组批量上传：逐张上传并及时回填列表。
/// 某一张失败不影响后续照片；失败原因汇总展示，取消则不写入任何新照片。
async fn upload_group_files(
    files: Vec<dioxus::html::FileData>,
    images: Signal<String>,
    cover: Signal<String>,
    mut status: Signal<UploadStatus>,
    cfg: UploadConfig,
    mut err: Signal<Option<String>>,
    handle: UploadHandle,
) {
    if files.is_empty() {
        return;
    }
    handle.reset();
    err.set(None);
    let total: u64 = files.iter().map(|f| f.size()).sum();
    let count = files.len();
    status.set(UploadStatus::start(count, total));
    let mut next = parse_paths(&images.read());
    let mut sent = 0u64;
    let mut failed: Vec<String> = Vec::new();
    for (i, file) in files.into_iter().enumerate() {
        if handle.is_cancelled() {
            break;
        }
        let name = file.name();
        let size = file.size();
        match upload::upload_one(&file, status, cfg, sent, total, i + 1, count, handle.clone()).await {
            Ok(path) => {
                next.push(path);
                sent += size;
                // 每传完一张就回填，用户不用等整批结束才看到结果。
                set_group(images, cover, next.clone());
            }
            Err(e) if e == upload::UPLOAD_CANCELLED => break,
            Err(e) => failed.push(format!("{name}：{e}")),
        }
    }
    if handle.is_cancelled() {
        let mut st = status();
        st.mark_cancelled();
        status.set(st);
        return;
    }
    if failed.is_empty() {
        let mut st = status();
        st.finish();
        status.set(st);
    } else {
        err.set(Some(format!("{} 张上传失败：{}", failed.len(), failed.join("；"))));
        let mut st = status();
        st.active = false;
        st.failed = true;
        st.phase = "部分照片上传失败".into();
        status.set(st);
    }
}

#[component]
fn ImageGroupEditor(
    images: Signal<String>,
    cover: Signal<String>,
    upload_cfg: UploadConfig,
    status: Signal<UploadStatus>,
) -> Element {
    let err = use_signal(|| None::<String>);
    let upload_handle = use_hook(UploadHandle::new);
    // 两个文件入口各持一份句柄，避免 move 闭包重复占用同一个变量。
    let drop_handle = upload_handle.clone();
    let pick_handle = upload_handle.clone();
    // 拖拽排序：记录来源索引与当前悬停目标，用于高亮与放置。
    let mut drag_from = use_signal(|| None::<usize>);
    let mut drag_over = use_signal(|| None::<usize>);
    // 从桌面拖入图片时高亮整个分组区域。
    let mut dragging_file = use_signal(|| false);
    // 点击封面/缩略图打开大图预览，避免在网格里看不清照片。
    let mut preview = use_signal(|| None::<usize>);
    let paths = parse_paths(&images.read());
    let uploading = status.read().active;

    rsx! {
        div {
            class: if dragging_file() { "flex flex-col gap-gutter-md rounded-lg border-2 border-dashed border-light-primary bg-light-primary-container/30 p-gutter-sm transition-colors duration-state-change" } else { "flex flex-col gap-gutter-md rounded-lg border border-light-outline-variant bg-light-surface-container-lowest p-gutter-sm transition-colors duration-state-change" },
            ondragover: move |e: DragEvent| {
                if drag_from().is_some() || uploading { return; }
                e.prevent_default();
                dragging_file.set(true);
            },
            ondragleave: move |_| dragging_file.set(false),
            ondrop: move |e: DragEvent| {
                e.prevent_default();
                dragging_file.set(false);
                // 缩略图排序的拖放由卡片自己处理；这里只接收桌面文件。
                if drag_from().is_some() || uploading {
                    return;
                }
                let files = e.files();
                if files.is_empty() {
                    return;
                }
                let handle = drop_handle.clone();
                spawn(async move {
                    upload_group_files(files, images, cover, status, upload_cfg, err, handle).await;
                });
            },

            // 标题与添加入口
            div { class: "flex flex-wrap items-center justify-between gap-gutter-sm",
                div { class: "flex flex-col min-w-0",
                    span { class: "font-title text-title-md text-light-on-surface", "照片分组" }
                    span { class: "font-label text-label-sm text-light-on-surface-variant",
                        "共 {paths.len()} 张 · 第一张作为封面"
                        if uploading { " · 正在上传" }
                    }
                }
                div { class: "flex flex-wrap items-center gap-gutter-sm",
                    if !paths.is_empty() {
                        button {
                            r#type: "button",
                            class: "inline-flex items-center gap-gutter-xs px-gutter-sm py-gutter-xs rounded border border-light-outline-variant text-light-on-surface font-body text-label-lg hover:border-light-primary hover:text-light-primary",
                            onclick: move |_| preview.set(Some(0)),
                            {icon(Icon::Visibility, "w-4 h-4")}
                            "预览全部"
                        }
                    }
                    label {
                        class: if uploading { "inline-flex items-center gap-gutter-xs px-gutter-sm py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg opacity-60 cursor-not-allowed" } else { "inline-flex items-center gap-gutter-xs px-gutter-sm py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg cursor-pointer hover:bg-light-primary-container" },
                        {icon(Icon::Add, "w-4 h-4")}
                        "添加照片"
                        input {
                            r#type: "file", accept: "image/*", multiple: true, class: "sr-only",
                            disabled: uploading,
                            onchange: move |e: Event<FormData>| {
                                if status.read().active { return; }
                                let files = e.files();
                                if files.is_empty() { return; }
                                let handle = pick_handle.clone();
                                spawn(async move {
                                    upload_group_files(files, images, cover, status, upload_cfg, err, handle).await;
                                });
                            },
                        }
                    }
                }
            }

            if paths.is_empty() {
                // 空状态同时是拖放区，减少「先点按钮再选文件」的步骤。
                div { class: "flex flex-col items-center justify-center gap-gutter-sm rounded-lg border-2 border-dashed border-light-outline-variant bg-light-surface-container-low px-gutter-md py-gutter-xl text-center",
                    {icon(Icon::CloudUpload, "w-8 h-8 text-light-on-surface-variant")}
                    p { class: "font-body text-body-md text-light-on-surface", "把照片拖到这里，或点击右上角「添加照片」" }
                    p { class: "font-label text-label-sm text-light-on-surface-variant", "支持多选；上传完成后自动回填，保存作品后生效。" }
                }
            } else {
                // 缩略图网格：整组照片作为一张联系表展示，点任意一张看大图，拖拽排序。
                div { class: "grid grid-cols-2 sm:grid-cols-3 gap-gutter-sm",
                    for (i, path) in paths.iter().enumerate() {
                        div {
                            class: if drag_over() == Some(i) { "group flex flex-col rounded-lg border-2 border-dashed border-light-primary bg-light-surface-container overflow-hidden opacity-70" } else if i == 0 { "group flex flex-col rounded-lg border-2 border-light-primary bg-light-surface-container overflow-hidden shadow-sm" } else { "group flex flex-col rounded-lg border border-light-outline-variant bg-light-surface-container overflow-hidden hover:border-light-primary/60 transition-colors duration-state-change" },
                            draggable: !uploading,
                            ondragstart: move |e: DragEvent| {
                                if uploading { return; }
                                let _ = e.data_transfer().set_data("text/plain", &i.to_string());
                                drag_from.set(Some(i));
                            },
                            ondragover: move |e: DragEvent| {
                                if uploading { return; }
                                e.prevent_default();
                                drag_over.set(Some(i));
                            },
                            ondragleave: move |_| {
                                if drag_over() == Some(i) { drag_over.set(None); }
                            },
                            ondrop: move |e: DragEvent| {
                                if uploading { return; }
                                e.prevent_default();
                                e.stop_propagation();
                                dragging_file.set(false);
                                let from = drag_from().or_else(|| e.data_transfer().get_as_text().and_then(|s| s.parse().ok()));
                                if let Some(from) = from {
                                    if from != i {
                                        let mut next = parse_paths(&images.read());
                                        let item = next.remove(from);
                                        next.insert(i, item);
                                        set_group(images, cover, next);
                                    }
                                }
                                drag_from.set(None);
                                drag_over.set(None);
                            },
                            ondragend: move |_| {
                                drag_from.set(None);
                                drag_over.set(None);
                            },
                            div { class: if uploading { "relative aspect-[4/3] overflow-hidden bg-light-surface-container-low" } else { "relative aspect-[4/3] overflow-hidden bg-light-surface-container-low cursor-grab" },
                                // 背景用同一张图模糊铺满，完整主体居中显示，竖图不会留下大片空白。
                                img {
                                    src: crate::pages::showcase::thumb(path, 480),
                                    srcset: crate::pages::showcase::thumb_srcset(path),
                                    sizes: "(min-width: 640px) 30vw, 45vw",
                                    alt: "", "aria-hidden": "true",
                                    loading: "lazy", decoding: "async",
                                    class: "absolute inset-0 w-full h-full object-cover scale-110 blur-sm opacity-60 pointer-events-none",
                                }
                                img {
                                    src: crate::pages::showcase::thumb(path, 480),
                                    srcset: crate::pages::showcase::thumb_srcset(path),
                                    sizes: "(min-width: 640px) 30vw, 45vw",
                                    alt: short_name(path),
                                    loading: "lazy",
                                    decoding: "async",
                                    // 完整显示整张照片，不裁切构图；点开大图可看细节。
                                    class: "relative z-10 w-full h-full object-contain pointer-events-none",
                                }
                                // 透明按钮覆盖整张缩略图，点哪里都能预览。
                                button {
                                    r#type: "button",
                                    class: "absolute inset-0 z-20",
                                    title: "预览大图",
                                    "aria-label": "预览大图",
                                    onclick: move |_| preview.set(Some(i)),
                                }
                                span { class: "absolute left-1 top-1 z-20 px-1.5 py-0.5 rounded bg-light-on-background/70 text-white font-label text-label-sm tabular-nums pointer-events-none", "{i + 1}" }
                                if i == 0 {
                                    span { class: "absolute right-1 top-1 z-20 px-1.5 py-0.5 rounded bg-light-primary text-light-on-primary font-label text-label-sm pointer-events-none", "封面" }
                                }
                                div { class: "absolute inset-x-0 bottom-0 z-20 flex justify-end bg-gradient-to-t from-black/55 to-transparent px-gutter-xs pb-1 pt-gutter-md pointer-events-none opacity-0 group-hover:opacity-100 transition-opacity duration-state-change",
                                    span { class: "font-label text-label-sm text-white/90", "点击查看" }
                                }
                            }
                            // 操作区放在图片下方，不再遮住照片；文件名便于确认上传结果。
                            div { class: "flex flex-col gap-1 px-gutter-xs py-gutter-xs border-t border-light-outline-variant bg-light-surface-container-lowest",
                                div { class: "flex items-center gap-1 min-w-0",
                                    if !uploading {
                                        {icon(Icon::Drag, "w-3.5 h-3.5 shrink-0 text-light-on-surface-variant")}
                                    }
                                    span {
                                        class: "font-label text-label-sm text-light-on-surface truncate",
                                        title: "{short_name(path)}",
                                        "{short_name(path)}"
                                    }
                                }
                                div { class: "flex flex-wrap items-center justify-between gap-1",
                                if i == 0 {
                                    span { class: "font-label text-label-sm text-light-primary", "当前封面" }
                                } else {
                                    button {
                                        r#type: "button",
                                        class: "px-gutter-xs rounded border border-light-outline-variant text-light-on-surface hover:border-light-primary font-label text-label-sm disabled:opacity-40",
                                        title: "设为封面",
                                        disabled: uploading,
                                        onclick: move |_| {
                                            let mut next = parse_paths(&images.read());
                                            let item = next.remove(i);
                                            next.insert(0, item);
                                            set_group(images, cover, next);
                                            preview.set(Some(0));
                                        },
                                        "设为封面"
                                    }
                                }
                                div { class: "flex items-center gap-1",
                                    if i > 0 {
                                        button {
                                            r#type: "button",
                                            class: "w-6 h-6 rounded text-light-on-surface-variant hover:text-light-primary hover:bg-light-surface-container font-body text-body-md disabled:opacity-40",
                                            title: "向前移动",
                                            disabled: uploading,
                                            onclick: move |_| {
                                                let mut next = parse_paths(&images.read());
                                                next.swap(i, i - 1);
                                                set_group(images, cover, next);
                                            },
                                            "‹"
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "w-6 h-6 rounded text-light-error hover:bg-light-surface-container font-body text-body-md disabled:opacity-40",
                                        title: "移除这张",
                                        disabled: uploading,
                                        onclick: move |_| {
                                            let mut next = parse_paths(&images.read());
                                            next.remove(i);
                                            set_group(images, cover, next);
                                            preview.set(None);
                                        },
                                        "×"
                                    }
                                    if i + 1 < paths.len() {
                                        button {
                                            r#type: "button",
                                            class: "w-6 h-6 rounded text-light-on-surface-variant hover:text-light-primary hover:bg-light-surface-container font-body text-body-md disabled:opacity-40",
                                            title: "向后移动",
                                            disabled: uploading,
                                            onclick: move |_| {
                                                let mut next = parse_paths(&images.read());
                                                next.swap(i, i + 1);
                                                set_group(images, cover, next);
                                            },
                                            "›"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                p { class: "font-label text-label-sm text-light-on-surface-variant", "拖动缩略图可调整顺序；点击图片可查看大图，第一张为封面。" }
            }
            }

            UploadProgressCard { status, handle: upload_handle.clone() }
            if let Some(e) = err() { p { class: "font-body text-body-md text-light-error", "{e}" } }
            details { class: "font-body text-body-md",
                summary { class: "cursor-pointer text-light-on-surface-variant", "手动编辑图片路径" }
                textarea {
                    rows: 3,
                    disabled: uploading,
                    class: "mt-gutter-xs w-full rounded border border-light-outline-variant bg-light-surface text-light-on-surface font-body text-body-md px-gutter-sm py-gutter-xs focus:border-light-primary outline-none disabled:opacity-50",
                    placeholder: "uploads/xxx.jpg\nhttps://example.com/photo.jpg",
                    value: images(),
                    oninput: move |e| set_group(images, cover, parse_paths(&e.value())),
                }
            }

            // 大图预览：覆盖在编辑弹窗之上，可左右切换、直接设为封面。
            if let Some(idx) = preview() {
                if let Some(path) = paths.get(idx).cloned() {
                    div {
                        class: "fixed inset-0 z-[60] flex items-center justify-center p-gutter-sm sm:p-gutter-lg bg-black/85",
                        onclick: move |_| preview.set(None),
                        button {
                            r#type: "button",
                            class: "absolute right-gutter-sm top-gutter-sm z-10 inline-flex items-center justify-center w-9 h-9 rounded-full bg-white/10 text-white hover:bg-white/20 transition-colors duration-state-change",
                            "aria-label": "关闭预览",
                            "data-mh-esc-close": true,
                            onclick: move |e: Event<MouseData>| { e.stop_propagation(); preview.set(None); },
                            {icon(Icon::Close, "w-5 h-5")}
                        }
                        if idx > 0 {
                            button {
                                r#type: "button",
                                class: "absolute left-gutter-xs sm:left-gutter-sm top-1/2 -translate-y-1/2 inline-flex items-center justify-center w-10 h-10 text-4xl leading-none text-white/90 hover:text-white drop-shadow-md",
                                "aria-label": "上一张",
                                onclick: move |e: Event<MouseData>| { e.stop_propagation(); preview.set(Some(idx - 1)); },
                                "‹"
                            }
                        }
                        img {
                            src: crate::pages::showcase::thumb(&path, 1600),
                            srcset: crate::pages::showcase::thumb_srcset(&path),
                            sizes: "90vw",
                            alt: "照片预览",
                            decoding: "async",
                            class: "max-w-full max-h-[85vh] object-contain rounded shadow-2xl",
                            onclick: move |e: Event<MouseData>| e.stop_propagation(),
                        }
                        if idx + 1 < paths.len() {
                            button {
                                r#type: "button",
                                class: "absolute right-gutter-xs sm:right-gutter-sm top-1/2 -translate-y-1/2 inline-flex items-center justify-center w-10 h-10 text-4xl leading-none text-white/90 hover:text-white drop-shadow-md",
                                "aria-label": "下一张",
                                onclick: move |e: Event<MouseData>| { e.stop_propagation(); preview.set(Some(idx + 1)); },
                                "›"
                            }
                        }
                        div { class: "absolute inset-x-0 bottom-0 flex flex-col items-center gap-1 bg-gradient-to-t from-black/65 to-transparent px-gutter-md pb-gutter-sm pt-gutter-lg text-white",
                            div { class: "flex flex-wrap items-center justify-center gap-gutter-sm",
                                span { class: "font-label text-label-sm tabular-nums text-white/80", "{idx + 1} / {paths.len()}" }
                                span { class: "max-w-[46vw] truncate font-body text-label-lg", title: "{short_name(&path)}", "{short_name(&path)}" }
                                if idx == 0 {
                                    span { class: "px-gutter-xs py-0.5 rounded bg-white/15 font-label text-label-sm", "当前封面" }
                                } else {
                                    button {
                                        r#type: "button",
                                        disabled: uploading,
                                        class: "px-gutter-sm py-gutter-xs rounded border border-white/40 font-body text-label-sm text-white hover:bg-white/10 disabled:opacity-40",
                                        onclick: move |e: Event<MouseData>| {
                                            e.stop_propagation();
                                            if uploading { return; }
                                            let mut next = parse_paths(&images.read());
                                            let item = next.remove(idx);
                                            next.insert(0, item);
                                            set_group(images, cover, next);
                                            preview.set(Some(0));
                                        },
                                        "设为封面"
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
fn AddWorkModal(
    upload_cfg: UploadConfig,
    series_options: Vec<(String, usize)>,
    on_close: EventHandler<()>,
    on_added: EventHandler<()>,
    on_refresh: EventHandler<()>,
    on_dirty: EventHandler<bool>,
) -> Element {
    // 素材上传：选/拖文件后先进队列，确认后统一上传入库，不再提供手动录入路径。
    let upload_status = use_signal(UploadStatus::default);
    let upload_handle = use_hook(UploadHandle::new);
    let mut upload_err = use_signal(|| None::<String>);
    // 超大文件提醒：不阻止上传，只建议在上传前压缩以加快首页加载。
    let big_hint = use_signal(|| None::<String>);
    let mut dragging = use_signal(|| false);
    let mut queue = use_signal(Vec::<dioxus::html::FileData>::new);
    let mut rejected = use_signal(Vec::<String>::new);
    let mut upload_series = use_signal(String::new);

    // 上传中禁止关闭弹窗：组件卸载会取消 Dioxus 的 spawn 任务，
    // 留下写到一半的分片与无法回收的内存。队列中未上传的文件也算待处理内容。
    let busy = upload_status.read().active;
    let queued = !queue.read().is_empty();
    let rejected_now = rejected.read().clone();
    let mut confirm_close = use_signal(|| false);
    use_effect(move || on_dirty.call(!queue.read().is_empty()));

    let mut request_close = move || {
        if busy { return; }
        if queued { confirm_close.set(true); } else { on_close.call(()); }
    };

    rsx! {
        div { class: "fixed inset-0 z-50 bg-light-on-surface/60 flex items-center justify-center p-gutter-sm sm:p-gutter-lg",
            onclick: move |_| request_close(),
            div { class: "w-full max-w-2xl max-h-[90vh] overflow-y-auto bg-light-surface-container-lowest rounded-lg border border-light-outline-variant p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md shadow-xl",
                onclick: move |e: Event<MouseData>| e.stop_propagation(),

                // 标题
                div { class: "flex items-center justify-between pb-gutter-sm border-b border-light-outline-variant",
                    div { class: "flex flex-col",
                        h3 { class: "font-title text-title-md", "上传素材" }
                        p { class: "font-label text-label-sm text-light-on-surface-variant", "拖入或选择图片 / 视频，确认队列后统一入库" }
                    }
                    button {
                        "data-mh-esc-close": true,
                        class: "p-gutter-xs rounded text-light-on-surface-variant hover:text-light-on-surface disabled:opacity-40",
                        disabled: busy,
                        title: if busy { "上传中，完成前不能关闭" } else { "关闭" },
                        onclick: move |_| request_close(),
                        {icon(Icon::Close, "w-5 h-5")}
                    }
                }

                // ===== 素材上传：队列 → 统一上传入库 =====
                div { class: "flex flex-col gap-gutter-lg",
                        div { class: "flex flex-col gap-gutter-sm",
                            span { class: "font-label text-label-sm text-light-on-surface-variant", "选择或拖入图片 / 视频（可多选）" }
                            Field { label: "系列 / 合集（可选）", value: upload_series(), on_input: move |v| upload_series.set(v) }
                            if !series_options.is_empty() {
                                div { class: "flex flex-wrap items-center gap-gutter-xs",
                                    span { class: "font-label text-label-sm text-light-on-surface-variant", "已有系列：" }
                                    for (name, _) in series_options.iter().take(8) {
                                        button {
                                            r#type: "button",
                                            class: "px-gutter-xs py-0.5 rounded-full border border-light-outline-variant text-light-on-surface-variant hover:border-light-primary hover:text-light-primary font-label text-label-sm",
                                            onclick: {
                                                let name = name.clone();
                                                move |_| upload_series.set(name.clone())
                                            },
                                            "{name}"
                                        }
                                    }
                                }
                            }
                            p { class: "font-body text-label-sm text-light-on-surface-variant", "本批上传的图片和视频都会归入同一系列，首页按系列分组；留空则归入「其他照片 / 其他视频」。" }
                            div {
                                class: if dragging() { "flex flex-col items-center justify-center gap-gutter-xs rounded-lg border-2 border-dashed border-light-primary bg-light-primary-container text-light-on-primary-container px-gutter-md py-gutter-lg text-center transition-colors duration-state-change" } else { "flex flex-col items-center justify-center gap-gutter-xs rounded-lg border-2 border-dashed border-light-outline-variant bg-light-surface-container-low text-light-on-surface-variant px-gutter-md py-gutter-lg text-center transition-colors duration-state-change" },
                                ondragover: move |e: DragEvent| {
                                    if busy { return; }
                                    e.prevent_default();
                                    dragging.set(true);
                                },
                                ondragleave: move |_| dragging.set(false),
                                ondrop: move |e: DragEvent| {
                                    e.prevent_default();
                                    dragging.set(false);
                                    if busy { return; }
                                    enqueue_upload_files(queue, rejected, e.files());
                                },
                                {icon(Icon::CloudUpload, "w-8 h-8")}
                                p { class: "font-body text-body-md", "把图片或视频拖到这里" }
                                label {
                                    class: if busy { "inline-flex items-center gap-gutter-xs px-gutter-sm py-gutter-xs rounded border border-light-outline-variant bg-light-surface-container-lowest text-light-on-surface font-body text-label-lg opacity-50 cursor-not-allowed" } else { "inline-flex items-center gap-gutter-xs px-gutter-sm py-gutter-xs rounded border border-light-outline-variant bg-light-surface-container-lowest text-light-on-surface font-body text-label-lg hover:border-light-primary cursor-pointer" },
                                    "或点击选择文件"
                                    input {
                                        r#type: "file", accept: "image/*,video/mp4,video/webm,video/ogg,video/m4v", multiple: true, class: "sr-only",
                                        disabled: busy,
                                        onchange: move |e: Event<FormData>| {
                                            if busy { return; }
                                            enqueue_upload_files(queue, rejected, e.files());
                                        },
                                    }
                                }
                            }
                            p { class: "font-body text-label-sm text-light-on-surface-variant",
                                "可先确认队列再上传；图片生成照片、视频生成视频并自动抓取封面与时长。"
                            }
                        }
                        if queued {
                            div { class: "flex flex-col gap-gutter-xs rounded-lg border border-light-outline-variant bg-light-surface-container-lowest p-gutter-sm",
                                div { class: "flex items-center justify-between gap-gutter-sm",
                                    span { class: "font-body text-label-lg text-light-on-surface", "待上传 {queue.read().len()} 个文件" }
                                    button {
                                        r#type: "button",
                                        disabled: busy,
                                        class: "text-light-on-surface-variant hover:text-light-error font-body text-label-sm disabled:opacity-40",
                                        onclick: move |_| { queue.set(Vec::new()); rejected.set(Vec::new()); },
                                        "清空队列"
                                    }
                                }
                                div { class: "max-h-40 overflow-y-auto flex flex-col gap-1",
                                    for (i, file) in queue.read().iter().enumerate() {
                                        div { class: "flex items-center gap-gutter-sm rounded bg-light-surface-container px-gutter-xs py-1",
                                            span { class: "font-label text-label-sm text-light-on-surface truncate min-w-0", title: "{file.name()}", "{file.name()}" }
                                            span { class: "ml-auto font-label text-label-sm tabular-nums text-light-on-surface-variant shrink-0", "{fmt_bytes(file.size())}" }
                                            button {
                                                r#type: "button",
                                                disabled: busy,
                                                "aria-label": "从队列移除",
                                                class: "w-6 h-6 rounded text-light-on-surface-variant hover:text-light-error disabled:opacity-40",
                                                onclick: move |_| {
                                                    let mut next = queue.write();
                                                    if i < next.len() { next.remove(i); }
                                                },
                                                "×"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if !rejected_now.is_empty() {
                            div { class: "rounded border border-light-error/40 bg-light-error/5 px-gutter-sm py-gutter-xs flex flex-col gap-1",
                                span { class: "font-body text-label-lg text-light-error", "以下文件未加入队列：" }
                                for reason in rejected_now.iter() {
                                    p { class: "font-label text-label-sm text-light-error", "{reason}" }
                                }
                                button {
                                    r#type: "button",
                                    class: "self-start font-body text-label-sm text-light-on-surface-variant hover:text-light-error",
                                    onclick: move |_| rejected.set(Vec::new()),
                                    "清除提示"
                                }
                            }
                        }
                        UploadProgressCard { status: upload_status, handle: upload_handle.clone() }
                        if let Some(h) = big_hint() { p { class: "rounded bg-light-surface-container px-gutter-sm py-gutter-xs text-light-on-surface-variant font-body text-label-sm", "{h}" } }
                        if let Some(e) = upload_err() { p { class: "text-light-error font-body text-body-md", "{e}" } }
                        div { class: "flex flex-wrap items-center justify-end gap-gutter-sm border-t border-light-outline-variant pt-gutter-md",
                            if busy {
                                span { class: "mr-auto font-label text-label-sm text-light-on-surface-variant", "上传中，完成前请勿关闭弹窗" }
                            } else if queued {
                                span { class: "mr-auto font-label text-label-sm text-light-on-surface-variant", "确认队列后开始上传" }
                            }
                            button {
                                r#type: "button",
                                disabled: busy,
                                class: "px-gutter-md py-gutter-xs rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-on-surface font-body text-label-lg disabled:opacity-40",
                                onclick: move |_| request_close(),
                                "关闭"
                            }
                            button {
                                r#type: "button",
                                disabled: busy || !queued,
                                class: "px-gutter-md py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg hover:bg-light-primary-container disabled:opacity-40",
                                onclick: move |_| {
                                    if upload_status.read().active { return; }
                                    let files = queue.read().clone();
                                    if files.is_empty() { return; }
                                    queue.set(Vec::new());
                                    rejected.set(Vec::new());
                                    upload_err.set(None);
                                    let series = upload_series();
                                    let handle = upload_handle.clone();
                                    spawn(async move {
                                        let outcome = upload_and_commit(files, upload_status, upload_cfg, upload_err, big_hint, series, handle).await;
                                        if outcome.added > 0 { on_refresh.call(()); }
                                        if !outcome.cancelled && outcome.problems.is_empty() && outcome.added > 0 {
                                            on_added.call(());
                                        }
                                    });
                                },
                                "开始上传"
                            }
                        }
                    }
            }

            if confirm_close() {
                ConfirmDialog {
                    title: "放弃待上传的素材？",
                    message: "关闭后，队列中尚未上传的文件会被清空；已上传的素材不受影响。".to_string(),
                    confirm_label: "放弃并关闭",
                    on_confirm: move |_| {
                        confirm_close.set(false);
                        on_close.call(());
                    },
                    on_cancel: move |_| confirm_close.set(false),
                }
            }
        }
    }
}

/// 一次解码同时读出时长和首帧封面。
/// 之前时长与封面各加载一遍视频，批量视频上传时网络与解码成本翻倍。
/// 返回 (mm:ss, 封面图路径)；抓帧失败时封面为空串，由调用方用占位图兜底。
async fn probe_video_and_poster(video_path: &str, title: &str) -> (String, String) {
    let url = crate::pages::showcase::asset(video_path);
    // eval 的返回值要用 .await（join）读取，而不是 recv（recv 是 dioxus.send 的通道）。
    let js = format!(
        "const d=await new Promise(res=>{{const v=document.createElement('video');\
         v.muted=true;v.playsInline=true;v.preload='auto';v.src={:?};\
         let done=false;\
         const finish=b=>{{if(!done){{done=true;const s=Number.isFinite(v.duration)?Math.round(v.duration):0;\
         res([s>0?s:0,b||'']);}}}};\
         v.onloadeddata=()=>{{try{{const draw=()=>{{try{{const c=document.createElement('canvas');\
         const w=v.videoWidth||640,h=v.videoHeight||360;c.width=w;c.height=h;\
         c.getContext('2d').drawImage(v,0,0,w,h);\
         finish(c.toDataURL('image/jpeg',0.72).split(',')[1]||'');}}catch(e){{finish('');}}}};\
         const t=Math.min(0.1,(v.duration||1)/2);\
         if(v.readyState>=2){{draw();}}else{{v.onseeked=draw;v.currentTime=t;}}\
         }}catch(e){{finish('');}}}};\
         v.onerror=()=>finish('');setTimeout(()=>finish(''),6000);}});return d;",
        url
    );
    let value = dioxus::document::eval(&js)
        .await
        .unwrap_or(serde_json::Value::Null);
    let secs = value
        .get(0)
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0)
        .max(0.0) as u64;
    let duration = format!("{:02}:{:02}", secs / 60, secs % 60);
    let b64 = value.get(1).and_then(|v| v.as_str()).unwrap_or("");
    let cover = if b64.is_empty() {
        String::new()
    } else {
        store_video_poster(title, b64).await.unwrap_or_default()
    };
    (duration, cover)
}

/// 把浏览器抓到的 JPEG base64 存成真正的图片文件，供卡片封面使用。
async fn store_video_poster(title: &str, b64: &str) -> Option<String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    if bytes.is_empty() {
        return None;
    }
    let stem: String = title
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    let stem = if stem.is_empty() { "video".to_string() } else { stem };
    upload_asset(format!("{stem}-poster.jpg"), bytes).await.ok()
}

/// 一次批量上传的结果：成功入库数、被跳过的文件原因、是否由用户取消。
struct UploadOutcome {
    added: usize,
    problems: Vec<String>,
    cancelled: bool,
}

impl UploadOutcome {
    fn empty() -> Self {
        Self { added: 0, problems: Vec::new(), cancelled: false }
    }
}

/// 上传前先过滤明显不能入库的文件，避免传到一半才报错。
/// 普通大图仍允许上传（浏览器会压缩）；GIF 压缩会丢失动画，超过上限直接提示。
fn split_uploadable(files: &[dioxus::html::FileData]) -> (Vec<dioxus::html::FileData>, Vec<String>) {
    let mut accepted = Vec::new();
    let mut problems = Vec::new();
    for file in files {
        let name = file.name();
        let lower = name.to_ascii_lowercase();
        let is_video = [".mp4", ".webm", ".ogg", ".m4v"].iter().any(|e| lower.ends_with(e));
        let is_photo = [".jpg", ".jpeg", ".png", ".webp", ".gif", ".avif"]
            .iter()
            .any(|e| lower.ends_with(e));
        let size = file.size();
        let problem = if size == 0 {
            Some("空文件".to_string())
        } else if !is_video && !is_photo {
            Some("格式不支持（仅图片或 mp4/webm/ogg/m4v）".to_string())
        } else if is_video && size > 2 * 1024 * 1024 * 1024 {
            Some("视频超过 2 GB 上限".to_string())
        } else if lower.ends_with(".gif") && size > 12 * 1024 * 1024 {
            Some("GIF 超过 12 MB，压缩会丢失动画".to_string())
        } else {
            None
        };
        match problem {
            Some(reason) => problems.push(format!("{name}：{reason}")),
            None => accepted.push(file.clone()),
        }
    }
    (accepted, problems)
}

/// 文件进入上传队列时就过滤非法项，并把原因即时反馈给用户，
/// 不用等到点「开始上传」才发现格式或体积问题。
fn enqueue_upload_files(
    mut queue: Signal<Vec<dioxus::html::FileData>>,
    mut rejected: Signal<Vec<String>>,
    files: Vec<dioxus::html::FileData>,
) {
    let (accepted, problems) = split_uploadable(&files);
    if !problems.is_empty() {
        let mut seen = rejected.write();
        for problem in problems {
            if !seen.contains(&problem) {
                seen.push(problem);
            }
        }
    }
    let mut next = queue.write();
    for file in accepted {
        let dup = next.iter().any(|f| f.name() == file.name() && f.size() == file.size());
        if !dup {
            next.push(file);
        }
    }
}

/// 统计每个系列的作品数，顺序与首页 tab 一致（作品排序中的首次出现）。
fn series_counts(works: &[Work]) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = Vec::new();
    for w in works {
        let name = w.series.trim();
        if name.is_empty() { continue; }
        if let Some(entry) = out.iter_mut().find(|(n, _)| n.as_str() == name) {
            entry.1 += 1;
        } else {
            out.push((name.to_string(), 1));
        }
    }
    out
}

/// 共享的文件处理：选择框与拖拽区都走这里，标题默认取文件名（去掉扩展名）。
/// 每个文件都通过统一上传器发送（原始二进制 + 真实字节进度），
/// 视频随后读取时长、抓取首帧，最后一次性写入作品集。
/// 单个文件失败不会阻断后续文件；用户取消时不写入任何作品。
async fn upload_and_commit(
    files: Vec<dioxus::html::FileData>,
    mut status: Signal<UploadStatus>,
    cfg: UploadConfig,
    mut err: Signal<Option<String>>,
    mut big_hint: Signal<Option<String>>,
    series: String,
    handle: UploadHandle,
) -> UploadOutcome {
    if files.is_empty() {
        return UploadOutcome::empty();
    }
    handle.reset();
    err.set(None);
    let (files, mut problems) = split_uploadable(&files);
    if files.is_empty() {
        err.set(Some(format!(
            "没有可上传的文件：{}",
            problems.join("；")
        )));
        return UploadOutcome { added: 0, problems, cancelled: false };
    }
    // 超过 200MB 给温和提醒：技术上能传，但压缩后首页加载快得多。
    let biggest = files.iter().map(|f| f.size()).max().unwrap_or(0);
    big_hint.set(if biggest > 200 * 1024 * 1024 {
        Some(format!(
            "检测到单个文件 {:.0} MB。可上传，但建议先用 H.264 压到 150 MB 以内，首页加载会快很多。",
            biggest as f64 / 1024.0 / 1024.0
        ))
    } else {
        None
    });

    let file_count = files.len();
    let total_bytes: u64 = files.iter().map(|f| f.size()).sum();
    status.set(UploadStatus::start(file_count, total_bytes));
    let mut sent = 0u64;
    let mut ready = Vec::new();

    for (i, file) in files.into_iter().enumerate() {
        if handle.is_cancelled() {
            break;
        }
        let name = file.name();
        let size = file.size();
        let path =
            match upload::upload_one(&file, status, cfg, sent, total_bytes, i + 1, file_count, handle.clone()).await
            {
                Ok(p) => p,
                Err(e) if e == upload::UPLOAD_CANCELLED => break,
                Err(e) => {
                    problems.push(format!("{name}：{e}"));
                    continue;
                }
            };
        sent += size;

        let title = name
            .rsplit_once('.')
            .map(|(s, _)| s.to_string())
            .unwrap_or_else(|| name.clone());
        let lower = name.to_ascii_lowercase();
        let is_video = lower.ends_with(".mp4")
            || lower.ends_with(".webm")
            || lower.ends_with(".ogg")
            || lower.ends_with(".m4v");
        if handle.is_cancelled() {
            break;
        }
        // 一次解码拿到时长与首帧封面，避免同一视频加载两遍。
        // image 永远写图片（真实首帧或占位图），s3_key 才是视频源。
        let (duration, cover) = if is_video {
            if !handle.is_cancelled() {
                let mut st = status();
                st.set_phase(format!("{name}（读取时长 / 生成封面）"));
                st.current = name.clone();
                status.set(st);
            }
            let (duration, mut cover) = probe_video_and_poster(&path, &title).await;
            if cover.is_empty() {
                cover = "assets/img/video_commercial_studio.jpg".into();
            }
            (duration, cover)
        } else {
            ("—".into(), path.clone())
        };
        if handle.is_cancelled() {
            break;
        }
        ready.push(Work {
            id: 0,
            title: title.clone(),
            full_title: title,
            media_type: if is_video { "video" } else { "photo" }.into(),
            category: String::new(),
            series: series.trim().to_string(),
            year: String::new(),
            duration,
            specs: String::new(),
            desc: String::new(),
            // image 永远是图片（真实首帧或占位图），s3_key 才是视频源。
            image: cover,
            images: if is_video { String::new() } else { path.clone() },
            s3_key: path,
            video_optimized: String::new(),
            transcode_status: String::new(),
            featured: true,
            sort_order: 999,
        });
    }

    // 用户取消时，已经上传到服务器的文件不写入作品集，留给孤儿文件清理任务处理。
    if handle.is_cancelled() {
        let mut st = status();
        st.mark_cancelled();
        status.set(st);
        return UploadOutcome { added: 0, problems, cancelled: true };
    }

    // 处理完直接入库，不再需要用户二次点「保存」。
    let added = ready.len();
    if added > 0 {
        let mut st = status();
        st.set_phase("正在写入作品集");
        status.set(st);
        match bulk_create_works(ready).await {
            Ok(_) => {}
            Err(e) => {
                problems.push(format!("写入作品集失败：{e}"));
            }
        }
    }

    if problems.is_empty() && added > 0 {
        let mut st = status();
        st.finish();
        status.set(st);
    } else {
        if !problems.is_empty() {
            err.set(Some(format!(
                "{} 个文件未加入作品集：{}",
                problems.len(),
                problems.join("；")
            )));
        }
        let mut st = status();
        st.active = false;
        st.failed = added == 0;
        st.phase = if added > 0 { "部分文件已加入作品集" } else { "没有文件加入作品集" }.into();
        status.set(st);
    }
    UploadOutcome { added, problems, cancelled: false }
}

#[component]
fn EditWorkModal(
    work: Shared<Work>,
    upload_cfg: UploadConfig,
    on_close: EventHandler<()>,
    on_saved: EventHandler<()>,
    on_dirty: EventHandler<bool>,
) -> Element {
    let mut title = use_signal(|| work.title.clone());
    let mut full_title = use_signal(|| work.full_title.clone());
    let mut series = use_signal(|| work.series.clone());
    let mut desc = use_signal(|| work.desc.clone());
    let mut image = use_signal(|| work.image.clone());
    let images = use_signal(|| work.images.clone());
    let mut err = use_signal(|| None::<String>);
    let mut validation = use_signal(EditValidation::default);
    let mut confirm_close = use_signal(|| false);
    let upload_status = use_signal(UploadStatus::default);
    let busy = upload_status.read().active;

    // 与打开时的作品快照比较，驱动后台的未保存守卫。
    let original = work.clone();
    let dirty = title() != original.title
        || full_title() != original.full_title
        || series() != original.series
        || desc() != original.desc
        || image() != original.image
        || images() != original.images;
    use_effect(move || {
        let dirty = title() != original.title
            || full_title() != original.full_title
            || series() != original.series
            || desc() != original.desc
            || image() != original.image
            || images() != original.images;
        on_dirty.call(dirty);
    });

    // 抽屉打开后把焦点交给第一个可编辑字段，Tab 由页面级监听限制在抽屉内。
    use_effect(move || {
        let _ = dioxus::document::eval(
            r#"requestAnimationFrame(()=>{const el=document.querySelector('[data-mh-drawer] input:not([disabled])'); if(el) el.focus();})"#,
        );
    });

    // 用户重新编辑字段后清掉上一次的校验提示，避免旧错误一直挂着。
    use_effect(move || {
        let _ = (title(), series(), image(), images());
        // 用 peek 避免把校验信号登记为依赖，否则一写入错误就会立刻被自己清掉。
        if validation.peek().has_errors() {
            validation.set(EditValidation::default());
        }
    });

    let textarea_class = "w-full rounded border border-light-outline-variant bg-light-surface text-light-on-surface font-body text-body-md px-gutter-md py-gutter-sm focus:border-light-primary outline-none";
    let validation_now = validation();
    let photo_count = parse_paths(&images.read()).len();
    let media_label = if work.media_type == "video" { "视频作品" } else { "照片作品" };

    rsx! {
        div { class: "fixed inset-0 z-50 bg-light-on-surface/60 flex justify-end",
            // 点击遮罩：有未保存修改时先确认，避免误关丢内容。
            onclick: move |_| {
                if busy { return; }
                if dirty { confirm_close.set(true); } else { on_close.call(()); }
            },
            div {
                "data-mh-drawer": true,
                class: "mh-drawer-in w-full sm:w-[min(1100px,94vw)] h-full bg-light-surface-container-lowest border-l border-light-outline-variant flex flex-col shadow-2xl overflow-hidden",
                onclick: move |e: Event<MouseData>| e.stop_propagation(),

                // 固定顶部：标题与作品状态始终可见。
                div { class: "shrink-0 flex items-center justify-between gap-gutter-sm px-gutter-md sm:px-gutter-lg py-gutter-sm border-b border-light-outline-variant bg-light-surface-container-lowest",
                    div { class: "flex items-center gap-gutter-sm min-w-0",
                        div { class: "flex flex-col min-w-0",
                            h3 { class: "font-title text-title-md truncate", "编辑素材" }
                            p { class: "font-label text-label-sm text-light-on-surface-variant truncate", "{media_label} · {photo_count} 张照片" }
                        }
                        if dirty {
                            span { class: "shrink-0 px-gutter-xs py-0.5 rounded bg-light-secondary-container text-light-on-secondary-container font-label text-label-sm", "未保存" }
                        }
                    }
                    div { class: "flex items-center gap-gutter-xs",
                        a {
                            href: crate::pages::showcase::asset(""),
                            target: "_blank",
                            rel: "noopener",
                            class: "hidden sm:inline-flex items-center gap-gutter-xs px-gutter-sm py-gutter-xs rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-primary font-body text-label-sm",
                            {icon(Icon::Visibility, "w-4 h-4")}
                            "预览"
                        }
                        button {
                            "data-mh-esc-close": true,
                            class: "p-gutter-xs rounded text-light-on-surface-variant hover:text-light-on-surface disabled:opacity-40",
                            disabled: busy,
                            title: if busy { "上传中，完成前不能关闭" } else { "关闭" },
                            onclick: move |_| {
                                if busy { return; }
                                if dirty { confirm_close.set(true); } else { on_close.call(()); }
                            },
                            {icon(Icon::Close, "w-5 h-5")}
                        }
                    }
                }

                form { class: "flex-1 min-h-0 flex flex-col", onsubmit: move |e| {
                    e.prevent_default();
                    if upload_status.read().active { return; }
                    let group = parse_paths(&images.read());
                    let cover = match group.first() {
                        Some(path) => path.clone(),
                        None => image(),
                    };
                    let name = title();
                    let long_name = full_title();
                    let check = validate_edit_fields(&name, &series(), &cover);
                    if check.has_errors() {
                        validation.set(check);
                        return;
                    }
                    validation.set(EditValidation::default());
                    let updated = Work {
                        title: name.clone(),
                        full_title: if long_name.trim().is_empty() { name } else { long_name },
                        series: series().trim().to_string(),
                        desc: desc(),
                        image: cover,
                        images: group.join("\n"),
                        ..(*work).clone()
                    };
                    spawn(async move {
                        match update_work(updated).await {
                            Ok(_) => on_saved.call(()),
                            Err(e) => err.set(Some(e.to_string())),
                        }
                    });
                },

                    // 双栏主体：左基础信息，右照片分组；各自滚动区域由外层统一控制。
                    div { class: "flex-1 min-h-0 overflow-y-auto px-gutter-md sm:px-gutter-lg py-gutter-md",
                        div { class: "grid grid-cols-1 lg:grid-cols-[minmax(0,320px)_minmax(0,1fr)] gap-gutter-lg items-start",
                            div { class: "flex flex-col gap-gutter-md min-w-0",
                                div { class: "rounded-lg border border-light-outline-variant bg-light-surface-container-lowest p-gutter-md flex flex-col gap-gutter-md",
                                    div { class: "pb-gutter-xs border-b border-light-outline-variant",
                                        h4 { class: "font-title text-title-md", "基本信息" }
                                        span { class: "font-label text-label-sm text-light-on-surface-variant", "卡片与详情页共用" }
                                    }
                                    Field { label: "作品名称", value: title(), on_input: move |v| title.set(v) }
                                    if let Some(e) = validation_now.title.as_deref() {
                                        p { class: "font-body text-label-sm text-light-error", "{e}" }
                                    }
                                    Field { label: "完整名称（弹窗标题，可留空）", value: full_title(), on_input: move |v| full_title.set(v) }
                                    Field { label: "系列 / 合集（可选）", value: series(), on_input: move |v| series.set(v) }
                                    if let Some(e) = validation_now.series.as_deref() {
                                        p { class: "font-body text-label-sm text-light-error", "{e}" }
                                    }
                                    p { class: "font-body text-label-sm text-light-on-surface-variant", "同系列的图片或视频会在首页归为一组；留空则归入「其他照片 / 其他视频」。" }
                                    label { class: "flex flex-col gap-gutter-xs",
                                        span { class: "font-label text-label-sm text-light-on-surface-variant", "作品介绍" }
                                        textarea {
                                            rows: 4,
                                            class: textarea_class,
                                            placeholder: "一句话介绍这件作品",
                                            value: desc(),
                                            oninput: move |e| desc.set(e.value()),
                                        }
                                    }
                                }

                                div { class: "rounded-lg border border-light-outline-variant bg-light-surface-container-low p-gutter-md flex flex-col gap-gutter-sm",
                                    div { class: "pb-gutter-xs border-b border-light-outline-variant",
                                        h4 { class: "font-title text-title-md", "封面" }
                                        span { class: "font-label text-label-sm text-light-on-surface-variant", "照片组非空时自动使用第一张" }
                                    }
                                    if work.media_type == "video" {
                                        Field { label: "封面图路径", value: image(), on_input: move |v| image.set(v) }
                                    } else {
                                        div { class: "aspect-[4/3] rounded overflow-hidden border border-light-outline-variant bg-light-surface-container",
                                            img {
                                                src: crate::pages::showcase::thumb(&image(), 960),
                                                srcset: crate::pages::showcase::thumb_srcset(&image()),
                                                sizes: "(min-width: 1024px) 300px, 90vw",
                                                alt: "当前封面",
                                                loading: "lazy",
                                                decoding: "async",
                                                class: "w-full h-full object-contain",
                                            }
                                        }
                                        p { class: "font-label text-label-sm text-light-on-surface-variant truncate", title: "{image()}", "{image()}" }
                                    }
                                    if let Some(e) = validation_now.cover.as_deref() {
                                        p { class: "font-body text-label-sm text-light-error", "{e}" }
                                    }
                                    p { class: "font-label text-label-sm text-light-on-surface-variant", "存储路径与媒体类型在添加素材时自动生成，无需手动维护。" }
                                }
                            }

                            // 照片分组：保留联系表与拖拽排序，在宽屏下获得更多空间。
                            div { class: "min-w-0",
                                ImageGroupEditor {
                                    images,
                                    cover: image,
                                    upload_cfg,
                                    status: upload_status,
                                }
                            }
                        }
                    }

                    // 固定底部：错误、上传状态与保存操作始终可见。
                    div { class: "shrink-0 flex flex-wrap items-center justify-end gap-gutter-sm px-gutter-md sm:px-gutter-lg py-gutter-sm border-t border-light-outline-variant bg-light-surface-container-lowest",
                        if upload_status.read().active {
                            span { class: "font-label text-label-sm text-light-on-surface-variant mr-auto", "照片上传中，完成前请勿关闭弹窗" }
                        } else if let Some(e) = err() {
                            span { class: "font-body text-body-md text-light-error mr-auto", "{e}" }
                        } else if dirty {
                            span { class: "font-label text-label-sm text-light-secondary mr-auto", "有未保存的修改" }
                        } else {
                            span { class: "font-label text-label-sm text-light-on-surface-variant mr-auto", "所有修改已保存" }
                        }
                        button {
                            r#type: "button",
                            disabled: busy,
                            class: "px-gutter-md py-gutter-xs rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-on-surface font-body text-label-lg disabled:opacity-40",
                            onclick: move |_| {
                                if upload_status.read().active { return; }
                                if dirty { confirm_close.set(true); } else { on_close.call(()); }
                            },
                            "取消"
                        }
                        button {
                            r#type: "submit",
                            disabled: busy || !dirty,
                            class: "px-gutter-md py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg hover:bg-light-primary-container disabled:opacity-40 disabled:cursor-not-allowed",
                            "保存修改"
                        }
                    }
                }
            }

            if confirm_close() {
                ConfirmDialog {
                    title: "放弃未保存的修改？",
                    message: "关闭后，本次编辑的内容会丢失。".to_string(),
                    confirm_label: "放弃修改",
                    on_confirm: move |_| {
                        confirm_close.set(false);
                        on_close.call(());
                    },
                    on_cancel: move |_| confirm_close.set(false),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_paths, validate_edit_fields};

    #[test]
    fn parse_paths_trims_and_deduplicates() {
        let raw = " uploads/a.jpg \n\nassets/b.jpg\nuploads/a.jpg\n  \nhttps://x.test/c.png";
        assert_eq!(
            parse_paths(raw),
            vec![
                "uploads/a.jpg".to_string(),
                "assets/b.jpg".to_string(),
                "https://x.test/c.png".to_string(),
            ]
        );
    }

    #[test]
    fn edit_validation_rejects_missing_title_and_bad_cover() {
        let bad = validate_edit_fields("  ", "系列", "some random text");
        assert!(bad.title.is_some());
        assert!(bad.cover.is_some());
        assert!(bad.series.is_none());

        let long_series = "字".repeat(41);
        let bad_series = validate_edit_fields("标题", &long_series, "uploads/a.jpg");
        assert!(bad_series.series.is_some());

        let ok = validate_edit_fields("标题", "系列", "assets/img/a.jpg");
        assert!(!ok.has_errors());
    }
}
