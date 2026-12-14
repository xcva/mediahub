//! 后台管理页：作品管理 / 基础信息 / 展示设置 / S3 配置。
//! 数据全部落 SQLite，修改实时反映到公开页。
use crate::api::{
    bulk_create_works, bulk_delete_works, bulk_set_featured, check_auth, cleanup_upload_chunks,
    create_work, delete_work, get_settings, list_works, logout, save_settings,
    set_work_featured, storage_status, update_work, upload_asset,
};
use crate::components::{icon, BadgeLabel, BadgeTone, Icon};
use crate::models::Work;
use crate::upload::{self, fmt_bytes, fmt_eta, fmt_speed, UploadConfig, UploadStatus};
use dioxus::html::HasFileData;
use dioxus::prelude::*;
use std::collections::{HashMap, HashSet};

use crate::pages::Route;

fn parse_paths(raw: &str) -> Vec<String> {
    raw.lines()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn join_paths(paths: &[String]) -> String {
    paths.join("\n")
}

fn short_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

#[derive(Clone, Copy, PartialEq)]
enum Panel { Works, Profile, Display, Storage }

#[component]
pub fn AdminPage() -> Element {
    let nav = navigator();
    let mut authed = use_signal(|| None::<bool>);
    let mut panel = use_signal(|| Panel::Works);
    let mut filter = use_signal(|| "all".to_string());
    let mut show_add = use_signal(|| false);
    let mut editing = use_signal(|| None::<Work>);
    let mut works = use_server_future(|| list_works(false))?;
    let mut settings = use_server_future(|| get_settings())?;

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

    let all: Vec<Work> = works().and_then(|r| r.as_ref().ok().cloned()).unwrap_or_default();
    let cfg: HashMap<String, String> = settings()
        .and_then(|r| r.as_ref().ok().cloned())
        .unwrap_or_default();
    let filtered: Vec<&Work> = all.iter()
        .filter(|w| filter() == "all" || w.media_type == filter())
        .collect();
    let video_count = all.iter().filter(|w| w.media_type == "video").count();
    let photo_count = all.iter().filter(|w| w.media_type == "photo").count();
    let featured_count = all.iter().filter(|w| w.featured).count();
    let avatar = cfg.get("avatar").cloned().unwrap_or_else(|| "assets/img/avatar.jpg".into());
    // 后台保存头像后 settings 会重新拉取；这里读取信号本身，图标即时同步。
    let icon_settings = settings;
    use_effect(move || {
        let icon = icon_settings()
            .and_then(|r| r.as_ref().ok().cloned())
            .and_then(|cfg| cfg.get("avatar").cloned())
            .unwrap_or_else(|| "assets/img/avatar.jpg".to_string());
        crate::pages::showcase::sync_favicon(&icon);
    });
    let owner = cfg.get("display_name").cloned().unwrap_or_else(|| "YourName".into());
    let page_title = format!("{} 的作品集", owner);
    // 上传参数来自后台「存储与上传」，所有入口共用，避免各处行为不一致。
    let upload_cfg = UploadConfig::from_settings(&cfg);

    // 徽章显示实际存储后端，不再展示误导性的「S3 已启用/已连接」：
    // 本地存储是真实可用的默认方式；S3 仅配置占位、上传对接未实现。
    let backend = cfg.get("storage_backend").cloned().unwrap_or_else(|| "local".into());
    // key 随后端变化，强制 StoragePanel 重建以重新读取 cfg（避免本地状态缓存与数据库不一致）。
    let storage_key = format!("storage-{backend}");
    let (s3_status, s3_tone) = if backend == "local" {
        ("本地存储 · 可用".to_string(), BadgeTone::Primary)
    } else {
        ("S3 未接入 · 请切回本地".to_string(), BadgeTone::Secondary)
    };

    rsx! {
        document::Title { "{page_title}" }
        div { class: "min-h-screen w-full flex flex-col lg:flex-row bg-light-surface text-light-on-surface font-body antialiased",
            // Sidebar
            aside { class: "w-full lg:w-64 shrink-0 bg-light-surface-container-lowest border-b lg:border-b-0 lg:border-r border-light-outline-variant flex flex-col justify-between",
                div { class: "p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-lg",
                    div { class: "flex items-center gap-gutter-sm pb-gutter-md border-b border-light-outline-variant",
                        div { class: "w-9 h-9 rounded-full overflow-hidden border border-light-outline-variant shrink-0 bg-light-surface-container",
                            img { src: crate::pages::showcase::asset(&avatar), alt: "头像", class: "w-full h-full object-cover object-top scale-110 origin-top" }
                        }
                        div { class: "flex flex-col",
                            span { class: "font-title text-title-md", "{cfg.get(\"display_name\").cloned().unwrap_or_else(|| \"YourName\".into())} · 后台" }
                            span { class: "font-label text-label-sm text-light-on-surface-variant", "作品集管理与设置" }
                        }
                    }
                    nav { class: "flex lg:flex-col gap-gutter-xs overflow-x-auto", "aria-label": "后台设置导航",
                        NavBtn { label: "作品管理", ico: Icon::PhotoLibrary, active: panel() == Panel::Works, onclick: move |_| panel.set(Panel::Works) }
                        NavBtn { label: "基础信息", ico: Icon::Badge, active: panel() == Panel::Profile, onclick: move |_| panel.set(Panel::Profile) }
                        NavBtn { label: "展示设置", ico: Icon::Tune, active: panel() == Panel::Display, onclick: move |_| panel.set(Panel::Display) }
                        NavBtn { label: "存储与上传", ico: Icon::CloudUpload, active: panel() == Panel::Storage, onclick: move |_| panel.set(Panel::Storage) }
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
                        span { class: "px-gutter-sm py-gutter-xs rounded bg-light-surface-container text-light-on-surface-variant font-label text-label-sm", "首页已精选 {featured_count} / {all.len()} 项" }
                    }
                    div { class: "flex items-center gap-gutter-sm",
                        a {
                            href: crate::pages::showcase::asset(""),
                            class: "lg:hidden inline-flex items-center gap-gutter-xs px-gutter-sm py-gutter-xs rounded border border-light-outline-variant bg-light-surface-container-low text-light-on-surface font-body text-label-lg",
                            {icon(Icon::Visibility, "w-5 h-5")}
                            span { "预览作品集" }
                        }
                        button {
                            class: "inline-flex items-center justify-center gap-gutter-xs px-gutter-md py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg hover:bg-light-primary-container transition-colors duration-state-change",
                            onclick: move |_| show_add.set(true),
                            {icon(Icon::Add, "w-5 h-5")}
                            span { "添加作品" }
                        }
                    }
                }

                main { class: "flex-1 p-gutter-md sm:p-gutter-lg max-w-6xl w-full mx-auto flex flex-col gap-gutter-lg",
                    match panel() {
                        Panel::Works => rsx! {
                            WorksPanel {
                                all: all.clone(), filtered: filtered.iter().map(|w| (*w).clone()).collect(),
                                filter: filter(), video_count: video_count, photo_count: photo_count,
                                s3_status: s3_status.clone(), s3_tone: s3_tone,
                                on_filter: move |f: String| filter.set(f),
                                on_edit: move |w: Work| editing.set(Some(w)),
                                on_changed: move |_| works.restart(),
                            }
                        },
                        Panel::Profile => rsx! { ProfilePanel { cfg: cfg.clone(), upload_cfg, on_changed: move |_| settings.restart() } },
                        Panel::Display => rsx! { DisplayPanel { cfg: cfg.clone(), on_changed: move |_| settings.restart() } },
                        Panel::Storage => rsx! { StoragePanel { key: "{storage_key}", cfg: cfg.clone(), on_changed: move |_| settings.restart() } },
                    }
                }
            }
        }

        if show_add() {
            AddWorkModal {
                upload_cfg,
                on_close: move |_| show_add.set(false),
                on_added: move |_| { show_add.set(false); works.restart(); },
            }
        }

        if let Some(work) = editing() {
            EditWorkModal {
                work,
                upload_cfg,
                on_close: move |_| editing.set(None),
                on_saved: move |_| { editing.set(None); works.restart(); },
            }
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
fn UploadProgressCard(status: Signal<UploadStatus>) -> Element {
    let st = status();
    if st.bytes_total == 0 && st.phase.is_empty() {
        return rsx! {};
    }
    let pct = st.percent();
    let bar = if st.failed {
        "h-full rounded-full bg-light-error transition-all duration-state-change"
    } else if !st.active {
        "h-full rounded-full bg-success transition-all duration-state-change"
    } else {
        "h-full rounded-full bg-light-primary transition-all duration-state-change"
    };
    let remaining = st.bytes_total.saturating_sub(st.bytes_done);
    let eta = fmt_eta(remaining, st.speed_bps);
    let speed = fmt_speed(st.speed_bps);
    let title = if st.failed {
        "上传失败".to_string()
    } else if st.active {
        if st.phase.is_empty() { "正在上传".to_string() } else { st.phase.clone() }
    } else {
        "上传完成".to_string()
    };

    rsx! {
        div { class: "flex flex-col gap-gutter-xs rounded-lg border border-light-outline-variant bg-light-surface-container-low p-gutter-md",
            div { class: "flex flex-wrap items-center justify-between gap-gutter-sm",
                div { class: "flex items-center gap-gutter-sm min-w-0",
                    span {
                        class: if st.failed { "inline-block w-2 h-2 rounded-full bg-light-error shrink-0" } else if st.active { "inline-block w-2 h-2 rounded-full bg-light-primary animate-pulse shrink-0" } else { "inline-block w-2 h-2 rounded-full bg-success shrink-0" }
                    }
                    span { class: if st.failed { "font-body text-body-md text-light-error truncate" } else { "font-body text-body-md text-light-on-surface truncate" }, "{title}" }
                    if !st.current.is_empty() {
                        span { class: "font-label text-label-sm text-light-on-surface-variant truncate", "{st.current}" }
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
    saving: bool,
    saved: bool,
    error: Option<String>,
    on_save: EventHandler<()>,
) -> Element {
    rsx! {
        div { class: "pt-gutter-sm flex flex-wrap items-center justify-end gap-gutter-md border-t border-light-outline-variant",
            if saving {
                span { class: "font-body text-body-md text-light-on-surface-variant", "保存中…" }
            } else if let Some(e) = error {
                span { class: "font-body text-body-md text-light-error", "{e}" }
            } else if saved {
                span { class: "mh-flash font-body text-body-md text-light-primary", "已保存" }
            }
            button {
                class: "px-gutter-lg py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg hover:bg-light-primary-container disabled:opacity-60",
                disabled: saving,
                onclick: move |_| on_save.call(()),
                if saving { "保存中…" } else { "{label}" }
            }
        }
    }
}

#[component]
fn WorksPanel(
    all: Vec<Work>,
    filtered: Vec<Work>,
    filter: String,
    video_count: usize,
    photo_count: usize,
    s3_status: String,
    s3_tone: BadgeTone,
    on_filter: EventHandler<String>,
    on_edit: EventHandler<Work>,
    on_changed: EventHandler<()>,
) -> Element {
    let mut selected = use_signal(|| HashSet::<i64>::new());
    let mut confirming_delete = use_signal(|| false);
    let ids: Vec<i64> = filtered.iter().map(|w| w.id).collect();
    let selected_count = selected().len();
    let all_selected = !ids.is_empty() && ids.iter().all(|id| selected().contains(id));
    let ids_for_all = ids.clone();
    let chosen: Vec<i64> = selected().iter().copied().collect();
    // 每个事件闭包都要拥有自己的副本，避免 move 后重复使用同一变量。
    let chosen_featured = chosen.clone();
    let chosen_unfeatured = chosen.clone();
    let chosen_delete = chosen.clone();

    rsx! {
        section { class: "flex flex-col gap-gutter-md",
            div { class: "flex flex-wrap items-center justify-between gap-gutter-md",
                div { class: "flex items-center gap-gutter-sm",
                    FilterBtn { text: format!("全部 ({})", all.len()), active: filter == "all", onclick: move |_| { selected.set(HashSet::new()); on_filter.call("all".into()); } }
                    FilterBtn { text: format!("视频 ({video_count})"), active: filter == "video", onclick: move |_| { selected.set(HashSet::new()); on_filter.call("video".into()); } }
                    FilterBtn { text: format!("照片 ({photo_count})"), active: filter == "photo", onclick: move |_| { selected.set(HashSet::new()); on_filter.call("photo".into()); } }
                }
                BadgeLabel { text: s3_status, tone: s3_tone }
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
                    button {
                        r#type: "button",
                        class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant bg-light-surface-container-lowest font-body text-label-sm text-light-on-surface-variant hover:text-light-primary transition-colors duration-state-change",
                        onclick: move |_| {
                            let ids = chosen_featured.clone();
                            spawn(async move { let _ = bulk_set_featured(ids, true).await; selected.set(HashSet::new()); on_changed.call(()); });
                        },
                        "批量精选"
                    }
                    button {
                        r#type: "button",
                        class: "px-gutter-sm py-gutter-xs rounded border border-light-outline-variant bg-light-surface-container-lowest font-body text-label-sm text-light-on-surface-variant hover:text-light-primary transition-colors duration-state-change",
                        onclick: move |_| {
                            let ids = chosen_unfeatured.clone();
                            spawn(async move { let _ = bulk_set_featured(ids, false).await; selected.set(HashSet::new()); on_changed.call(()); });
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
                                    spawn(async move { let _ = bulk_delete_works(ids).await; selected.set(HashSet::new()); on_changed.call(()); });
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

            div { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg overflow-hidden",
                div { class: "overflow-x-auto",
                    table { class: "w-full text-left border-collapse",
                        thead {
                            tr { class: "border-b border-light-outline-variant bg-light-surface-container-low",
                                th { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md",
                                    input {
                                        r#type: "checkbox",
                                        checked: all_selected,
                                        "aria-label": "全选本页",
                                        oninput: move |e| {
                                            let mut next = selected().clone();
                                            for id in ids_for_all.clone() {
                                                if e.checked() { next.insert(id); } else { next.remove(&id); }
                                            }
                                            selected.set(next);
                                        },
                                    }
                                }
                                th { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md font-label text-label-sm text-light-on-surface-variant", "作品" }
                                th { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md font-label text-label-sm text-light-on-surface-variant", "类型" }
                                th { class: "hidden md:table-cell py-gutter-sm px-gutter-sm sm:px-gutter-md font-label text-label-sm text-light-on-surface-variant", "存储路径" }
                                th { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md font-label text-label-sm text-light-on-surface-variant", "首页展示" }
                                th { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md font-label text-label-sm text-light-on-surface-variant", "操作" }
                            }
                        }
                        tbody { class: "divide-y divide-light-outline-variant",
                            for w in filtered {
                                WorkRow {
                                    checked: selected().contains(&w.id),
                                    work: w,
                                    on_toggle: move |(id, checked): (i64, bool)| {
                                        let mut next = selected().clone();
                                        if checked { next.insert(id); } else { next.remove(&id); }
                                        selected.set(next);
                                    },
                                    on_edit: move |work: Work| on_edit.call(work),
                                    on_changed: move |_| on_changed.call(()),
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
    work: Work,
    checked: bool,
    on_toggle: EventHandler<(i64, bool)>,
    on_edit: EventHandler<Work>,
    on_changed: EventHandler<()>,
) -> Element {
    let mut featured = use_signal(|| work.featured);
    let mut confirming = use_signal(|| false);
    let work_id = work.id;
    let work_for_edit = work.clone();
    let work_effect = work.clone();
    use_effect(move || featured.set(work_effect.featured));
    rsx! {
        tr { class: "hover:bg-light-surface-container-low transition-colors duration-state-change",
            td { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md",
                input {
                    r#type: "checkbox",
                    checked: checked,
                    "aria-label": "选择作品",
                    oninput: move |e| on_toggle.call((work_id, e.checked())),
                }
            }
            td { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md",
                div { class: "flex items-center gap-gutter-md",
                    img { src: crate::pages::showcase::asset(&work.image), alt: "{work.title}", loading: "lazy", decoding: "async", class: "w-14 h-10 sm:w-20 sm:h-12 object-cover rounded border border-light-outline-variant shrink-0 bg-light-surface-container" }
                    span { class: "font-title text-title-md", "{work.title}" }
                }
            }
            td { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md",
                if work.media_type == "video" {
                    BadgeLabel { text: format!("视频 · {}", work.duration), tone: BadgeTone::Primary }
                } else {
                    BadgeLabel { text: "照片 · 高清", tone: BadgeTone::Secondary }
                }
            }
            td { class: "hidden md:table-cell max-w-[16rem] py-gutter-sm px-gutter-sm sm:px-gutter-md font-label text-label-sm text-light-on-surface-variant truncate", "{work.s3_key}" }
            td { class: "py-gutter-sm px-gutter-sm sm:px-gutter-md",
                button {
                    r#type: "button", role: "switch", "aria-checked": featured(),
                    class: if featured() { "relative inline-flex h-6 w-11 items-center rounded-full bg-light-primary transition-colors duration-state-change" } else { "relative inline-flex h-6 w-11 items-center rounded-full bg-light-outline/40 transition-colors duration-state-change" },
                    onclick: move |_| {
                        let next = !featured();
                        let id = work_id;
                        featured.set(next);
                        spawn(async move { let _ = set_work_featured(id, next).await; on_changed.call(()); });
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
                                spawn(async move { let _ = delete_work(id).await; on_changed.call(()); });
                            }, "确认删除"
                        }
                        button { class: "px-gutter-xs sm:px-gutter-sm py-gutter-xs font-body text-label-sm sm:text-label-lg text-light-on-surface-variant whitespace-nowrap", onclick: move |_| confirming.set(false), "取消" }
                    }
                } else {
                    span { class: "inline-flex items-center gap-gutter-xs",
                        button {
                            class: "text-light-on-surface-variant hover:text-light-primary font-body text-label-sm sm:text-label-lg px-gutter-xs sm:px-gutter-sm py-gutter-xs rounded transition-colors duration-state-change whitespace-nowrap",
                            onclick: move |_| on_edit.call(work_for_edit.clone()), "编辑"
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
    cfg: HashMap<String, String>,
    upload_cfg: UploadConfig,
    on_changed: EventHandler<()>,
) -> Element {
    let mut display_name = use_signal(|| cfg.get("display_name").cloned().unwrap_or_default());
    let mut title = use_signal(|| cfg.get("title").cloned().unwrap_or_default());
    let mut phone = use_signal(|| cfg.get("phone").cloned().unwrap_or_default());
    let mut wechat = use_signal(|| cfg.get("wechat").cloned().unwrap_or_default());
    let mut email = use_signal(|| cfg.get("email").cloned().unwrap_or_default());
    let mut avatar = use_signal(|| cfg.get("avatar").cloned().unwrap_or_else(|| "assets/img/avatar.jpg".into()));
    let mut upload_status = use_signal(UploadStatus::default);
    let mut avatar_error = use_signal(|| None::<String>);
    let mut saving = use_signal(|| false);
    let mut saved = use_signal(|| false);
    let mut save_error = use_signal(|| None::<String>);
    let uploading = upload_status().active;
    let default_avatar = "assets/img/avatar.jpg";

    rsx! {
        section { class: "flex flex-col gap-gutter-lg",
            // 头像
            div { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md",
                div { class: "pb-gutter-sm border-b border-light-outline-variant",
                    h2 { class: "font-title text-title-md", "头像" }
                    span { class: "font-body text-body-md text-light-on-surface-variant", "公开页、后台侧栏与浏览器标签图标都会同步更新" }
                }
                div { class: "flex flex-col sm:flex-row items-start gap-gutter-md",
                    div { class: "w-24 h-24 rounded-full overflow-hidden border border-light-outline-variant bg-light-surface-container shrink-0",
                        img { src: crate::pages::showcase::asset(&avatar()), alt: "头像预览", class: "w-full h-full object-cover object-top scale-110 origin-top" }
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
                                        if upload_status().active { return; }
                                        let files = e.files();
                                        if let Some(file) = files.into_iter().next() {
                                            avatar_error.set(None);
                                            saved.set(false);
                                            save_error.set(None);
                                            spawn(async move {
                                                let size = file.size();
                                                match upload::upload_one(&file, upload_status, upload_cfg, 0, size, 1, 1).await {
                                                    Ok(path) => {
                                                        avatar.set(path.clone());
                                                        let mut m = HashMap::new();
                                                        m.insert("avatar".into(), path);
                                                        match save_settings(m).await {
                                                            Ok(_) => {
                                                                let mut st = upload_status();
                                                                st.finish();
                                                                upload_status.set(st);
                                                                on_changed.call(());
                                                            }
                                                            Err(e) => {
                                                                let mut st = upload_status();
                                                                st.failed = true;
                                                                st.active = false;
                                                                upload_status.set(st);
                                                                avatar_error.set(Some(format!("头像已上传，但保存设置失败：{e}")));
                                                            }
                                                        }
                                                    }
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
                        Field { label: "头像路径（assets/、uploads/ 或完整 URL）", value: avatar(), on_input: move |v| avatar.set(v) }
                        p { class: "font-body text-label-sm text-light-on-surface-variant", "支持 jpg / png / webp / gif / avif，单张不超过 12 MB。上传完成后会自动保存。" }
                        UploadProgressCard { status: upload_status }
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

            SaveBar {
                label: "保存基础信息",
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
                    let cb = on_changed;
                    spawn(async move {
                        match save_settings(m).await {
                            Ok(_) => { saved.set(true); cb.call(()); }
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
                class: "rounded border border-light-outline-variant bg-light-surface text-light-on-surface font-body text-body-md px-gutter-md py-gutter-sm focus:border-light-primary focus:ring-light-primary outline-none",
                r#type: "text", value: value,
                oninput: move |e| on_input.call(e.value()),
            }
        }
    }
}

#[component]
fn DisplayPanel(cfg: HashMap<String, String>, on_changed: EventHandler<()>) -> Element {
    let mut columns = use_signal(|| cfg.get("columns").cloned().unwrap_or_else(|| "4".into()));
    let mut show_videos = use_signal(|| cfg.get("show_videos").map(|v| v != "0").unwrap_or(true));
    let mut show_photos = use_signal(|| cfg.get("show_photos").map(|v| v != "0").unwrap_or(true));
    let mut minimal = use_signal(|| cfg.get("minimal_cards").map(|v| v != "0").unwrap_or(true));
    let mut saving = use_signal(|| false);
    let mut saved = use_signal(|| false);
    let mut save_error = use_signal(|| None::<String>);
    rsx! {
        section { class: "flex flex-col gap-gutter-lg",
            div { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md",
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
                                    class: if columns() == c { "px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest text-light-primary shadow-sm font-body text-label-lg" } else { "px-gutter-md py-gutter-xs rounded text-light-on-surface-variant font-body text-label-lg" },
                                    onclick: move |_| { saved.set(false); columns.set(c.to_string()); },
                                    "{c} 列"
                                }
                            }
                        }
                    }
                }
                SwitchRow { title: "显示视频作品区块", desc: "在首页展示 16:9 横版视频卡片", value: show_videos(), on_toggle: move |v| { saved.set(false); show_videos.set(v); } }
                SwitchRow { title: "显示平面摄影区块", desc: "在首页展示 16:10 照片作品卡片", value: show_photos(), on_toggle: move |v| { saved.set(false); show_photos.set(v); } }
                SwitchRow { title: "极简卡片", desc: "隐藏器材与年份说明，只保留作品标题", value: minimal(), on_toggle: move |v| { saved.set(false); minimal.set(v); } }
            }

            SaveBar {
                label: "保存展示设置",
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
                    let cb = on_changed;
                    spawn(async move {
                        match save_settings(m).await {
                            Ok(_) => { saved.set(true); cb.call(()); }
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
        div { class: "flex items-center justify-between gap-gutter-md py-gutter-xs",
            div { class: "flex flex-col",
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
            div { class: "flex flex-col",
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
fn StoragePanel(cfg: HashMap<String, String>, on_changed: EventHandler<()>) -> Element {
    // backend 从 cfg 初始化；切换后父组件 restart settings 刷新 cfg，
    // 调用处用 key=backend 让本组件重建，signal 随之重新读取，保持与数据库一致。
    let backend = cfg.get("storage_backend").cloned().unwrap_or_else(|| "local".into());
    let is_local = backend == "local";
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
    let mut saving = use_signal(|| false);
    let mut saved = use_signal(|| false);
    let mut save_error = use_signal(|| None::<String>);
    let mut switching = use_signal(|| false);
    let mut status = use_signal(|| None::<HashMap<String, String>>);
    let mut loading_status = use_signal(|| false);
    let mut cleaning = use_signal(|| false);
    let mut cleanup_msg = use_signal(|| None::<String>);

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

    let st = status();
    let dir = st.as_ref().and_then(|m| m.get("dir").cloned()).unwrap_or_default();
    let files = st.as_ref().and_then(|m| m.get("files").cloned()).unwrap_or_else(|| "0".into());
    let used = st
        .as_ref()
        .and_then(|m| m.get("bytes").cloned())
        .and_then(|v| v.parse::<u64>().ok())
        .map(fmt_bytes)
        .unwrap_or_else(|| "0 B".into());
    let chunk_files = st
        .as_ref()
        .and_then(|m| m.get("chunk_files").cloned())
        .unwrap_or_else(|| "0".into());
    let chunk_bytes = st
        .as_ref()
        .and_then(|m| m.get("chunk_bytes").cloned())
        .and_then(|v| v.parse::<u64>().ok())
        .map(fmt_bytes)
        .unwrap_or_else(|| "0 B".into());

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
                p { class: "font-body text-label-sm text-light-on-surface-variant", "图片上限 12 MB；视频上限 2 GB。超过 8 MB 的文件自动分片，上传进度按真实字节实时显示。" }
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
                    let cb = on_changed;
                    spawn(async move {
                        match save_settings(m).await {
                            Ok(_) => { saved.set(true); cb.call(()); }
                            Err(e) => save_error.set(Some(format!("保存失败：{e}"))),
                        }
                        saving.set(false);
                    });
                },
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
/// 某一张失败时保留已成功的照片，进度与错误由共享状态展示。
async fn upload_group_files(
    files: Vec<dioxus::html::FileData>,
    images: Signal<String>,
    cover: Signal<String>,
    mut status: Signal<UploadStatus>,
    cfg: UploadConfig,
    mut err: Signal<Option<String>>,
) {
    if files.is_empty() {
        return;
    }
    err.set(None);
    let total: u64 = files.iter().map(|f| f.size()).sum();
    let count = files.len();
    status.set(UploadStatus::start(count, total));
    let mut next = parse_paths(&images());
    let mut sent = 0u64;
    for (i, file) in files.into_iter().enumerate() {
        let size = file.size();
        match upload::upload_one(&file, status, cfg, sent, total, i + 1, count).await {
            Ok(path) => {
                next.push(path);
                sent += size;
                // 每传完一张就回填，用户不用等整批结束才看到结果。
                set_group(images, cover, next.clone());
            }
            Err(e) => {
                err.set(Some(e));
                break;
            }
        }
    }
    if !status().failed {
        let mut st = status();
        st.finish();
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
    // 拖拽排序：记录来源索引与当前悬停目标，用于高亮与放置。
    let mut drag_from = use_signal(|| None::<usize>);
    let mut drag_over = use_signal(|| None::<usize>);
    // 从桌面拖入图片时高亮整个分组区域。
    let mut dragging_file = use_signal(|| false);
    // 点击封面/缩略图打开大图预览，避免在网格里看不清照片。
    let mut preview = use_signal(|| None::<usize>);
    let paths = parse_paths(&images());
    let uploading = status().active;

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
                spawn(async move {
                    upload_group_files(files, images, cover, status, upload_cfg, err).await;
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
                                if status().active { return; }
                                let files = e.files();
                                if files.is_empty() { return; }
                                spawn(async move {
                                    upload_group_files(files, images, cover, status, upload_cfg, err).await;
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
                                        let mut next = parse_paths(&images());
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
                                    src: crate::pages::showcase::asset(path),
                                    alt: "", "aria-hidden": "true",
                                    loading: "lazy", decoding: "async",
                                    class: "absolute inset-0 w-full h-full object-cover scale-110 blur-sm opacity-60 pointer-events-none",
                                }
                                img {
                                    src: crate::pages::showcase::asset(path),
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
                                            let mut next = parse_paths(&images());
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
                                                let mut next = parse_paths(&images());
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
                                            let mut next = parse_paths(&images());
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
                                                let mut next = parse_paths(&images());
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

            UploadProgressCard { status }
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
                            src: crate::pages::showcase::asset(&path),
                            alt: "照片预览",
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
                                            let mut next = parse_paths(&images());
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
    on_close: EventHandler<()>,
    on_added: EventHandler<()>,
) -> Element {
    // tab: 上传文件（默认，选完自动入库）/ 手动录入（按路径填单个作品）
    let mut tab = use_signal(|| "upload");

    // ---- 上传 Tab 状态 ----
    let upload_status = use_signal(UploadStatus::default);
    let upload_err = use_signal(|| None::<String>);
    // 超大文件提醒：不阻止上传，只建议在上传前压缩以加快首页加载。
    let big_hint = use_signal(|| None::<String>);
    let mut dragging = use_signal(|| false);

    // ---- 手动录入 Tab 状态 ----
    let mut m_title = use_signal(|| String::new());
    let mut m_media_type = use_signal(|| "video".to_string());
    let mut m_s3_key = use_signal(|| "videos/new-upload.mp4".to_string());
    let mut m_image = use_signal(|| "assets/img/video_commercial_studio.jpg".to_string());
    let m_images = use_signal(|| String::new());
    let mut manual_err = use_signal(|| None::<String>);
    let group_status = use_signal(UploadStatus::default);

    // 上传中禁止关闭弹窗：组件卸载会取消 Dioxus 的 spawn 任务，
    // 留下写到一半的分片与无法回收的内存。
    let busy = upload_status().active || group_status().active;

    rsx! {
        div { class: "fixed inset-0 z-50 bg-light-on-surface/50 flex items-center justify-center p-gutter-sm sm:p-gutter-lg",
            onclick: move |_| { if !busy { on_close.call(()); } },
            div { class: "w-full max-w-2xl max-h-[90vh] overflow-y-auto bg-light-surface-container-lowest rounded-lg border border-light-outline-variant p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md shadow-xl",
                onclick: move |e: Event<MouseData>| e.stop_propagation(),

                // 标题
                div { class: "flex items-center justify-between pb-gutter-sm border-b border-light-outline-variant",
                    div { class: "flex flex-col",
                        h3 { class: "font-title text-title-md", "添加作品" }
                        p { class: "font-label text-label-sm text-light-on-surface-variant", "上传本地文件一步入库，或手动填写媒体路径" }
                    }
                    button {
                        class: "p-gutter-xs rounded text-light-on-surface-variant hover:text-light-on-surface disabled:opacity-40",
                        disabled: busy,
                        title: if busy { "上传中，完成前不能关闭" } else { "关闭" },
                        onclick: move |_| { if !busy { on_close.call(()); } },
                        {icon(Icon::Close, "w-5 h-5")}
                    }
                }

                // 两个 Tab
                div { class: "flex items-center gap-gutter-xs bg-light-surface-container p-gutter-xs rounded",
                    button {
                        r#type: "button",
                        disabled: busy,
                        class: if tab() == "upload" { "flex-1 px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest text-light-primary shadow-sm font-body text-label-lg disabled:opacity-50" } else { "flex-1 px-gutter-md py-gutter-xs rounded text-light-on-surface-variant font-body text-label-lg disabled:opacity-50" },
                        onclick: move |_| { if !busy { tab.set("upload"); } },
                        "上传文件"
                    }
                    button {
                        r#type: "button",
                        disabled: busy,
                        class: if tab() == "manual" { "flex-1 px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest text-light-primary shadow-sm font-body text-label-lg disabled:opacity-50" } else { "flex-1 px-gutter-md py-gutter-xs rounded text-light-on-surface-variant font-body text-label-lg disabled:opacity-50" },
                        onclick: move |_| { if !busy { tab.set("manual"); } },
                        "手动录入"
                    }
                }

                if tab() == "upload" {
                    // ===== 上传 Tab：选/拖文件后自动处理并入库 =====
                    div { class: "flex flex-col gap-gutter-lg",
                        div { class: "flex flex-col gap-gutter-sm",
                            span { class: "font-label text-label-sm text-light-on-surface-variant", "选择或拖入图片 / 视频（可多选）" }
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
                                    let files = e.files();
                                    spawn(async move {
                                        upload_and_commit(files, upload_status, upload_cfg, upload_err, big_hint, on_added).await;
                                    });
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
                                            let files = e.files();
                                            spawn(async move {
                                                upload_and_commit(files, upload_status, upload_cfg, upload_err, big_hint, on_added).await;
                                            });
                                        },
                                    }
                                }
                            }
                            p { class: "font-body text-label-sm text-light-on-surface-variant",
                                "选择后自动上传并加入作品集，无需再次保存。图片生成照片、视频生成视频并自动抓取封面与时长。"
                            }
                        }
                        UploadProgressCard { status: upload_status }
                        if let Some(h) = big_hint() { p { class: "rounded bg-light-surface-container px-gutter-sm py-gutter-xs text-light-on-surface-variant font-body text-label-sm", "{h}" } }
                        if let Some(e) = upload_err() { p { class: "text-light-error font-body text-body-md", "{e}" } }
                        div { class: "flex items-center justify-between gap-gutter-sm border-t border-light-outline-variant pt-gutter-md",
                            if busy {
                                span { class: "font-label text-label-sm text-light-on-surface-variant", "上传中，完成前请勿关闭弹窗" }
                            } else {
                                span {}
                            }
                            button {
                                r#type: "button",
                                disabled: busy,
                                class: "px-gutter-md py-gutter-xs rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-on-surface font-body text-label-lg disabled:opacity-40",
                                onclick: move |_| { if !busy { on_close.call(()); } },
                                "关闭"
                            }
                        }
                    }
                } else {
                    // ===== 手动录入 Tab：按媒体路径填单个作品 =====
                    form { class: "flex flex-col gap-gutter-lg", onsubmit: move |e| {
                        e.prevent_default();
                        if group_status().active { return; }
                        let t = m_title();
                        let group = parse_paths(&m_images());
                        let cover = group.first().cloned().unwrap_or_else(|| m_image());
                        let w = Work {
                            id: 0, title: t.clone(), full_title: t, media_type: m_media_type(), category: String::new(),
                            year: String::new(), duration: String::new(),
                            specs: "—".into(), desc: "".into(),
                            image: cover, images: group.join("\n"), s3_key: m_s3_key(),
                            featured: true, sort_order: 999,
                        };
                        spawn(async move {
                            match create_work(w).await {
                                Ok(_) => on_added.call(()),
                                Err(e) => manual_err.set(Some(e.to_string())),
                            }
                        });
                    },
                        div { class: "flex flex-col gap-gutter-sm",
                            span { class: "font-label text-label-sm text-light-on-surface-variant", "基础信息" }
                            Field { label: "作品标题", value: m_title(), on_input: move |v| m_title.set(v) }
                            label { class: "flex flex-col gap-gutter-xs",
                                span { class: "font-label text-label-sm text-light-on-surface-variant", "媒体类型" }
                                select { class: "rounded border border-light-outline-variant bg-light-surface text-light-on-surface font-body text-body-md px-gutter-md py-gutter-sm",
                                    value: m_media_type(),
                                    onchange: move |e| {
                                        let t = e.value();
                                        let prefix = if t == "video" { "videos/" } else { "photos/" };
                                        let name = if t == "video" { "new-upload.mp4" } else { "new-upload.jpg" };
                                        m_s3_key.set(format!("{prefix}{name}"));
                                        m_media_type.set(t);
                                    },
                                    option { value: "video", "视频" }
                                    option { value: "photo", "照片" }
                                }
                            }
                        }
                        div { class: "flex flex-col gap-gutter-sm border-t border-light-outline-variant pt-gutter-md",
                            span { class: "font-label text-label-sm text-light-on-surface-variant", "媒体路径" }
                            Field { label: "S3 Object Key / 媒体路径", value: m_s3_key(), on_input: move |v| m_s3_key.set(v) }
                            p { class: "font-body text-label-sm text-light-on-surface-variant", "填写已有的图片/视频路径；本地文件请切到「上传文件」Tab。" }
                        }
                        div { class: "flex flex-col gap-gutter-sm border-t border-light-outline-variant pt-gutter-md",
                            span { class: "font-label text-label-sm text-light-on-surface-variant", "封面与组图" }
                            Field { label: "封面图路径（组图为空时使用）", value: m_image(), on_input: move |v| m_image.set(v) }
                            ImageGroupEditor {
                                images: m_images,
                                cover: m_image,
                                upload_cfg,
                                status: group_status,
                            }
                        }
                        if let Some(e) = manual_err() { p { class: "text-light-error font-body text-body-md", "{e}" } }
                        div { class: "flex flex-wrap items-center justify-end gap-gutter-sm border-t border-light-outline-variant pt-gutter-md",
                            if group_status().active {
                                span { class: "font-label text-label-sm text-light-on-surface-variant mr-auto", "照片上传中，完成后即可添加作品" }
                            }
                            button {
                                r#type: "button",
                                disabled: group_status().active,
                                class: "px-gutter-md py-gutter-xs rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-on-surface font-body text-label-lg disabled:opacity-40",
                                onclick: move |_| { if !group_status().active { on_close.call(()); } },
                                "取消"
                            }
                            button {
                                r#type: "submit",
                                disabled: group_status().active,
                                class: "px-gutter-md py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg disabled:opacity-60",
                                "添加作品"
                            }
                        }
                    }
                }
            }
        }
    }
}

/// 读取已上传视频的真实时长（浏览器解码 metadata），格式化为 mm:ss。
async fn probe_video_duration(path: &str) -> String {
    let url = crate::pages::showcase::asset(path);
    // eval 的返回值要用 .await（join）读取，而不是 recv（recv 是 dioxus.send 的通道）。
    let js = format!(
        "const d=await new Promise(res=>{{const v=document.createElement('video');\
         v.preload='metadata';v.src={:?};\
         v.onloadedmetadata=()=>res(Math.round(v.duration||0));\
         v.onerror=()=>res(0);setTimeout(()=>res(0),5000);}});return d;",
        url
    );
    let value = dioxus::document::eval(&js)
        .await
        .unwrap_or(serde_json::Value::Null);
    let secs = value.as_f64().unwrap_or(0.0);
    let secs = secs.max(0.0) as u64;
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

/// 从已上传的视频抓取一帧生成封面图，返回可给 asset() 用的图片路径。
/// 浏览器侧用 video + canvas 抽首帧，dataURL 的 base64 回传给 wasm，
/// 再走 upload_asset 落盘为真正的 jpg；音频/解码失败则返回空串由调用方兜底。
async fn grab_video_poster(video_path: &str, title: &str) -> Option<String> {
    let url = crate::pages::showcase::asset(video_path);
    let js = format!(
        "const d=await new Promise(res=>{{const v=document.createElement('video');\
         v.muted=true;v.playsInline=true;v.preload='auto';v.src={:?};\
         let done=false;const finish=x=>{{if(!done){{done=true;res(x||'');}}}};\
         v.onloadeddata=()=>{{try{{const t=Math.min(0.1,(v.duration||1)/2);if(v.readyState>=2){{draw();}}\
         else{{v.onseeked=draw;v.currentTime=t;}}}}catch(e){{finish('');}}}};\
         function draw(){{try{{const c=document.createElement('canvas');\
         const w=v.videoWidth||640,h=v.videoHeight||360;c.width=w;c.height=h;\
         c.getContext('2d').drawImage(v,0,0,w,h);finish(c.toDataURL('image/jpeg',0.72).split(',')[1]||'');\
         }}catch(e){{finish('');}}}}\
         v.onerror=()=>finish('');setTimeout(()=>finish(''),6000);}});return d;",
        url
    );
    let value = dioxus::document::eval(&js).await.ok()?;
    let b64 = value.as_str()?;
    if b64.is_empty() {
        return None;
    }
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

/// 共享的文件处理：选择框与拖拽区都走这里，标题默认取文件名（去掉扩展名）。
/// 每个文件都通过统一上传器发送（原始二进制 + 真实字节进度），
/// 视频随后读取时长、抓取首帧，最后一次性写入作品集。
async fn upload_and_commit(
    files: Vec<dioxus::html::FileData>,
    mut status: Signal<UploadStatus>,
    cfg: UploadConfig,
    mut err: Signal<Option<String>>,
    mut big_hint: Signal<Option<String>>,
    on_added: EventHandler<()>,
) {
    if files.is_empty() {
        return;
    }
    err.set(None);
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
        let name = file.name();
        let size = file.size();
        let path =
            match upload::upload_one(&file, status, cfg, sent, total_bytes, i + 1, file_count).await
            {
                Ok(p) => p,
                Err(e) => {
                    err.set(Some(e));
                    break;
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
        let duration = if is_video {
            let mut st = status();
            st.set_phase(format!("{name}（读取时长）"));
            st.current = name.clone();
            status.set(st);
            probe_video_duration(&path).await
        } else {
            "—".into()
        };
        // 视频抓真实首帧作为封面；抓不到就退回一张内置视频占位图，
        // 绝不能把视频路径写进 image（那样 poster 会指向视频文件而失效）。
        let cover = if is_video {
            let mut st = status();
            st.set_phase(format!("{name}（生成封面）"));
            status.set(st);
            grab_video_poster(&path, &title)
                .await
                .unwrap_or_else(|| "assets/img/video_commercial_studio.jpg".into())
        } else {
            path.clone()
        };
        ready.push(Work {
            id: 0,
            title: title.clone(),
            full_title: title,
            media_type: if is_video { "video" } else { "photo" }.into(),
            category: String::new(),
            year: String::new(),
            duration,
            specs: "—".into(),
            desc: String::new(),
            // image 永远是图片（真实首帧或占位图），s3_key 才是视频源。
            image: cover,
            images: if is_video { String::new() } else { path.clone() },
            s3_key: path,
            featured: true,
            sort_order: 999,
        });
    }

    // 处理完直接入库，不再需要用户二次点「保存」。
    if !ready.is_empty() {
        let mut st = status();
        st.set_phase("正在写入作品集");
        status.set(st);
        match bulk_create_works(ready).await {
            Ok(_) => {
                let mut st = status();
                st.finish();
                status.set(st);
                on_added.call(());
                return;
            }
            Err(e) => {
                let mut st = status();
                st.active = false;
                st.failed = true;
                st.phase = "写入作品集失败".into();
                status.set(st);
                err.set(Some(format!("写入作品集失败：{e}")));
            }
        }
    }
    // 没有可入库文件（例如全部为空）时也要结束进度状态。
    if !status().failed {
        let mut st = status();
        st.finish();
        status.set(st);
    }
}

#[component]
fn EditWorkModal(
    work: Work,
    upload_cfg: UploadConfig,
    on_close: EventHandler<()>,
    on_saved: EventHandler<()>,
) -> Element {
    let mut title = use_signal(|| work.title.clone());
    let mut full_title = use_signal(|| work.full_title.clone());
    let mut desc = use_signal(|| work.desc.clone());
    let mut image = use_signal(|| work.image.clone());
    let images = use_signal(|| work.images.clone());
    let mut err = use_signal(|| None::<String>);
    let upload_status = use_signal(UploadStatus::default);

    let textarea_class = "rounded border border-light-outline-variant bg-light-surface text-light-on-surface font-body text-body-md px-gutter-md py-gutter-sm focus:border-light-primary outline-none";
    let busy = upload_status().active;

    rsx! {
        div { class: "fixed inset-0 z-50 bg-light-on-surface/50 flex items-center justify-center p-gutter-sm sm:p-gutter-lg",
            onclick: move |_| { if !busy { on_close.call(()); } },
            div { class: "w-full max-w-2xl max-h-[90vh] overflow-y-auto bg-light-surface-container-lowest rounded-lg border border-light-outline-variant p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md shadow-xl",
                onclick: move |e: Event<MouseData>| e.stop_propagation(),
                div { class: "flex items-center justify-between pb-gutter-sm border-b border-light-outline-variant",
                    div { class: "flex flex-col",
                        h3 { class: "font-title text-title-md", "编辑作品" }
                        p { class: "font-label text-label-sm text-light-on-surface-variant", "修改基础信息与照片分组，保存后立即同步到公开页" }
                    }
                    button {
                        class: "p-gutter-xs rounded text-light-on-surface-variant hover:text-light-on-surface disabled:opacity-40",
                        disabled: busy,
                        title: if busy { "上传中，完成前不能关闭" } else { "关闭" },
                        onclick: move |_| { if !busy { on_close.call(()); } },
                        {icon(Icon::Close, "w-5 h-5")}
                    }
                }
                form { class: "flex flex-col gap-gutter-md", onsubmit: move |e| {
                    e.prevent_default();
                    if upload_status().active { return; }
                    let group = parse_paths(&images());
                    let cover = group.first().cloned().unwrap_or_else(|| image());
                    let name = title();
                    let long_name = full_title();
                    let updated = Work {
                        title: name.clone(),
                        full_title: if long_name.trim().is_empty() { name } else { long_name },
                        desc: desc(),
                        image: cover,
                        images: group.join("\n"),
                        ..work.clone()
                    };
                    spawn(async move {
                        match update_work(updated).await {
                            Ok(_) => on_saved.call(()),
                            Err(e) => err.set(Some(e.to_string())),
                        }
                    });
                },
                    Field { label: "作品名称", value: title(), on_input: move |v| title.set(v) }
                    Field { label: "完整名称（弹窗标题，可留空）", value: full_title(), on_input: move |v| full_title.set(v) }
                    label { class: "flex flex-col gap-gutter-xs",
                        span { class: "font-label text-label-sm text-light-on-surface-variant", "作品介绍" }
                        textarea {
                            rows: 3,
                            class: textarea_class,
                            placeholder: "一句话介绍这件作品",
                            value: desc(),
                            oninput: move |e| desc.set(e.value()),
                        }
                    }
                    Field { label: "封面图路径（组图为空时使用）", value: image(), on_input: move |v| image.set(v) }
                    ImageGroupEditor {
                        images,
                        cover: image,
                        upload_cfg,
                        status: upload_status,
                    }
                    if let Some(e) = err() { p { class: "text-light-error font-body text-body-md", "{e}" } }
                    div { class: "flex flex-wrap items-center justify-end gap-gutter-sm pt-gutter-sm border-t border-light-outline-variant",
                        if upload_status().active {
                            span { class: "font-label text-label-sm text-light-on-surface-variant mr-auto", "照片上传中，完成前请勿关闭弹窗" }
                        }
                        button {
                            r#type: "button",
                            disabled: busy,
                            class: "px-gutter-md py-gutter-xs rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-on-surface font-body text-label-lg disabled:opacity-40",
                            onclick: move |_| { if !upload_status().active { on_close.call(()); } },
                            "取消"
                        }
                        button {
                            r#type: "submit",
                            disabled: busy,
                            class: "px-gutter-md py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg disabled:opacity-60",
                            "保存修改"
                        }
                    }
                }
            }
        }
    }
}
