pub mod showcase;
pub mod login;
pub mod admin;

use dioxus::prelude::*;

#[derive(Clone, Routable, Debug, PartialEq)]
pub enum Route {
    #[route("/", showcase::Showcase)]
    Index {},
    #[route("/login", login::LoginPage)]
    Login {},
    #[route("/admin", admin::AdminPage)]
    Admin {},
    #[route("/:..segments", NotFound)]
    NotFound { segments: Vec<String> },
}

#[component]
pub fn NotFound(segments: Vec<String>) -> Element {
    let _ = &segments;
    rsx! {
        document::Title { "作品集" }
        div { class: "min-h-screen flex flex-col items-center justify-center gap-gutter-md bg-light-surface text-light-on-surface font-body",
            h1 { class: "font-headline text-display-lg", "404" }
            p { class: "font-body text-body-lg text-light-on-surface-variant", "页面不存在" }
            a { href: showcase::asset(""), class: "font-label text-label-lg text-light-primary", "返回首页" }
        }
    }
}
