//! 视频优化后台队列（服务端）。
//!
//! 目标：手机拍摄的 HEVC、moov 在文件尾部的 MP4 常常首播很慢甚至无法播放。
//! 有 ffmpeg 时把本地视频转成 H.264/AAC + `+faststart` 派生文件，公开页优先使用；
//! 原文件保留，转码失败或未完成时自动回退，不阻塞上传与浏览。
//!
//! - 已在 Docker 运行时安装 ffmpeg；本机没装时队列保持静默，后台会显示「未检测到」。
//! - 单并发处理，避免多路 4K 转码把 CPU 打满。
//! - 已是 H.264/AAC 的视频只做无损 remux（`-c copy`），几秒完成。
//! - 派生文件命名为 `<原文件名>.web.mp4`（保留原扩展名，避免同名不同格式互相覆盖），
//!   沿用 uploads 目录的长期缓存策略。
use crate::config::Config;
use crate::db::Database;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Command;

/// 一次转码最长允许 4 小时，避免异常进程永远占用队列。
const TRANSCODE_TIMEOUT: Duration = Duration::from_secs(4 * 60 * 60);
/// 小于该大小的输出视为失败，防止写盘中断后留下空文件。
const MIN_OUTPUT_BYTES: u64 = 1024;

/// 读取 ffmpeg 版本；返回 None 表示运行环境没有可用的 ffmpeg。
pub async fn ffmpeg_version() -> Option<String> {
    let out = Command::new("ffmpeg")
        .arg("-version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Some(text.lines().next().unwrap_or("ffmpeg").trim().to_string())
}

fn transcode_enabled(db: &Database) -> bool {
    db.get_setting("video_transcode")
        .ok()
        .flatten()
        .map(|v| v != "0")
        .unwrap_or(true)
}

/// 启动后台 worker。没有 ffmpeg 时只记一条日志，不影响服务。
pub fn spawn_worker(db: Arc<Database>, cfg: Arc<Config>) {
    tokio::spawn(async move {
        let Some(version) = ffmpeg_version().await else {
            tracing::warn!(
                "未检测到 ffmpeg，视频优化队列未启用；安装 ffmpeg 并重启容器后自动开始"
            );
            return;
        };
        if let Ok(n) = db.reset_interrupted_transcodes() {
            if n > 0 {
                tracing::info!("重新排队 {n} 个上次中断的视频转码任务");
            }
        }
        // 上次进程退出可能留下转码临时文件；单进程部署，启动时可安全清空。
        let _ = tokio::fs::remove_dir_all(transcode_tmp_dir(&cfg)).await;
        tracing::info!("视频优化队列已启用：{version}");

        loop {
            tokio::time::sleep(Duration::from_secs(4)).await;
            if !transcode_enabled(&db) {
                continue;
            }
            let candidate = match db.next_transcode_candidate() {
                Ok(v) => v,
                Err(e) => {
                    tracing::warn!("读取视频转码队列失败：{e}");
                    continue;
                }
            };
            let Some((id, source)) = candidate else {
                continue;
            };
            if db.set_transcode_running(id).is_err() {
                continue;
            }
            tracing::info!("开始优化视频 #{id}: {source}");
            match transcode_video(&cfg, &source).await {
                Ok(optimized) => {
                    match db.finish_transcode(id, &optimized) {
                        Ok(()) => tracing::info!("视频 #{id} 优化完成：{optimized}"),
                        Err(e) => {
                            tracing::warn!("视频 #{id} 已生成但写回数据库失败：{e}");
                            let _ = db.fail_transcode(id);
                        }
                    }
                }
                Err(e) => {
                    // 只记录简短原因，避免把 ffmpeg 的整段日志打满。
                    tracing::warn!("视频 #{id} 优化失败：{e}");
                    let _ = db.fail_transcode(id);
                }
            }
        }
    });
}

/// 把 `uploads/xxx.mp4` 转成同目录的 `xxx.mp4.web.mp4`，返回相对路径。
pub async fn transcode_video(cfg: &Config, source_rel: &str) -> Result<String, String> {
    let (input, rel_name) = resolve_upload(cfg, source_rel)?;
    if !input.is_file() {
        return Err("源视频不存在".into());
    }
    let rel_path = Path::new(&rel_name);
    let file_name = rel_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("video");
    // 保留原扩展名：`a.mp4` 与 `a.webm` 不会生成同一个输出文件。
    let output_name = format!("{file_name}.web.mp4");
    let parent = rel_path.parent().filter(|p| !p.as_os_str().is_empty());
    let output = match parent {
        Some(dir) => cfg.upload_dir.join(dir).join(&output_name),
        None => cfg.upload_dir.join(&output_name),
    };
    let output_rel = match parent {
        Some(dir) => format!("uploads/{}/{}", dir.to_string_lossy(), output_name),
        None => format!("uploads/{output_name}"),
    };
    let temp_dir = transcode_tmp_dir(cfg);
    tokio::fs::create_dir_all(&temp_dir)
        .await
        .map_err(|e| format!("创建转码临时目录失败：{e}"))?;
    tokio::fs::create_dir_all(&cfg.upload_dir)
        .await
        .map_err(|e| format!("创建上传目录失败：{e}"))?;
    let temp = temp_dir.join(format!(
        "transcode-{}-{}.mp4",
        std::process::id(),
        chrono::Utc::now().timestamp_millis()
    ));

    let probe = probe_codecs(&input).await;
    let result = match probe {
        Some((video, audio)) if video == "h264" && (audio.is_empty() || audio == "aac") => {
            tracing::info!("视频已是 H.264/AAC，仅重排 faststart：{source_rel}");
            remux(&input, &temp).await
        }
        _ => transcode_h264(&input, &temp).await,
    };
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&temp).await;
        return Err(e);
    }
    let meta = tokio::fs::metadata(&temp)
        .await
        .map_err(|e| format!("读取转码结果失败：{e}"))?;
    if meta.len() < MIN_OUTPUT_BYTES {
        let _ = tokio::fs::remove_file(&temp).await;
        return Err("转码输出为空".into());
    }
    tokio::fs::rename(&temp, &output)
        .await
        .map_err(|e| format!("保存转码结果失败：{e}"))?;
    Ok(output_rel)
}

