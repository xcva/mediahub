//! 共享 UI 组件：内联 SVG 图标（替代 Material Symbols 字体，零外链依赖）。
use dioxus::prelude::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Play, Close, PhotoLibrary, Badge, Tune, CloudUpload,
    Visibility, Add, Lock, Logout, Drag, Search,
}

pub fn icon(name: Icon, class: &str) -> Element {
    let (path, fill) = match name {
        Icon::Play => ("M8 5v14l11-7z", true),
        Icon::Close => ("M19 6.41L17.59 5 12 10.59 6.41 5 5 6.41 10.59 12 5 17.59 6.41 19 12 13.41 17.59 19 19 17.59 13.41 12z", true),
        Icon::PhotoLibrary => ("M22 16V4c0-1.1-.9-2-2-2H8c-1.1 0-2 .9-2 2v12c0 1.1.9 2 2 2h12c1.1 0 2-.9 2-2zM11 12l2.5 3.01L16 11l6 8H4l5-5.5 2 2zM2 6v14c0 1.1.9 2 2 2h14v-2H4V6H2z", true),
        Icon::Badge => ("M20 4H4c-1.1 0-2 .9-2 2v12c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V6c0-1.1-.9-2-2-2zm-8 6c1.66 0 3 1.34 3 3s-1.34 3-3 3-3-1.34-3-3 1.34-3 3-3zm6 8H6v-1c0-2 4-3 6-3s6 1 6 3v1z", true),
        Icon::Tune => ("M3 17v2h6v-2H3zM3 5v2h10V5H3zm10 16v-2h8v-2h-8v-2h-2v6h2zM7 9v2H3v2h4v2h2V9H7zm14 4v-2H11v2h10zm-6-4h2V7h4V5h-4V3h-2v6z", true),
        Icon::CloudUpload => ("M19.35 10.04A7.49 7.49 0 0 0 12 4C9.11 4 6.6 5.64 5.35 8.04A5.994 5.994 0 0 0 0 14c0 3.31 2.69 6 6 6h13c2.76 0 5-2.24 5-5 0-2.64-2.05-4.78-4.65-4.96zM14 13v4h-4v-4H7l5-5 5 5h-3z", true),
        Icon::Visibility => ("M12 4.5C7 4.5 2.73 7.61 1 12c1.73 4.39 6 7.5 11 7.5s9.27-3.11 11-7.5c-1.73-4.39-6-7.5-11-7.5zM12 17c-2.76 0-5-2.24-5-5s2.24-5 5-5 5 2.24 5 5-2.24 5-5 5zm0-8c-1.66 0-3 1.34-3 3s1.34 3 3 3 3-1.34 3-3-1.34-3-3-3z", true),
        Icon::Add => ("M19 13h-6v6h-2v-6H5v-2h6V5h2v6h6v2z", true),
        Icon::Lock => ("M18 8h-1V6c0-2.76-2.24-5-5-5S7 3.24 7 6v2H6c-1.1 0-2 .9-2 2v10c0 1.1.9 2 2 2h12c1.1 0 2-.9 2-2V10c0-1.1-.9-2-2-2zM9 6c0-1.66 1.34-3 3-3s3 1.34 3 3v2H9V6zm3 9c-1.1 0-2-.9-2-2s.9-2 2-2 2 .9 2 2-.9 2-2 2z", true),
        Icon::Logout => ("M17 7l-1.41 1.41L18.17 11H8v2h10.17l-2.58 2.58L17 17l5-5-5-5zM4 5h8V3H4c-1.1 0-2 .9-2 2v14c0 1.1.9 2 2 2h8v-2H4V5z", true),
        Icon::Drag => ("M11 18c0 1.1-.9 2-2 2s-2-.9-2-2 .9-2 2-2 2 .9 2 2zm-2-8c-1.1 0-2 .9-2 2s.9 2 2 2 2-.9 2-2-.9-2-2-2zm0-6c-1.1 0-2 .9-2 2s.9 2 2 2 2-.9 2-2-.9-2-2-2zm6 4c1.1 0 2-.9 2-2s-.9-2-2-2-2 .9-2 2 .9 2 2 2zm0 2c-1.1 0-2 .9-2 2s.9 2 2 2 2-.9 2-2-.9-2-2-2zm0 6c-1.1 0-2 .9-2 2s.9 2 2 2 2-.9 2-2-.9-2-2-2z", true),
        Icon::Search => ("M15.5 14h-.79l-.28-.27A6.471 6.471 0 0 0 16 9.5 6.5 6.5 0 1 0 9.5 16c1.61 0 3.09-.59 4.23-1.57l.27.28v.79l5 4.99L20.49 19l-4.99-5zm-6 0C7.01 14 5 11.99 5 9.5S7.01 5 9.5 5 14 7.01 14 9.5 11.99 14 9.5 14z", true),
    };
    rsx! {
        svg {
            class: "{class}",
            view_box: "0 0 24 24",
            "aria-hidden": "true",
            fill: if fill { "currentColor" } else { "none" },
            stroke: if fill { "none" } else { "currentColor" },
            path { d: path }
        }
    }
}

/// 标题栏/卡片常用的小圆角徽标
#[component]
pub fn BadgeLabel(text: String, tone: BadgeTone) -> Element {
    let class = match tone {
        BadgeTone::Primary => "px-gutter-sm py-gutter-xs rounded bg-light-primary-container text-light-on-primary-container font-label text-label-sm",
        BadgeTone::Secondary => "px-gutter-sm py-gutter-xs rounded bg-light-secondary-container text-light-on-secondary-container font-label text-label-sm",
    };
    rsx! { span { class: "{class}", "{text}" } }
}

#[derive(Clone, Copy, PartialEq)]
pub enum BadgeTone { Primary, Secondary }
