//! 本地存储维护：扫描/清理不再被任何作品引用的 uploads 文件。
//!
//! 删除作品、替换封面、移除组图后，旧文件不会自动消失；本模块只提供
//! 「显式扫描 + 二次确认清理」，不做隐式删除。为避免和刚上传但尚未入库的
//! 文件竞争，只处理修改时间超过 24 小时的文件。
use crate::config::Config;
use crate::db::Database;
use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, SystemTime};

const ORPHAN_MIN_AGE: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Default)]
pub struct OrphanReport {
    pub files: usize,
    pub bytes: u64,
    /// 最多 12 个示例，避免后台接口返回过长。
    pub samples: Vec<String>,
}

impl OrphanReport {
    pub fn summary(&self) -> String {
        let mut s = if self.files == 0 {
            "没有发现可清理的未引用文件".to_string()
        } else {
            format!(
                "{} 个文件 · {}",
                self.files,
                human_bytes(self.bytes)
            )
        };
        if !self.samples.is_empty() {
            s.push_str(" · ");
            s.push_str(&self.samples.join("、"));
            if self.files > self.samples.len() {
                s.push_str(" …");
            }
        }
        s
    }
}

pub fn human_bytes(n: u64) -> String {
    if n >= 1024 * 1024 * 1024 {
        format!("{:.2} GB", n as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if n >= 1024 * 1024 {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    } else if n >= 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{n} B")
    }
}

/// 扫描 uploads 下超过 24 小时、且未被任何作品引用的文件。
pub async fn scan_orphans(db: &Database, cfg: &Config) -> Result<OrphanReport, String> {
    let referenced = referenced_files(db).map_err(|e| format!("读取作品引用失败：{e}"))?;
    let mut report = OrphanReport::default();
    for (rel, _path, size, modified) in list_upload_files(&cfg.upload_dir).await? {
        if referenced.contains(&rel) {
            continue;
        }
        if !is_old_enough(modified) {
            continue;
        }
        report.files += 1;
        report.bytes += size;
        if report.samples.len() < 12 {
            report.samples.push(rel);
        }
    }
    Ok(report)
}

/// 重新扫描并删除；返回实际删除的数量与字节。
pub async fn cleanup_orphans(db: &Database, cfg: &Config) -> Result<OrphanReport, String> {
    let referenced = referenced_files(db).map_err(|e| format!("读取作品引用失败：{e}"))?;
    let mut report = OrphanReport::default();
    for (rel, path, size, modified) in list_upload_files(&cfg.upload_dir).await? {
        if referenced.contains(&rel) || !is_old_enough(modified) {
            continue;
        }
        match tokio::fs::remove_file(&path).await {
            Ok(()) => {
                report.files += 1;
                report.bytes += size;
                if report.samples.len() < 12 {
                    report.samples.push(rel);
                }
            }
            Err(e) => tracing::warn!("删除未引用文件失败 {}：{e}", path.display()),
        }
    }
    if report.files > 0 {
        // 缩略图缓存可以随时重建；源文件删除后整批清掉，避免继续占磁盘。
        if let Some(cache_dir) = cfg.upload_dir.parent().map(|p| p.join(".thumb_cache")) {
            let _ = tokio::fs::remove_dir_all(cache_dir).await;
        }
    }
    Ok(report)
}

/// 数据库中所有作品引用的 `uploads/...` 相对路径。
fn referenced_files(db: &Database) -> rusqlite::Result<HashSet<String>> {
    let works = db.list_works(false)?;
    let mut set = HashSet::new();
    for w in works {
        for p in w.media_paths() {
            if let Some(rel) = local_upload_rel(&p) {
                set.insert(rel);
            }
        }
    }
    Ok(set)
}

/// 从 `uploads/a.jpg`、`/uploads/a.jpg`、`/portfolio/uploads/a.jpg` 提取 `a.jpg`。
fn local_upload_rel(raw: &str) -> Option<String> {
    let p = raw.trim().replace('\\', "/");
    let p = p.trim_start_matches("./").trim_start_matches('/');
    let rest = if let Some(rest) = p.strip_prefix("uploads/") {
        rest
    } else {
        let idx = p.find("/uploads/")?;
        &p[idx + "/uploads/".len()..]
    };
    if rest.is_empty()
        || rest.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return None;
    }
    Some(rest.to_string())
}

fn is_old_enough(modified: Option<SystemTime>) -> bool {
    let Some(modified) = modified else {
        return false;
    };
    SystemTime::now()
        .duration_since(modified)
        .map(|age| age >= ORPHAN_MIN_AGE)
        .unwrap_or(false)
}

/// 递归列出 uploads 文件（跳过 `.thumbs` 等隐藏目录）。
async fn list_upload_files(
    root: &Path,
) -> Result<Vec<(String, std::path::PathBuf, u64, Option<SystemTime>)>, String> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        let mut rd = match tokio::fs::read_dir(&dir).await {
            Ok(rd) => rd,
            Err(e) if dir == root => {
                return Err(format!("读取上传目录失败：{e}"));
            }
            Err(_) => continue,
        };
        while let Ok(Some(entry)) = rd.next_entry().await {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let ft = match entry.file_type().await {
                Ok(ft) => ft,
                Err(_) => continue,
            };
            if ft.is_dir() {
                stack.push((entry.path(), rel));
            } else if ft.is_file() {
                let meta = match entry.metadata().await {
                    Ok(m) => m,
                    Err(_) => continue,
                };
                out.push((rel, entry.path(), meta.len(), meta.modified().ok()));
            }
        }
    }
    Ok(out)
}