/// 转码临时文件放在 uploads 同级，既不被静态服务暴露，也不会被分片清理误删。
fn transcode_tmp_dir(cfg: &Config) -> PathBuf {
    cfg.upload_dir
        .parent()
        .map(|p| p.join(".transcode_tmp"))
        .unwrap_or_else(|| PathBuf::from(".transcode_tmp"))
}

/// 解析本地 uploads 相对路径，拒绝 `..`、绝对路径和空路径段。
fn resolve_upload(cfg: &Config, raw: &str) -> Result<(PathBuf, String), String> {
    let raw = raw.trim().trim_start_matches('/');
    let rest = raw
        .strip_prefix("uploads/")
        .ok_or_else(|| "不是本地上传视频".to_string())?;
    if rest.is_empty() || rest.split('/').any(|s| s.is_empty() || s == "." || s == "..") {
        return Err("视频路径无效".into());
    }
    Ok((cfg.upload_dir.join(rest), rest.to_string()))
}

/// 读取首个视频流与音频流编码；ffprobe 缺失或文件无音频时返回合理空值。
async fn probe_codecs(input: &Path) -> Option<(String, String)> {
    let video = probe_stream(input, "v:0").await?;
    let audio = probe_stream(input, "a:0").await.unwrap_or_default();
    Some((video, audio))
}

async fn probe_stream(input: &Path, stream: &str) -> Option<String> {
    let fut = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            stream,
            "-show_entries",
            "stream=codec_name",
            "-of",
            "default=nw=1:nk=1",
        ])
        .arg(input)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(60), fut).await.ok()?.ok()?;
    if !out.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

async fn remux(input: &Path, output: &Path) -> Result<(), String> {
    let fut = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .arg("-i")
        .arg(input)
        .args([
            "-map", "0:v:0", "-map", "0:a:0?", "-c", "copy", "-movflags", "+faststart",
        ])
        .arg(output)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(TRANSCODE_TIMEOUT, fut)
        .await
        .map_err(|_| "重排 faststart 超时".to_string())?
        .map_err(|e| format!("启动 ffmpeg 失败：{e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        // 某些容器封装无法直接 copy，交给完整转码再试一次。
        let _ = tokio::fs::remove_file(output).await;
        transcode_h264(input, output).await
    }
}

async fn transcode_h264(input: &Path, output: &Path) -> Result<(), String> {
    let fut = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-i",
        ])
        .arg(input)
        .args([
            "-map",
            "0:v:0",
            "-map",
            "0:a:0?",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "23",
            "-pix_fmt",
            "yuv420p",
            // 限制到 1080p 高度，横竖屏都不放大。
            "-vf",
            "scale=-2:'min(1080,ih)'",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-ac",
            "2",
            "-movflags",
            "+faststart",
            "-max_muxing_queue_size",
            "1024",
        ])
        .arg(output)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(TRANSCODE_TIMEOUT, fut)
        .await
        .map_err(|_| "转码超时".to_string())?
        .map_err(|e| format!("启动 ffmpeg 失败：{e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let msg = err
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("ffmpeg 转码失败")
        .trim();
    Err(msg.chars().take(180).collect())
}
