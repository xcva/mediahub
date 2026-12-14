//! 前后端共享的数据模型（无 server-only 依赖）。
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Work {
    pub id: i64,
    pub title: String,        // 卡片短标题
    pub full_title: String,   // 弹窗完整标题（设计稿 data-title）
    pub media_type: String,   // video | photo
    pub category: String,
    pub series: String,       // 视频系列/合集；空串表示未归组
    pub year: String,
    pub duration: String,
    pub specs: String,
    pub desc: String,
    pub image: String,        // 封面图（组图时为第一张）
    pub images: String,       // 组图路径，按行分隔；为空时只用 image
    pub s3_key: String,
    pub featured: bool,
    pub sort_order: i32,
}

impl Work {
    /// 作品的全部图片：优先用组图字段，兼容按逗号分隔与按行分隔。
    /// 组图为空时回退到单张封面图。
    pub fn gallery(&self) -> Vec<String> {
        let mut list: Vec<String> = self
            .images
            .split(|c| c == '\n' || c == '\r' || c == ',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if list.is_empty() && !self.image.is_empty() {
            list.push(self.image.clone());
        }
        list
    }
}
