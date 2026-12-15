//! 前后端共享的数据模型（无 server-only 依赖）。
use serde::{Deserialize, Serialize};
use std::ops::Deref;
use std::rc::Rc;

/// 共享只读数据：跨组件传递时只增加引用计数，比较时按指针相等。
/// Dioxus 每次父组件渲染都会克隆并比较 props，用它包一层可避免整组作品
/// 被深拷贝或逐字段深比较。
pub struct Shared<T>(Rc<T>);

impl<T> Shared<T> {
    pub fn new(value: T) -> Self {
        Self(Rc::new(value))
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl<T> Deref for Shared<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Work {
    pub id: i64,
    pub title: String,        // 卡片短标题
    pub full_title: String,   // 弹窗完整标题（设计稿 data-title）
    pub media_type: String,   // video | photo
    pub category: String,
    pub series: String,       // 系列/合集；空串表示未归组
    pub year: String,
    pub duration: String,
    pub specs: String,
    pub desc: String,
    pub image: String,        // 封面图（组图时为第一张）
    pub images: String,       // 组图路径，按行分隔；为空时只用 image
    pub s3_key: String,
    /// 服务端转码后的 H.264/AAC faststart 版本；为空时回退到 s3_key。
    /// 老客户端/老数据反序列化时缺省为空，不影响读取。
    #[serde(default)]
    pub video_optimized: String,
    /// 视频优化状态："" 待处理 / queued / running / done / failed。
    #[serde(default)]
    pub transcode_status: String,
    pub featured: bool,
    pub sort_order: i32,
}

impl Work {
    /// 作品的全部图片：优先用组图字段，兼容按逗号分隔与按行分隔。
    /// 封面始终排第一，保证首页卡片与弹窗首图一致（历史数据可能不同步）。
    pub fn gallery(&self) -> Vec<String> {
        let mut list: Vec<String> = self
            .images
            .split(['\n', '\r', ','])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let cover = self.image.trim();
        if list.is_empty() {
            if !cover.is_empty() {
                list.push(cover.to_string());
            }
        } else if !cover.is_empty() {
            if let Some(pos) = list.iter().position(|p| p == cover) {
                if pos != 0 {
                    list.swap(0, pos);
                }
            } else {
                list.insert(0, cover.to_string());
            }
        }
        list
    }

    /// 组图张数，语义与 `gallery().len()` 一致，但不分配 Vec/String。
    /// 卡片渲染每帧都会用到，避免为了显示「N 张」反复解析并克隆路径。
    pub fn gallery_count(&self) -> usize {
        let mut count = self
            .images
            .split(['\n', '\r', ','])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .count();
        let cover = self.image.trim();
        if count == 0 {
            if !cover.is_empty() {
                count = 1;
            }
        } else if !cover.is_empty()
            && !self
                .images
                .split(['\n', '\r', ','])
                .map(str::trim)
                .any(|p| p == cover)
        {
            count += 1;
        }
        count
    }

    /// 卡片/列表的副标题：`器材 · 年份`，自动跳过空值。
    /// 历史上新建作品会用「—」占位，这里一并视为空，避免出现「— ·」。
    pub fn meta_line(&self) -> String {
        let specs = self.specs.trim();
        let specs = if matches!(specs, "—" | "-" | "–") {
            ""
        } else {
            specs
        };
        let year = self.year.trim();
        match (specs.is_empty(), year.is_empty()) {
            (true, true) => String::new(),
            (false, true) => specs.to_string(),
            (true, false) => year.to_string(),
            (false, false) => format!("{specs} · {year}"),
        }
    }

    /// 详情弹窗实际播放的视频地址：优先后台转码产物，失败/未完成时用原文件。
    pub fn video_src(&self) -> &str {
        if !self.video_optimized.is_empty() {
            &self.video_optimized
        } else if !self.s3_key.is_empty() {
            &self.s3_key
        } else {
            &self.image
        }
    }

    /// 该作品引用到的全部本地媒体路径（用于清理未引用文件）。
    #[cfg(feature = "server")]
    pub fn media_paths(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.image.trim().is_empty() {
            out.push(self.image.clone());
        }
        out.extend(self.gallery());
        if !self.s3_key.trim().is_empty() {
            out.push(self.s3_key.clone());
        }
        if !self.video_optimized.trim().is_empty() {
            out.push(self.video_optimized.clone());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(image: &str, images: &str) -> Work {
        Work {
            id: 1,
            title: String::new(),
            full_title: String::new(),
            media_type: "photo".into(),
            category: String::new(),
            series: String::new(),
            year: String::new(),
            duration: String::new(),
            specs: String::new(),
            desc: String::new(),
            image: image.into(),
            images: images.into(),
            s3_key: String::new(),
            video_optimized: String::new(),
            transcode_status: String::new(),
            featured: true,
            sort_order: 0,
        }
    }

    #[test]
    fn gallery_starts_with_cover() {
        assert_eq!(
            work("b.jpg", "a.jpg\nb.jpg").gallery(),
            vec!["b.jpg", "a.jpg"]
        );
        assert_eq!(
            work("c.jpg", "a.jpg\nb.jpg").gallery(),
            vec!["c.jpg", "a.jpg", "b.jpg"]
        );
        assert_eq!(work("only.jpg", "").gallery(), vec!["only.jpg"]);
    }

    #[test]
    fn gallery_count_matches_gallery_len() {
        for (cover, images) in [
            ("b.jpg", "a.jpg\nb.jpg"),
            ("c.jpg", "a.jpg\nb.jpg"),
            ("only.jpg", ""),
            ("a.jpg", "a.jpg, b.jpg"),
            ("", "a.jpg\r\nb.jpg"),
            ("", ""),
        ] {
            let w = work(cover, images);
            assert_eq!(w.gallery_count(), w.gallery().len(), "{cover:?} / {images:?}");
        }
    }

    #[test]
    fn meta_line_skips_empty_parts() {
        let mut w = work("a.jpg", "");
        w.specs = String::new();
        w.year = String::new();
        assert_eq!(w.meta_line(), "");
        w.specs = "—".into();
        assert_eq!(w.meta_line(), "");
        w.year = "2025".into();
        assert_eq!(w.meta_line(), "2025");
        w.specs = "Sony A7".into();
        assert_eq!(w.meta_line(), "Sony A7 · 2025");
    }
}
