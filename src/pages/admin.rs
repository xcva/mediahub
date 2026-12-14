//! 后台管理页：作品管理 / 基础信息 / 展示设置 / S3 配置。
//! 数据全部落 SQLite，修改实时反映到公开页。
use crate::api::{
    bulk_create_works, bulk_delete_works, bulk_set_featured, check_auth, create_work, delete_work,
    finalize_upload, get_settings,
    list_works, logout, save_settings, set_work_featured, storage_status, update_work, upload_asset,
    upload_chunk,
};
use crate::components::{icon, BadgeLabel, BadgeTone, Icon};
use crate::models::Work;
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

    // 徽章显示实际存储后端，不再展示误导性的「S3 已启用/已连接」：
    // 本地存储是真实可用的默认方式；S3 仅配置占位、上传对接未实现。
    let backend = cfg.get("storage_backend").cloned().unwrap_or_else(|| "local".into());
    // key 随后端变化，强制 StoragePanel 重建以重新读取 cfg（避免本地状态缓存与数据库不一致）。
    let storage_key = format!("storage-{backend}");
    let (s3_status, s3_tone) = if backend == "local" {
        ("本地存储 · 可用".to_string(), BadgeTone::Primary)
    } else {
        ("S3 模式 · 上传未接入".to_string(), BadgeTone::Secondary)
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
                        NavBtn { label: "存储配置", ico: Icon::CloudUpload, active: panel() == Panel::Storage, onclick: move |_| panel.set(Panel::Storage) }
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
                        h1 { class: "font-headline text-headline-md", match panel() { Panel::Works => "作品管理", Panel::Profile => "基础信息", Panel::Display => "展示设置", Panel::Storage => "存储配置" } }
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
                        Panel::Profile => rsx! { ProfilePanel { cfg: cfg.clone(), on_changed: move |_| settings.restart() } },
                        Panel::Display => rsx! { DisplayPanel { cfg: cfg.clone(), on_changed: move |_| settings.restart() } },
                        Panel::Storage => rsx! { StoragePanel { key: "{storage_key}", cfg: cfg.clone(), on_changed: move |_| settings.restart() } },
                    }
                }
            }
        }

        if show_add() {
            AddWorkModal {
                on_close: move |_| show_add.set(false),
                on_added: move |_| { show_add.set(false); works.restart(); },
            }
        }

        if let Some(work) = editing() {
            EditWorkModal {
                work,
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
fn ProfilePanel(cfg: HashMap<String, String>, on_changed: EventHandler<()>) -> Element {
    let mut display_name = use_signal(|| cfg.get("display_name").cloned().unwrap_or_default());
    let mut title = use_signal(|| cfg.get("title").cloned().unwrap_or_default());
    let mut phone = use_signal(|| cfg.get("phone").cloned().unwrap_or_default());
    let mut wechat = use_signal(|| cfg.get("wechat").cloned().unwrap_or_default());
    let mut email = use_signal(|| cfg.get("email").cloned().unwrap_or_default());
    let mut avatar = use_signal(|| cfg.get("avatar").cloned().unwrap_or_else(|| "assets/img/avatar.jpg".into()));
    let mut saved = use_signal(|| false);
    let mut avatar_uploading = use_signal(|| false);
    let mut avatar_error = use_signal(|| None::<String>);
    rsx! {
        section { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md",
            h2 { class: "font-title text-title-md pb-gutter-sm border-b border-light-outline-variant", "个人名片与联系方式" }
            div { class: "flex flex-col sm:flex-row items-start gap-gutter-md",
                div { class: "w-20 h-20 rounded-full overflow-hidden border border-light-outline-variant bg-light-surface-container shrink-0",
                    img { src: crate::pages::showcase::asset(&avatar()), alt: "头像预览", class: "w-full h-full object-cover object-top scale-110 origin-top" }
                }
                div { class: "flex-1 w-full min-w-0 flex flex-col gap-gutter-sm",
                    label { class: "flex flex-col gap-gutter-xs",
                        span { class: "font-label text-label-sm text-light-on-surface-variant", "上传本地头像" }
                        input {
                            r#type: "file", accept: "image/*",
                            disabled: avatar_uploading(),
                            class: "block w-full text-body-md text-light-on-surface-variant file:mr-gutter-sm file:py-gutter-xs file:px-gutter-sm file:rounded file:border file:border-light-outline-variant file:bg-light-surface-container-low file:text-light-on-surface file:font-body file:text-label-lg hover:file:border-light-primary disabled:opacity-60",
                            onchange: move |e: Event<FormData>| {
                                let files = e.files();
                                if let Some(file) = files.into_iter().next() {
                                    let name = file.name();
                                    avatar_uploading.set(true);
                                    avatar_error.set(None);
                                    spawn(async move {
                                        match file.read_bytes().await {
                                            Ok(bytes) => match upload_asset(name, bytes.to_vec()).await {
                                                Ok(path) => {
                                                    avatar.set(path.clone());
                                                    let mut m = HashMap::new();
                                                    m.insert("avatar".into(), path);
                                                    match save_settings(m).await {
                                                        Ok(_) => { saved.set(true); on_changed.call(()); }
                                                        Err(e) => avatar_error.set(Some(format!("头像已上传，但保存失败：{e}"))),
                                                    }
                                                }
                                                Err(e) => avatar_error.set(Some(e.to_string())),
                                            },
                                            Err(e) => avatar_error.set(Some(format!("读取文件失败：{e}"))),
                                        }
                                        avatar_uploading.set(false);
                                    });
                                }
                            },
                        }
                    }
                    Field { label: "头像路径（assets/、uploads/ 或完整 URL）", value: avatar(), on_input: move |v| avatar.set(v) }
                    p { class: "font-body text-body-md text-light-on-surface-variant", "本地上传的图片保存在数据卷 uploads/ 中；也可手动填写 http(s) URL。" }
                    if avatar_uploading() { p { class: "font-body text-body-md text-light-primary", "正在上传头像…" } }
                    if let Some(e) = avatar_error() { p { class: "font-body text-body-md text-light-error", "{e}" } }
                }
            }
            div { class: "grid grid-cols-1 sm:grid-cols-2 gap-gutter-md",
                Field { label: "展示名称", value: display_name(), on_input: move |v| display_name.set(v) }
                Field { label: "职业头衔", value: title(), on_input: move |v| title.set(v) }
            }
            div { class: "grid grid-cols-1 sm:grid-cols-3 gap-gutter-md",
                Field { label: "手机号码", value: phone(), on_input: move |v| phone.set(v) }
                Field { label: "微信号", value: wechat(), on_input: move |v| wechat.set(v) }
                Field { label: "联系邮箱", value: email(), on_input: move |v| email.set(v) }
            }
            div { class: "pt-gutter-sm flex items-center justify-end gap-gutter-md",
                if saved() { span { class: "mh-flash font-body text-body-md text-light-primary", "已保存基础信息" } }
                button {
                    class: "px-gutter-lg py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg hover:bg-light-primary-container",
                    onclick: move |_| {
                        let mut m = HashMap::new();
                        m.insert("display_name".into(), display_name());
                        m.insert("title".into(), title());
                        m.insert("phone".into(), phone());
                        m.insert("wechat".into(), wechat());
                        m.insert("email".into(), email());
                        m.insert("avatar".into(), avatar());
                        spawn(async move {
                            let _ = save_settings(m).await;
                            saved.set(true);
                            on_changed.call(());
                        });
                    }, "保存设置"
                }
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
    let mut saved = use_signal(|| false);
    rsx! {
        section { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md",
            h2 { class: "font-title text-title-md pb-gutter-sm border-b border-light-outline-variant", "画廊排版与显示控制" }

            ToggleRow {
                title: "桌面端每行展示列数", desc: "控制宽屏网页下视频与照片的横向密度",
                body: rsx! {
                    div { class: "flex items-center gap-gutter-xs bg-light-surface-container p-gutter-xs rounded",
                        for c in ["3", "4"] {
                            button {
                                class: if columns() == c { "px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest text-light-primary shadow-sm font-body text-label-lg" } else { "px-gutter-md py-gutter-xs rounded text-light-on-surface-variant font-body text-label-lg" },
                                onclick: move |_| columns.set(c.to_string()), "{c} 列"
                            }
                        }
                    }
                }
            }
            SwitchRow { title: "显示视频作品区块", desc: "在作品集首页展示 16:9 横版视频卡片", value: show_videos(), on_toggle: move |v| show_videos.set(v) }
            SwitchRow { title: "显示平面摄影区块", desc: "在作品集首页展示 16:10 照片作品卡片", value: show_photos(), on_toggle: move |v| show_photos.set(v) }
            SwitchRow { title: "卡片极简模式", desc: "隐藏参数说明，仅保留标题", value: minimal(), on_toggle: move |v| minimal.set(v) }

            div { class: "pt-gutter-sm flex items-center justify-end gap-gutter-md border-t border-light-outline-variant",
                if saved() { span { class: "mh-flash font-body text-body-md text-light-primary", "排版配置已更新" } }
                button {
                    class: "px-gutter-lg py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg hover:bg-light-primary-container",
                    onclick: move |_| {
                        let mut m = HashMap::new();
                        m.insert("columns".into(), columns());
                        m.insert("show_videos".into(), if show_videos() { "1" } else { "0" }.into());
                        m.insert("show_photos".into(), if show_photos() { "1" } else { "0" }.into());
                        m.insert("minimal_cards".into(), if minimal() { "1" } else { "0" }.into());
                        let cb = on_changed;
                        spawn(async move { let _ = save_settings(m).await; saved.set(true); cb.call(()); });
                    }, "保存并应用"
                }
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

/// 字节数转人类可读（KB/MB/GB）。
fn human_bytes(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else if n < 1024 * 1024 * 1024 {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", n as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

#[component]
fn StoragePanel(cfg: HashMap<String, String>, on_changed: EventHandler<()>) -> Element {
    // backend 从 cfg 初始化；切换后父组件 restart settings 刷新 cfg，
    // 调用处用 key=backend 让本组件重建，signal 随之重新读取，保持与数据库一致。
    let backend = use_signal(|| cfg.get("storage_backend").cloned().unwrap_or_else(|| "local".into()));
    let mut endpoint = use_signal(|| cfg.get("s3_endpoint").cloned().unwrap_or_default());
    let mut bucket = use_signal(|| cfg.get("s3_bucket").cloned().unwrap_or_default());
    let mut access_key = use_signal(|| cfg.get("s3_access_key").cloned().unwrap_or_default());
    let mut secret_key = use_signal(|| cfg.get("s3_secret_key").cloned().unwrap_or_default());
    let mut cdn = use_signal(|| cfg.get("s3_cdn_domain").cloned().unwrap_or_default());
    let mut photo_prefix = use_signal(|| cfg.get("s3_photo_prefix").cloned().unwrap_or_default());
    let mut video_prefix = use_signal(|| cfg.get("s3_video_prefix").cloned().unwrap_or_default());
    let mut saved = use_signal(|| false);
    let status = use_signal(|| None::<HashMap<String, String>>);

    // 拉取本地存储真实状态（目录/文件数/占用）。切换后端时重新拉取。
    {
        let refresh = backend;
        let s = status;
        use_effect(move || {
            let _ = refresh();
            let mut sig = s;
            spawn(async move {
                if let Ok(r) = storage_status().await {
                    sig.set(Some(r));
                }
            });
        });
    }

    let is_local = backend() == "local";
    let st = status();
    let dir = st.as_ref().and_then(|m| m.get("dir").cloned()).unwrap_or_default();
    let files = st.as_ref().and_then(|m| m.get("files").cloned()).unwrap_or_default();
    let used = st.as_ref().and_then(|m| m.get("bytes").cloned())
        .and_then(|v| v.parse::<u64>().ok())
        .map(human_bytes)
        .unwrap_or_default();

    rsx! {
        section { class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md",
            div { class: "pb-gutter-sm border-b border-light-outline-variant",
                h2 { class: "font-title text-title-md", "存储配置" }
                span { class: "font-body text-body-md text-light-on-surface-variant", "选择作品文件的保存位置" }
            }

            // 存储方式二选一
            div { class: "grid grid-cols-1 sm:grid-cols-2 gap-gutter-md",
                button {
                    r#type: "button",
                    class: if is_local { "flex flex-col items-start gap-gutter-xs rounded-lg border-2 border-light-primary bg-light-primary-container p-gutter-md text-left" } else { "flex flex-col items-start gap-gutter-xs rounded-lg border border-light-outline-variant bg-light-surface-container-low p-gutter-md text-left hover:border-light-primary" },
                    onclick: move |_| {
                        let cb = on_changed;
                        spawn(async move {
                            // 先写库成功再通知父组件刷新 cfg；UI 只跟随数据库，不提前改本地状态。
                            if save_settings(HashMap::from([("storage_backend".into(), "local".into())])).await.is_ok() {
                                cb.call(());
                            }
                        });
                    },
                    span { class: "font-title text-title-md text-light-on-surface", "本地存储" }
                    span { class: "font-body text-label-sm text-light-on-surface-variant", "文件保存到服务器 uploads 目录，随数据卷持久化。开箱即用。" }
                    span { class: "font-label text-label-sm text-light-primary", if is_local { "● 当前使用" } else { "点击启用" } }
                }
                button {
                    r#type: "button",
                    class: if !is_local { "flex flex-col items-start gap-gutter-xs rounded-lg border-2 border-light-primary bg-light-primary-container p-gutter-md text-left" } else { "flex flex-col items-start gap-gutter-xs rounded-lg border border-light-outline-variant bg-light-surface-container-low p-gutter-md text-left hover:border-light-primary" },
                    onclick: move |_| {
                        let cb = on_changed;
                        spawn(async move {
                            if save_settings(HashMap::from([("storage_backend".into(), "s3".into())])).await.is_ok() {
                                cb.call(());
                            }
                        });
                    },
                    span { class: "font-title text-title-md text-light-on-surface", "S3 对象存储" }
                    span { class: "font-body text-label-sm text-light-on-surface-variant", "AWS S3 / R2 / OSS 兼容协议。配置可保存，上传对接尚未启用。" }
                    span { class: "font-label text-label-sm text-light-primary", if !is_local { "● 当前选择" } else { "点击选择" } }
                }
            }

            if is_local {
                div { class: "flex flex-col gap-gutter-xs rounded-lg bg-light-surface-container-low border border-light-outline-variant p-gutter-md",
                    span { class: "font-label text-label-sm text-light-on-surface-variant", "本地存储状态" }
                    div { class: "flex items-center gap-gutter-sm",
                        span { class: "inline-block w-2 h-2 rounded-full bg-success" }
                        span { class: "font-body text-body-md text-light-on-surface", "可用 · 文件直接保存到服务器" }
                    }
                    p { class: "font-label text-label-sm text-light-on-surface-variant break-all", "目录：{dir}" }
                    div { class: "flex items-center gap-gutter-lg font-label text-label-sm text-light-on-surface-variant",
                        span { "文件 {files} 个" }
                        span { "占用 {used}" }
                    }
                }
            } else {
                div { class: "flex flex-col gap-gutter-md border-t border-light-outline-variant pt-gutter-md",
                    div { class: "grid grid-cols-1 sm:grid-cols-2 gap-gutter-md",
                        Field { label: "Endpoint / 区域节点", value: endpoint(), on_input: move |v| endpoint.set(v) }
                        Field { label: "Bucket 存储桶名称", value: bucket(), on_input: move |v| bucket.set(v) }
                    }
                    div { class: "grid grid-cols-1 sm:grid-cols-2 gap-gutter-md",
                        Field { label: "Access Key ID", value: access_key(), on_input: move |v| access_key.set(v) }
                        Field { label: "Secret Access Key", value: secret_key(), on_input: move |v| secret_key.set(v) }
                    }
                    Field { label: "自定义 CDN / 访问域名", value: cdn(), on_input: move |v| cdn.set(v) }
                    div { class: "grid grid-cols-1 sm:grid-cols-2 gap-gutter-md",
                        Field { label: "照片存储路径前缀", value: photo_prefix(), on_input: move |v| photo_prefix.set(v) }
                        Field { label: "视频存储路径前缀", value: video_prefix(), on_input: move |v| video_prefix.set(v) }
                    }
                }
            }

            div { class: "pt-gutter-sm flex flex-wrap items-center justify-end gap-gutter-md border-t border-light-outline-variant",
                if saved() { span { class: "mh-flash font-body text-body-md text-light-primary", "配置已保存" } }
                button {
                    class: "px-gutter-lg py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg hover:bg-light-primary-container",
                    onclick: move |_| {
                        let mut m = HashMap::new();
                        m.insert("storage_backend".into(), backend());
                        m.insert("s3_endpoint".into(), endpoint());
                        m.insert("s3_bucket".into(), bucket());
                        m.insert("s3_access_key".into(), access_key());
                        m.insert("s3_secret_key".into(), secret_key());
                        m.insert("s3_cdn_domain".into(), cdn());
                        m.insert("s3_photo_prefix".into(), photo_prefix());
                        m.insert("s3_video_prefix".into(), video_prefix());
                        let cb = on_changed;
                        spawn(async move { let _ = save_settings(m).await; saved.set(true); cb.call(()); });
                    }, "保存配置"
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

#[component]
fn ImageGroupEditor(images: Signal<String>, cover: Signal<String>) -> Element {
    let mut uploading = use_signal(|| false);
    let mut err = use_signal(|| None::<String>);
    // 拖拽排序：记录来源索引与当前悬停目标，用于高亮与放置。
    let mut drag_from = use_signal(|| None::<usize>);
    let mut drag_over = use_signal(|| None::<usize>);
    let paths = parse_paths(&images());

    rsx! {
        div { class: "flex flex-col gap-gutter-sm rounded border border-light-outline-variant bg-light-surface-container-lowest p-gutter-sm",
            div { class: "flex flex-wrap items-center justify-between gap-gutter-xs",
                span { class: "font-label text-label-sm text-light-on-surface-variant", "照片分组（{paths.len()} 张 · 第一张为封面）" }
                label { class: "inline-flex items-center gap-gutter-xs px-gutter-sm py-gutter-xs rounded border border-light-outline-variant bg-light-surface text-light-on-surface hover:border-light-primary font-body text-label-lg cursor-pointer",
                    {icon(Icon::Add, "w-4 h-4")}
                    "添加照片"
                    input {
                        r#type: "file", accept: "image/*", multiple: true, class: "sr-only",
                        disabled: uploading(),
                        onchange: move |e: Event<FormData>| {
                            let files = e.files();
                            if files.is_empty() { return; }
                            uploading.set(true);
                            err.set(None);
                            spawn(async move {
                                let mut next = parse_paths(&images());
                                for file in files {
                                    let name = file.name();
                                    match file.read_bytes().await {
                                        Ok(bytes) => match upload_asset(name, bytes.to_vec()).await {
                                            Ok(path) => next.push(path),
                                            Err(e) => { err.set(Some(e.to_string())); break; }
                                        },
                                        Err(e) => { err.set(Some(format!("读取文件失败：{e}"))); break; }
                                    }
                                }
                                set_group(images, cover, next);
                                uploading.set(false);
                            });
                        },
                    }
                }
            }

            if paths.is_empty() {
                p { class: "font-body text-body-md text-light-on-surface-variant", "还没有分组照片。点击「添加照片」上传本地图片，或在下方手动填写图片路径。" }
            } else {
                div { class: "grid grid-cols-3 sm:grid-cols-4 gap-gutter-xs",
                    for (i, path) in paths.iter().enumerate() {
                        div {
                            class: if drag_over() == Some(i) { "relative aspect-video rounded border-2 border-light-primary overflow-hidden bg-light-surface-container cursor-grab opacity-70" } else if i == 0 { "relative aspect-video rounded border-2 border-light-primary overflow-hidden bg-light-surface-container cursor-grab" } else { "relative aspect-video rounded border border-light-outline-variant overflow-hidden bg-light-surface-container cursor-grab" },
                            draggable: true,
                            ondragstart: move |e: DragEvent| {
                                let _ = e.data_transfer().set_data("text/plain", &i.to_string());
                                drag_from.set(Some(i));
                            },
                            ondragover: move |e: DragEvent| {
                                e.prevent_default();
                                drag_over.set(Some(i));
                            },
                            ondragleave: move |_| {
                                if drag_over() == Some(i) { drag_over.set(None); }
                            },
                            ondrop: move |e: DragEvent| {
                                e.prevent_default();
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
                            img { src: crate::pages::showcase::asset(path), alt: short_name(path), loading: "lazy", decoding: "async", class: "w-full h-full object-cover pointer-events-none" }
                            span { class: "absolute left-1 top-1 px-1 rounded bg-light-on-background/70 text-white font-label text-label-sm", "{i + 1}" }
                            if i == 0 {
                                span { class: "absolute right-1 top-1 px-1 rounded bg-light-primary text-light-on-primary font-label text-label-sm", "封面" }
                            }
                            div { class: "absolute inset-x-0 bottom-0 flex items-center justify-center gap-2 bg-gradient-to-t from-black/70 to-transparent pt-4 pb-1",
                                if i > 0 {
                                    button {
                                        r#type: "button", class: "px-1 rounded text-white hover:text-light-primary-container font-label text-label-sm",
                                        title: "设为封面",
                                        onclick: move |_| {
                                            let mut next = parse_paths(&images());
                                            let item = next.remove(i);
                                            next.insert(0, item);
                                            set_group(images, cover, next);
                                        },
                                        "设为封面"
                                    }
                                    button {
                                        r#type: "button", class: "text-2xl leading-none text-white hover:text-light-primary-container",
                                        title: "向前移动",
                                        onclick: move |_| {
                                            let mut next = parse_paths(&images());
                                            next.swap(i, i - 1);
                                            set_group(images, cover, next);
                                        },
                                        "‹"
                                    }
                                }
                                button {
                                    r#type: "button", class: "text-lg leading-none text-white hover:text-light-error-container",
                                    title: "移除这张",
                                    onclick: move |_| {
                                        let mut next = parse_paths(&images());
                                        next.remove(i);
                                        set_group(images, cover, next);
                                    },
                                    "×"
                                }
                                if i + 1 < paths.len() {
                                    button {
                                        r#type: "button", class: "text-2xl leading-none text-white hover:text-light-primary-container",
                                        title: "向后移动",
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
                p { class: "font-label text-label-sm text-light-on-surface-variant", "拖动缩略图可调整顺序；第一张为封面，也可点「设为封面」直接指定。" }
            }

            if uploading() { p { class: "font-body text-body-md text-light-primary", "正在上传照片…" } }
            if let Some(e) = err() { p { class: "font-body text-body-md text-light-error", "{e}" } }
            details { class: "font-body text-body-md",
                summary { class: "cursor-pointer text-light-on-surface-variant", "手动编辑图片路径" }
                textarea {
                    rows: 3,
                    class: "mt-gutter-xs w-full rounded border border-light-outline-variant bg-light-surface text-light-on-surface font-body text-body-md px-gutter-sm py-gutter-xs focus:border-light-primary outline-none",
                    placeholder: "uploads/xxx.jpg\nhttps://example.com/photo.jpg",
                    value: images(),
                    oninput: move |e| set_group(images, cover, parse_paths(&e.value())),
                }
            }
        }
    }
}

#[component]
fn AddWorkModal(on_close: EventHandler<()>, on_added: EventHandler<()>) -> Element {
    // tab: 上传文件（默认，选完自动入库）/ 手动录入（按路径填单个作品）
    let mut tab = use_signal(|| "upload");

    // ---- 上传 Tab 状态 ----
    let uploading = use_signal(|| false);
    let done = use_signal(|| 0usize);
    let total = use_signal(|| 0usize);
    let current = use_signal(|| String::new());
    let upload_err = use_signal(|| None::<String>);
    // 超大文件提醒：不阻止上传，只建议在上传前压缩以加快首页加载。
    let big_hint = use_signal(|| None::<String>);
    let mut dragging = use_signal(|| false);
    // 进度百分比：按已上传字节计算，大文件每个分片都会推进。
    let pct = use_signal(|| 0usize);

    // ---- 手动录入 Tab 状态 ----
    let mut m_title = use_signal(|| String::new());
    let mut m_media_type = use_signal(|| "video".to_string());
    let mut m_s3_key = use_signal(|| "videos/new-upload.mp4".to_string());
    let mut m_image = use_signal(|| "assets/img/video_commercial_studio.jpg".to_string());
    let m_images = use_signal(|| String::new());
    let mut manual_err = use_signal(|| None::<String>);

    rsx! {
        div { class: "fixed inset-0 z-50 bg-light-on-surface/50 flex items-center justify-center p-gutter-sm sm:p-gutter-lg",
            onclick: move |_| on_close.call(()),
            div { class: "w-full max-w-2xl max-h-[90vh] overflow-y-auto bg-light-surface-container-lowest rounded-lg border border-light-outline-variant p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md shadow-xl",
                onclick: move |e: Event<MouseData>| e.stop_propagation(),

                // 标题
                div { class: "flex items-center justify-between pb-gutter-sm border-b border-light-outline-variant",
                    div { class: "flex flex-col",
                        h3 { class: "font-title text-title-md", "添加作品" }
                        p { class: "font-label text-label-sm text-light-on-surface-variant", "上传本地文件一步入库，或手动填写媒体路径" }
                    }
                    button { class: "p-gutter-xs rounded text-light-on-surface-variant hover:text-light-on-surface", onclick: move |_| on_close.call(()), {icon(Icon::Close, "w-5 h-5")} }
                }

                // 两个 Tab
                div { class: "flex items-center gap-gutter-xs bg-light-surface-container p-gutter-xs rounded",
                    button {
                        r#type: "button",
                        class: if tab() == "upload" { "flex-1 px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest text-light-primary shadow-sm font-body text-label-lg" } else { "flex-1 px-gutter-md py-gutter-xs rounded text-light-on-surface-variant font-body text-label-lg" },
                        onclick: move |_| tab.set("upload"),
                        "上传文件"
                    }
                    button {
                        r#type: "button",
                        class: if tab() == "manual" { "flex-1 px-gutter-md py-gutter-xs rounded bg-light-surface-container-lowest text-light-primary shadow-sm font-body text-label-lg" } else { "flex-1 px-gutter-md py-gutter-xs rounded text-light-on-surface-variant font-body text-label-lg" },
                        onclick: move |_| tab.set("manual"),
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
                                ondragover: move |e: DragEvent| { e.prevent_default(); dragging.set(true); },
                                ondragleave: move |_| dragging.set(false),
                                ondrop: move |e: DragEvent| {
                                    e.prevent_default();
                                    dragging.set(false);
                                    let files = e.files();
                                    spawn(async move { upload_and_commit(files, uploading, done, total, current, upload_err, pct, big_hint, on_added).await; });
                                },
                                {icon(Icon::CloudUpload, "w-8 h-8")}
                                p { class: "font-body text-body-md", "把图片或视频拖到这里" }
                                label { class: "inline-flex items-center gap-gutter-xs px-gutter-sm py-gutter-xs rounded border border-light-outline-variant bg-light-surface-container-lowest text-light-on-surface font-body text-label-lg hover:border-light-primary cursor-pointer",
                                    "或点击选择文件"
                                    input {
                                        r#type: "file", accept: "image/*,video/mp4,video/webm,video/ogg,video/m4v", multiple: true, class: "sr-only",
                                        disabled: uploading(),
                                        onchange: move |e: Event<FormData>| {
                                            let files = e.files();
                                            spawn(async move { upload_and_commit(files, uploading, done, total, current, upload_err, pct, big_hint, on_added).await; });
                                        },
                                    }
                                }
                            }
                            p { class: "font-body text-label-sm text-light-on-surface-variant",
                                "选择后自动上传并加入作品集，无需再次保存。图片生成照片、视频生成视频并自动抓取封面与时长。"
                            }
                        }
                        if uploading() {
                            div { class: "flex flex-col gap-gutter-xs",
                                div { class: "flex items-center justify-between gap-gutter-sm",
                                    span { class: "font-body text-body-md text-light-primary", "正在处理 {done()} / {total()} 个文件" }
                                    span { class: "font-label text-label-sm tabular-nums text-light-on-surface-variant", "{pct()}%" }
                                }
                                div { class: "w-full h-1.5 rounded-full bg-light-surface-container overflow-hidden",
                                    div { class: "h-full rounded-full bg-light-primary transition-all duration-state-change", style: "width: {pct()}%" }
                                }
                                if !current().is_empty() {
                                    p { class: "font-label text-label-sm text-light-on-surface-variant truncate", "{current()}" }
                                }
                            }
                        }
                        if let Some(h) = big_hint() { p { class: "rounded bg-light-surface-container px-gutter-sm py-gutter-xs text-light-on-surface-variant font-body text-label-sm", "{h}" } }
                        if let Some(e) = upload_err() { p { class: "text-light-error font-body text-body-md", "{e}" } }
                        div { class: "flex items-center justify-end border-t border-light-outline-variant pt-gutter-md",
                            button { r#type: "button", class: "px-gutter-md py-gutter-xs rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-on-surface font-body text-label-lg", onclick: move |_| on_close.call(()), "关闭" }
                        }
                    }
                } else {
                    // ===== 手动录入 Tab：按媒体路径填单个作品 =====
                    form { class: "flex flex-col gap-gutter-lg", onsubmit: move |e| {
                        e.prevent_default();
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
                            ImageGroupEditor { images: m_images, cover: m_image }
                        }
                        if let Some(e) = manual_err() { p { class: "text-light-error font-body text-body-md", "{e}" } }
                        div { class: "flex items-center justify-end gap-gutter-sm border-t border-light-outline-variant pt-gutter-md",
                            button { r#type: "button", class: "px-gutter-md py-gutter-xs rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-on-surface font-body text-label-lg", onclick: move |_| on_close.call(()), "取消" }
                            button { r#type: "submit", class: "px-gutter-md py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg", "添加作品" }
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

/// 单片大小：8 MB。Cloudflare 免费版单请求体上限约 100 MB，
/// 8 MB 留有充分余量，同时片数不至于过多。
const CHUNK_BYTES: u64 = 8 * 1024 * 1024;

/// 从浏览器 File 中读取 [start, end) 一段字节。
/// 关键：用 File.slice() 只把这一片加载进 wasm，内存峰值 ≈ 单片大小，
/// 不会像 read_bytes() 那样把整个大文件（可能 800MB+）一次性读进内存。
#[cfg(target_arch = "wasm32")]
async fn read_file_chunk(
    file: &dioxus::html::FileData,
    start: u64,
    end: u64,
) -> Result<Vec<u8>, String> {
    let js_file = file
        .inner()
        .downcast_ref::<web_sys::File>()
        .ok_or_else(|| "无法读取浏览器文件对象".to_string())?;
    let blob = js_file
        .slice_with_f64_and_f64(start as f64, end as f64)
        .map_err(|_| "切片文件失败".to_string())?;
    let buf = wasm_bindgen_futures::JsFuture::from(blob.array_buffer())
        .await
        .map_err(|_| "读取文件分片失败".to_string())?;
    Ok(js_sys::Uint8Array::new(&buf).to_vec())
}

/// 服务端渲染编译占位：SSR 不会真正调用上传，仅满足类型检查。
#[cfg(not(target_arch = "wasm32"))]
async fn read_file_chunk(
    _file: &dioxus::html::FileData,
    _start: u64,
    _end: u64,
) -> Result<Vec<u8>, String> {
    Err("分片读取仅支持浏览器".into())
}

/// 大文件流式分片上传：每次只从 File 切 8MB 上传，最后请求服务端按序合并。
/// 内存峰值 ≈ 8MB，可支持到服务端 2GB 上限；请求体只有一片，绕过反代 413。
async fn upload_file_chunked(
    file: &dioxus::html::FileData,
    name: &str,
    upload_id: &str,
    mut current: Signal<String>,
    mut pct: Signal<usize>,
    sent_before: u64,
    total_bytes: u64,
) -> Result<String, String> {
    let size = file.size();
    if size == 0 {
        return Err("文件为空".into());
    }
    let n = ((size + CHUNK_BYTES - 1) / CHUNK_BYTES) as usize;

    current.set(format!("{name}（分片上传中 · 共 {n} 片）"));

    // 并发上传：串行时 100 片 = 100 次网络往返，延迟叠加非常卡。
    // 用 4 路并发把往返压到约 1/4；每片写独立 .part 文件，服务端无需加锁。
    use futures_util::StreamExt;
    const PARALLEL: usize = 4;
    let done_bytes = std::rc::Rc::new(std::cell::Cell::new(0u64));
    let first_err = std::rc::Rc::new(std::cell::RefCell::new(None::<String>));
    let chunks: Vec<usize> = (0..n).collect();
    futures_util::stream::iter(chunks)
        .for_each_concurrent(PARALLEL, |i| {
            let done_bytes = done_bytes.clone();
            let first_err = first_err.clone();
            async move {
                if first_err.borrow().is_some() {
                    return;
                }
                let start = (i as u64) * CHUNK_BYTES;
                let end = std::cmp::min(start + CHUNK_BYTES, size);
                let part = match read_file_chunk(file, start, end).await {
                    Ok(p) => p,
                    Err(e) => {
                        *first_err.borrow_mut() = Some(e);
                        return;
                    }
                };
                if let Err(e) = upload_chunk(upload_id.to_string(), i, n, part).await {
                    *first_err.borrow_mut() = Some(e.to_string());
                    return;
                }
                let sent = done_bytes.get() + (end - start);
                done_bytes.set(sent);
                // 只在百分比真的变化时更新信号，减少 UI 重渲染带来的卡顿。
                if total_bytes > 0 {
                    let next = ((sent_before + sent) * 100 / total_bytes) as usize;
                    if next != pct() {
                        pct.set(next);
                    }
                }
            }
        })
        .await;
    if let Some(e) = first_err.borrow().as_ref() {
        return Err(e.clone());
    }

    current.set(format!("{name}（合并分片）"));
    finalize_upload(upload_id.to_string(), name.to_string(), n)
        .await
        .map_err(|e| e.to_string())
}

/// 共享的文件处理：选择框与拖拽区都走这里，标题默认取文件名（去掉扩展名）。
/// 小文件单请求上传，大文件自动分片；进度按已上传字节推进。
async fn upload_and_commit(
    files: Vec<dioxus::html::FileData>,
    mut uploading: Signal<bool>,
    mut done: Signal<usize>,
    mut total: Signal<usize>,
    mut current: Signal<String>,
    mut err: Signal<Option<String>>,
    mut pct: Signal<usize>,
    mut big_hint: Signal<Option<String>>,
    on_added: EventHandler<()>,
) {
    if files.is_empty() {
        return;
    }
    uploading.set(true);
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
    done.set(0);
    pct.set(0);
    let file_count = files.len();
    total.set(file_count);
    current.set(String::new());

    // 进度按字节计算：大文件的每个分片都会推进进度条。
    let total_bytes: u64 = files.iter().map(|f| f.size()).sum();
    let mut sent_bytes: u64 = 0;
    // 每次批量上传生成随机前缀：既避免不同会话互相覆盖，
    // 也让临时分片目录（位于公开的 uploads 下）不可被猜测访问。
    let stamp = dioxus::document::eval("return (window.crypto && crypto.randomUUID) ? crypto.randomUUID() : ('u' + Date.now().toString(36) + Math.random().toString(36).slice(2));")
        .await
        .ok()
        .and_then(|v| v.as_str().map(|s| s.to_string()))
        .unwrap_or_else(|| "u".into());

    let mut ready = Vec::new();
    for (i, file) in files.into_iter().enumerate() {
        let name = file.name();
        let size = file.size();

        // 超过 8MB 走流式分片：每次只切 8MB 进内存，避免大文件把 wasm 撑爆。
        // 小文件仍用 read_bytes + 单请求上传，路径最短。
        let path = if size > CHUNK_BYTES {
            let upload_id = format!("{stamp}-{i}");
            match upload_file_chunked(
                &file, &name, &upload_id, current, pct, sent_bytes, total_bytes,
            )
            .await
            {
                Ok(p) => {
                    sent_bytes += size;
                    p
                }
                Err(e) => {
                    err.set(Some(e));
                    break;
                }
            }
        } else {
            current.set(format!("{name}（读取中）"));
            let bytes = match file.read_bytes().await {
                Ok(b) if !b.is_empty() => b.to_vec(),
                Ok(_) => {
                    err.set(Some(format!("{name} 是空文件，已跳过")));
                    continue;
                }
                Err(e) => {
                    err.set(Some(format!("读取文件失败：{e}")));
                    break;
                }
            };
            current.set(format!("{name}（上传中）"));
            match upload_asset(name.clone(), bytes).await {
                Ok(p) => {
                    sent_bytes += size;
                    if total_bytes > 0 {
                        pct.set((sent_bytes * 100 / total_bytes) as usize);
                    }
                    p
                }
                Err(e) => {
                    err.set(Some(e.to_string()));
                    break;
                }
            }
        };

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
            current.set(format!("{name}（读取时长）"));
            probe_video_duration(&path).await
        } else {
            "—".into()
        };
        // 视频抓真实首帧作为封面；抓不到就退回一张内置视频占位图，
        // 绝不能把视频路径写进 image（那样 poster 会指向视频文件而失效）。
        let cover = if is_video {
            current.set(format!("{name}（生成封面）"));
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
        done.set(i + 1);
    }

    // 处理完直接入库，不再需要用户二次点「保存」。
    if !ready.is_empty() {
        current.set("正在写入作品集…".into());
        match bulk_create_works(ready).await {
            Ok(_) => {
                pct.set(100);
                on_added.call(());
            }
            Err(e) => err.set(Some(format!("写入作品集失败：{e}"))),
        }
    }
    uploading.set(false);
}

#[component]
fn EditWorkModal(
    work: Work,
    on_close: EventHandler<()>,
    on_saved: EventHandler<()>,
) -> Element {
    let mut title = use_signal(|| work.title.clone());
    let mut full_title = use_signal(|| work.full_title.clone());
    let mut desc = use_signal(|| work.desc.clone());
    let mut image = use_signal(|| work.image.clone());
    let images = use_signal(|| work.images.clone());
    let mut err = use_signal(|| None::<String>);

    let textarea_class = "rounded border border-light-outline-variant bg-light-surface text-light-on-surface font-body text-body-md px-gutter-md py-gutter-sm focus:border-light-primary outline-none";

    rsx! {
        div { class: "fixed inset-0 z-50 bg-light-on-surface/50 flex items-center justify-center p-gutter-sm sm:p-gutter-lg",
            onclick: move |_| on_close.call(()),
            div { class: "w-full max-w-lg max-h-[85vh] overflow-y-auto bg-light-surface-container-lowest rounded-lg border border-light-outline-variant p-gutter-md sm:p-gutter-lg flex flex-col gap-gutter-md shadow-xl",
                onclick: move |e: Event<MouseData>| e.stop_propagation(),
                div { class: "flex items-center justify-between pb-gutter-sm border-b border-light-outline-variant",
                    h3 { class: "font-title text-title-md", "编辑作品" }
                    button { class: "p-gutter-xs rounded text-light-on-surface-variant hover:text-light-on-surface", onclick: move |_| on_close.call(()), {icon(Icon::Close, "w-5 h-5")} }
                }
                form { class: "flex flex-col gap-gutter-md", onsubmit: move |e| {
                    e.prevent_default();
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
                    ImageGroupEditor { images: images, cover: image }
                    if let Some(e) = err() { p { class: "text-light-error font-body text-body-md", "{e}" } }
                    div { class: "flex items-center justify-end gap-gutter-sm pt-gutter-sm",
                        button { r#type: "button", class: "px-gutter-md py-gutter-xs rounded border border-light-outline-variant text-light-on-surface-variant hover:text-light-on-surface font-body text-label-lg", onclick: move |_| on_close.call(()), "取消" }
                        button { r#type: "submit", class: "px-gutter-md py-gutter-xs rounded bg-light-primary text-light-on-primary font-body text-label-lg", "保存修改" }
                    }
                }
            }
        }
    }
}
