//! 登录页：与作品集一致的视觉风格，模糊错误提示。
use crate::api::{check_auth, login, public_settings};
use crate::components::icon;
use crate::components::Icon;
use dioxus::prelude::*;

use crate::pages::Route;

#[component]
pub fn LoginPage() -> Element {
    let nav = navigator();
    let mut username = use_signal(|| String::new());
    let mut password = use_signal(|| String::new());
    let mut error = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let settings = use_server_future(|| public_settings())?;

    // 已登录直接进后台
    use_effect(move || {
        spawn(async move {
            if let Ok(true) = check_auth().await {
                nav.push(Route::Admin {});
            }
        });
    });

    let submit = move |e: Event<FormData>| {
        e.prevent_default();
        let user = username();
        let pass = password();
        spawn(async move {
            busy.set(true);
            error.set(None);
            match login(user, pass).await {
                Ok(true) => { nav.push(Route::Admin {}); }
                Ok(false) => { error.set(Some("登录失败，请重试".to_string())); }
                Err(e) => { error.set(Some(e.to_string())); }
            }
            busy.set(false);
        });
    };

    let cfg = settings().and_then(|r| r.as_ref().ok().cloned()).unwrap_or_default();
    let avatar = cfg.get("avatar").cloned().unwrap_or_else(|| "assets/img/avatar.jpg".into());
    let display_name = cfg.get("display_name").cloned().unwrap_or_else(|| "YourName".into());
    let page_title = format!("{} 的作品集", display_name);

    rsx! {
        document::Title { "{page_title}" }
        div { class: "min-h-screen w-full flex items-center justify-center bg-light-surface text-light-on-surface font-body antialiased px-gutter-md sm:px-gutter-lg",
            div { class: "w-full max-w-sm flex flex-col gap-gutter-lg",
                // 品牌区
                div { class: "flex flex-col items-center gap-gutter-sm text-center",
                    div { class: "w-14 h-14 rounded-full overflow-hidden border border-light-outline-variant bg-light-surface-container",
                        img { src: crate::pages::showcase::asset(&avatar), alt: "头像", class: "w-full h-full object-cover object-top scale-110 origin-top" }
                    }
                    h1 { class: "font-headline text-headline-lg text-light-on-surface", "后台登录" }
                    p { class: "font-body text-body-md text-light-on-surface-variant", "请输入管理员账号与密码" }
                }

                form {
                    class: "bg-light-surface-container-lowest border border-light-outline-variant rounded-lg p-gutter-lg flex flex-col gap-gutter-md shadow-sm",
                    onsubmit: submit,

                    label { class: "flex flex-col gap-gutter-xs",
                        span { class: "font-label text-label-sm text-light-on-surface-variant", "管理员账号" }
                        input {
                            class: "rounded border border-light-outline-variant bg-light-surface text-light-on-surface font-body text-body-md px-gutter-md py-gutter-sm focus:border-light-primary focus:ring-light-primary outline-none",
                            r#type: "text", autocomplete: "username", required: true,
                            value: username(),
                            oninput: move |e| username.set(e.value()),
                        }
                    }

                    label { class: "flex flex-col gap-gutter-xs",
                        span { class: "font-label text-label-sm text-light-on-surface-variant", "密码" }
                        input {
                            class: "rounded border border-light-outline-variant bg-light-surface text-light-on-surface font-body text-body-md px-gutter-md py-gutter-sm focus:border-light-primary focus:ring-light-primary outline-none",
                            r#type: "password", autocomplete: "current-password", required: true,
                            value: password(),
                            oninput: move |e| password.set(e.value()),
                        }
                    }

                    if let Some(msg) = error() {
                        div { class: "flex items-start gap-gutter-xs px-gutter-sm py-gutter-sm rounded bg-light-error/10 border border-light-error/30 text-light-error",
                            {icon(Icon::Lock, "w-4 h-4 mt-0.5 shrink-0")}
                            span { class: "font-body text-body-md", "{msg}" }
                        }
                    }

                    button {
                        class: "inline-flex items-center justify-center gap-gutter-xs px-gutter-lg py-gutter-sm rounded bg-light-primary text-light-on-primary font-body text-label-lg hover:bg-light-primary-container transition-colors duration-state-change disabled:opacity-60",
                        r#type: "submit", disabled: busy(),
                        {icon(Icon::Lock, "w-4 h-4")}
                        if busy() { "登录中…" } else { "登录" }
                    }
                }

                a {
                    href: crate::pages::showcase::asset(""),
                    class: "flex items-center justify-center gap-gutter-xs font-label text-label-sm text-light-on-surface-variant hover:text-light-primary transition-colors",
                    span { class: "text-2xl leading-none", "‹" }
                    span { "返回作品集" }
                }
            }
        }
    }
}
