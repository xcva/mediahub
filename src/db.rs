//! SQLite 数据层：作品、站点设置、登录失败记录。
//! 使用 rusqlite + Mutex 包装的单连接（本项目并发量小，足够；WAL 提升读写并发）。
use crate::models::Work;
use rusqlite::{params, Connection, OptionalExtension, Result as SqlResult, Row};
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    pub fn open(path: &Path) -> SqlResult<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA busy_timeout=5000;
             PRAGMA foreign_keys=ON;

             CREATE TABLE IF NOT EXISTS works (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                full_title TEXT NOT NULL DEFAULT '',
                media_type TEXT NOT NULL CHECK(media_type IN ('video','photo')),
                category TEXT NOT NULL DEFAULT '',
                series TEXT NOT NULL DEFAULT '',
                year TEXT NOT NULL DEFAULT '',
                duration TEXT NOT NULL DEFAULT '',
                specs TEXT NOT NULL DEFAULT '',
                description TEXT NOT NULL DEFAULT '',
                image TEXT NOT NULL DEFAULT '',
                images TEXT NOT NULL DEFAULT '',
                s3_key TEXT NOT NULL DEFAULT '',
                video_optimized TEXT NOT NULL DEFAULT '',
                transcode_status TEXT NOT NULL DEFAULT '',
                featured INTEGER NOT NULL DEFAULT 1,
                sort_order INTEGER NOT NULL DEFAULT 0
             );

             CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
             );

             CREATE TABLE IF NOT EXISTS login_attempts (
                ip TEXT PRIMARY KEY,
                fail_count INTEGER NOT NULL DEFAULT 0,
                banned_until INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL DEFAULT 0
             );",
        )?;
        // 兼容旧库：若尚无 full_title 列则补上（忽略"列已存在"错误）
        let _ = conn.execute(
            "ALTER TABLE works ADD COLUMN full_title TEXT NOT NULL DEFAULT ''",
            [],
        );
        // 兼容旧库：组图路径列
        let _ = conn.execute(
            "ALTER TABLE works ADD COLUMN images TEXT NOT NULL DEFAULT ''",
            [],
        );
        // 兼容旧库：系列/合集列
        let _ = conn.execute(
            "ALTER TABLE works ADD COLUMN series TEXT NOT NULL DEFAULT ''",
            [],
        );
        // 兼容旧库：转码产物与状态（后台视频优化队列使用）
        let _ = conn.execute(
            "ALTER TABLE works ADD COLUMN video_optimized TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE works ADD COLUMN transcode_status TEXT NOT NULL DEFAULT ''",
            [],
        );
        // 首页排序/精选查询与转码队列的覆盖索引；老库启动时补齐。
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_works_sort
                 ON works(sort_order, id);
             CREATE INDEX IF NOT EXISTS idx_works_featured_sort
                 ON works(featured, sort_order, id);
             CREATE INDEX IF NOT EXISTS idx_works_transcode
                 ON works(media_type, transcode_status);",
        )?;
        Ok(Self { conn: Arc::new(Mutex::new(conn)) })
    }

    // ---------- 作品 ----------
    pub fn list_works(&self, featured_only: bool) -> SqlResult<Vec<Work>> {
        let conn = self.conn.lock().unwrap();
        let sql = if featured_only {
            "SELECT * FROM works WHERE featured=1 ORDER BY sort_order ASC, id ASC"
        } else {
            "SELECT * FROM works ORDER BY sort_order ASC, id ASC"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], Self::map_work)?;
        rows.collect()
    }

    pub fn create_work(&self, w: &Work) -> SqlResult<i64> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO works(title,full_title,media_type,category,series,year,duration,specs,description,image,images,s3_key,featured,sort_order)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            params![w.title, w.full_title, w.media_type, w.category, w.series, w.year, w.duration, w.specs,
                    w.desc, w.image, w.images, w.s3_key, w.featured as i32, w.sort_order],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// 批量创建作品，单事务提交，返回实际插入行数。
    pub fn bulk_create_works(&self, works: &[Work]) -> SqlResult<usize> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut created = 0usize;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO works(title,full_title,media_type,category,series,year,duration,specs,description,image,images,s3_key,featured,sort_order)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            )?;
            for w in works {
                stmt.execute(params![w.title, w.full_title, w.media_type, w.category, w.series, w.year, w.duration, w.specs,
                        w.desc, w.image, w.images, w.s3_key, w.featured as i32, w.sort_order])?;
                created += 1;
            }
        }
        tx.commit()?;
        Ok(created)
    }

    pub fn update_work(&self, w: &Work) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE works SET title=?2, full_title=?3, media_type=?4, category=?5, series=?6, year=?7, duration=?8,
                    specs=?9, description=?10, image=?11, images=?12, s3_key=?13,
                    video_optimized=CASE WHEN s3_key<>?13 THEN '' ELSE video_optimized END,
                    transcode_status=CASE WHEN s3_key<>?13 THEN '' ELSE transcode_status END,
                    featured=?14, sort_order=?15
             WHERE id=?1",
            params![w.id, w.title, w.full_title, w.media_type, w.category, w.series, w.year, w.duration, w.specs,
                    w.desc, w.image, w.images, w.s3_key, w.featured as i32, w.sort_order],
        )?;
        Ok(())
    }

    pub fn delete_work(&self, id: i64) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM works WHERE id=?1", params![id])?;
        Ok(())
    }

    pub fn set_work_featured(&self, id: i64, featured: bool) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE works SET featured=?2 WHERE id=?1",
            params![id, featured as i32],
        )?;
        Ok(())
    }

    /// 批量更新首页展示状态，单事务提交，返回实际影响行数。
    pub fn bulk_set_featured(&self, ids: &[i64], featured: bool) -> SqlResult<usize> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut changed = 0usize;
        {
            let mut stmt = tx.prepare("UPDATE works SET featured=?2 WHERE id=?1")?;
            for id in ids {
                changed += stmt.execute(params![id, featured as i32])?;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// 上移/下移一个作品，并把整张表的 sort_order 重新编号为 0..n。
    /// 返回 false 表示已经在边界或作品不存在。
    /// 在同一媒体类型（视频 / 照片）内上下移动。
    /// 前端把视频与照片分成两个区块，各自按 sort_order 展示；
    /// 因此在全局有序表里只与该类型的相邻项交换，另一类作品的相对顺序不变。
    pub fn move_work(&self, id: i64, up: bool) -> SqlResult<bool> {
        let mut conn = self.conn.lock().unwrap();
        let rows: Vec<(i64, String)> = {
            let mut stmt =
                conn.prepare("SELECT id, media_type FROM works ORDER BY sort_order ASC, id ASC")?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<SqlResult<Vec<_>>>()?;
            rows
        };
        let Some(pos) = rows.iter().position(|(wid, _)| *wid == id) else {
            return Ok(false);
        };
        let media_type = rows[pos].1.clone();
        // 找同类型的前一项 / 后一项，跳过穿插在中间的另一类作品。
        let target = if up {
            rows[..pos]
                .iter()
                .rposition(|(_, t)| t == &media_type)
        } else {
            rows[pos + 1..]
                .iter()
                .position(|(_, t)| t == &media_type)
                .map(|i| pos + 1 + i)
        };
        let Some(target) = target else {
            return Ok(false);
        };
        let mut ids: Vec<i64> = rows.iter().map(|(wid, _)| *wid).collect();
        ids.swap(pos, target);
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare("UPDATE works SET sort_order=?2 WHERE id=?1")?;
            for (idx, wid) in ids.iter().enumerate() {
                stmt.execute(params![wid, idx as i32])?;
            }
        }
        tx.commit()?;
        Ok(true)
    }

    /// 批量设置系列/合集，单事务提交，视频与照片都可归组，返回实际影响行数。
    pub fn bulk_set_series(&self, ids: &[i64], series: &str) -> SqlResult<usize> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut changed = 0usize;
        {
            let mut stmt = tx.prepare("UPDATE works SET series=?2 WHERE id=?1")?;
            for id in ids {
                changed += stmt.execute(params![id, series])?;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// 批量把选中作品移出系列（清空 series），单事务提交。
    pub fn bulk_clear_series(&self, ids: &[i64]) -> SqlResult<usize> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut changed = 0usize;
        {
            let mut stmt = tx.prepare("UPDATE works SET series='' WHERE id=?1")?;
            for id in ids {
                changed += stmt.execute(params![id])?;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// 整组重命名：目标系列已存在时直接合并，不存在时相当于新建。
    /// 空的新名字等同于移出该系列。返回实际影响行数。
    pub fn rename_series(&self, from: &str, to: &str) -> SqlResult<usize> {
        let from = from.trim();
        if from.is_empty() {
            return Ok(0);
        }
        let to = to.trim();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let changed = tx.execute(
            "UPDATE works SET series=?2 WHERE series=?1",
            params![from, to],
        )?;
        tx.commit()?;
        Ok(changed)
    }

    // ---------- 视频优化队列 ----------
    /// 取下一个待转码的本地视频。远程路径（S3/CDN）不处理。
    pub fn next_transcode_candidate(&self) -> SqlResult<Option<(i64, String)>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT id, s3_key FROM works
             WHERE media_type='video'
               AND video_optimized=''
               AND transcode_status IN ('', 'queued')
               AND s3_key LIKE 'uploads/%'
             ORDER BY id ASC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
    }

    pub fn set_transcode_running(&self, id: i64) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE works SET transcode_status='running' WHERE id=?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn finish_transcode(&self, id: i64, optimized: &str) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE works SET video_optimized=?2, transcode_status='done' WHERE id=?1",
            params![id, optimized],
        )?;
        Ok(())
    }

    pub fn fail_transcode(&self, id: i64) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE works SET transcode_status='failed' WHERE id=?1",
            params![id],
        )?;
        Ok(())
    }

    /// 进程重启时把上次中断的 running 任务放回队列，避免永远卡住。
    pub fn reset_interrupted_transcodes(&self) -> SqlResult<usize> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE works SET transcode_status=''
             WHERE transcode_status='running' AND s3_key LIKE 'uploads/%'",
            [],
        )
    }

    pub fn retry_failed_transcodes(&self) -> SqlResult<usize> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE works SET transcode_status=''
             WHERE transcode_status='failed' AND s3_key LIKE 'uploads/%'",
            [],
        )
    }

    /// 按状态统计本地视频（`uploads/%`），供后台存储面板展示。
    /// 远程/S3 路径不参与自动优化，不能计入「待处理」。
    pub fn transcode_counts(&self) -> SqlResult<std::collections::HashMap<String, usize>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT transcode_status, COUNT(*) FROM works
             WHERE media_type='video' AND s3_key LIKE 'uploads/%'
             GROUP BY transcode_status",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize))
        })?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (k, v) = row?;
            out.insert(k, v);
        }
        Ok(out)
    }

    /// 批量删除作品，单事务提交，返回实际删除行数。
    pub fn bulk_delete_works(&self, ids: &[i64]) -> SqlResult<usize> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut changed = 0usize;
        {
            let mut stmt = tx.prepare("DELETE FROM works WHERE id=?1")?;
            for id in ids {
                changed += stmt.execute(params![id])?;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// 老库升级后补齐组图字段：按示例作品标题填入对应组图，其余作品回退到单张封面。
    pub fn backfill_group_images(&self) -> SqlResult<()> {
        for w in self.list_works(false)? {
            if w.images.trim().is_empty() {
                let images = group_images(&w.title, &w.image);
                self.update_work(&Work { images, ..w })?;
            }
        }
        Ok(())
    }

    fn map_work(row: &Row<'_>) -> SqlResult<Work> {
        Ok(Work {
            id: row.get("id")?,
            title: row.get("title")?,
            full_title: row.get::<_, String>("full_title").unwrap_or_default(),
            media_type: row.get("media_type")?,
            category: row.get("category")?,
            series: row.get::<_, String>("series").unwrap_or_default(),
            year: row.get("year")?,
            duration: row.get("duration")?,
            specs: row.get("specs")?,
            desc: row.get::<_, String>("description")?,
            image: row.get("image")?,
            images: row.get::<_, String>("images").unwrap_or_default(),
            s3_key: row.get("s3_key")?,
            video_optimized: row.get::<_, String>("video_optimized").unwrap_or_default(),
            transcode_status: row.get::<_, String>("transcode_status").unwrap_or_default(),
            featured: row.get::<_, i32>("featured")? != 0,
            sort_order: row.get("sort_order")?,
        })
    }

    // ---------- 设置 (KV) ----------
    pub fn get_setting(&self, key: &str) -> SqlResult<Option<String>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row("SELECT value FROM settings WHERE key=?1", params![key], |r| r.get(0))
            .optional()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO settings(key,value) VALUES(?1,?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// 一次保存多个设置项。使用事务，避免公开页在后台保存过程中读到
    /// 「一半新、一半旧」的设置（例如邮箱短暂缺失）。
    pub fn set_settings(&self, values: &std::collections::HashMap<String, String>) -> SqlResult<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO settings(key,value) VALUES(?1,?2)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            )?;
            for (key, value) in values {
                stmt.execute(params![key, value])?;
            }
        }
        tx.commit()
    }

    pub fn all_settings(&self) -> SqlResult<std::collections::HashMap<String, String>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT key,value FROM settings")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        rows.collect()
    }

    // ---------- 登录失败 / 封禁 ----------
    /// 返回 (fail_count, banned_until_epoch_secs)
    pub fn attempt_state(&self, ip: &str) -> SqlResult<(i64, i64)> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT fail_count, banned_until FROM login_attempts WHERE ip=?1",
            params![ip],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map(|o| o.unwrap_or((0, 0)))
    }

    pub fn record_failure(&self, ip: &str, fail_count: i64, banned_until: i64, now: i64) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO login_attempts(ip,fail_count,banned_until,updated_at) VALUES(?1,?2,?3,?4)
             ON CONFLICT(ip) DO UPDATE SET fail_count=excluded.fail_count,
                    banned_until=excluded.banned_until, updated_at=excluded.updated_at",
            params![ip, fail_count, banned_until, now],
        )?;
        Ok(())
    }

    pub fn clear_failures(&self, ip: &str) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE login_attempts SET fail_count=0, banned_until=0, updated_at=?2 WHERE ip=?1",
            params![ip, chrono::Utc::now().timestamp()],
        )?;
        Ok(())
    }
}

/// 示例作品的组图路径（第一张为封面）
fn group_images(title: &str, cover: &str) -> String {
    let extra: &[&str] = match title {
        "高原雪山晨雾" => &["assets/img/photo_mountain_2.jpg", "assets/img/photo_mountain_3.jpg"],
        "美术馆光影" => &["assets/img/photo_arch_2.jpg"],
        "商业棚拍静物" => &["assets/img/photo_still_2.jpg"],
        "海岸火山岩航拍" => &["assets/img/photo_coast_2.jpg", "assets/img/photo_coast_3.jpg"],
        _ => &[],
    };
    let mut list: Vec<String> = if cover.is_empty() { Vec::new() } else { vec![cover.to_string()] };
    list.extend(extra.iter().map(|s| s.to_string()));
    list.join("\n")
}

/// 首次启动时灌入设计稿里的示例作品及默认设置。
/// 仅当作品表完全为空时才灌入；数据库一旦有用户自己的作品，
/// 就不再补任何默认数据，避免被删掉的作品在重启后被重新灌回。
pub fn seed_if_empty(db: &Database) -> SqlResult<()> {
    if db.list_works(false)?.is_empty() {
    // 元组：(短标题, 完整标题, 类型, 分类, 年份, 时长, 器材, 描述, 封面, S3Key)
    let seeds = [
        ("形象广告《光影之间》", "品牌年度形象广告片 ·《光影之间》", "video", "商业广告", "2025.11", "02:45", "Sony FX6 · 35mm T1.5 · DaVinci Resolve", "主导前期分镜拆解与棚内光影调度，结合一镜到底移动机位展现品牌空间质感与产品工艺细节。", "assets/img/video_commercial_studio.jpg", "videos/commercial-studio.mp4"),
        ("发布会多机位直播", "大型品牌发布会多机位直播", "video", "多机位直播", "2024.09", "04:18", "4 机位摇臂 + 稳定器 · 现场导播切换", "协同导播与灯光团队完成千人发布会全链路直播，保障复杂舞台光比下主机位与特写画面稳定输出。", "assets/img/video_live_event.jpg", "videos/summit-live.mp4"),
        ("城市天际线航拍", "城市天际线航拍宣传短片", "video", "航拍 / 后期", "2024.05", "01:52", "DJI Inspire 3 · ProRes RAW · Premiere Pro", "黄金时段沿江城市群多维度穿越运镜，搭配精准节奏剪辑与色彩统一。", "assets/img/video_aerial_city.jpg", "videos/skyline-drone.mp4"),
        ("山野茶谷真人秀", "山野茶谷真人秀外景纪实", "video", "真人秀摄制", "2023.10", "03:10", "Canon C70 · 24-70mm f/2.8", "深入山地茶园开展外景真人秀跟拍，自然光下快速抓拍人物互动情绪与晨雾空镜。", "assets/img/video_documentary_set.jpg", "videos/studio-doc.mp4"),
        ("高原雪山晨雾", "高原雪山晨雾与云海", "photo", "自然风光", "2025.06", "", "Sony A7R V · 24-70mm GM II", "日照金山与云海翻涌瞬间，保留冷暖空气交锋的细腻层次。", "assets/img/photo_mountain_sunrise.jpg", "photos/chuanxi-mist.jpg"),
        ("美术馆光影", "美术馆几何光影", "photo", "建筑空间", "2024.11", "", "Canon EOS R5 · 16-35mm f/2.8", "午后斜射自然光勾勒清水混凝土与木质结构的几何纵深感。", "assets/img/photo_architecture_light.jpg", "photos/arch-shadow.jpg"),
        ("商业棚拍静物", "商业棚拍器皿静物", "photo", "商业棚拍", "2025.02", "", "Canon EOS R5 · 90mm Macro", "定向硬光与石材台面营造克制的东方器物美感。", "assets/img/photo_studio_product.jpg", "photos/still-life.jpg"),
        ("海岸火山岩航拍", "海岸火山岩航拍俯瞰", "photo", "航拍平面", "2024.03", "", "DJI Mavic 3 Pro · 24mm Hasselblad", "垂直俯拍海浪拍打黑色火山岩岸线的纹理韵律。", "assets/img/photo_coastal_drone.jpg", "photos/coast-drone.jpg"),
        ("夜景延时摄影", "城市夜景延时摄影", "video", "延时摄影", "2024.07", "02:10", "Sony A7S III · 延时序列", "夜色下车流与天际线的长时间序列记录。", "assets/img/photo_night_street.jpg", "videos/night-timelapse.mp4"),
        ("品牌短片花絮", "品牌短片拍摄花絮", "video", "幕后花絮", "2023.08", "01:36", "Canon C70 · 现场收音", "拍摄现场灯光调度与机位走位记录。", "assets/img/video_documentary_set.jpg", "videos/bts-reel.mp4"),
        ("城市夜色街拍", "城市夜色街头纪实", "photo", "街头纪实", "2025.01", "", "Leica Q3 · 28mm", "霓虹与雨夜街头的瞬间抓拍。", "assets/img/photo_night_street.jpg", "photos/night-street.jpg"),
        ("荒漠沙丘纹理", "荒漠沙丘光影纹理", "photo", "自然风光", "2024.04", "", "Sony A7R V · 100-400mm", "风吹沙丘形成的几何纹理。", "assets/img/photo_desert_dunes.jpg", "photos/desert-dunes.jpg"),
    ];
    for (i, s) in seeds.iter().enumerate() {
        db.create_work(&Work {
            id: 0, title: s.0.into(), full_title: s.1.into(), media_type: s.2.into(), category: s.3.into(),
            series: String::new(),
            year: s.4.into(), duration: s.5.into(), specs: s.6.into(), desc: s.7.into(),
            image: s.8.into(), images: group_images(s.0, s.8),
            s3_key: s.9.into(), video_optimized: String::new(),
            transcode_status: String::new(), featured: true, sort_order: i as i32,
        })?;
    }
    db.backfill_group_images()?;
    }
    let defaults = [
        ("display_name", "YourName"),
        ("title", "摄影 / 摄像师"),
        ("phone", "13800000000"),
        ("wechat", "your_wechat_id"),
        ("email", "your@email.com"),
        ("columns", "4"),
        ("show_videos", "1"),
        ("show_photos", "1"),
        ("minimal_cards", "1"),
        // 有 ffmpeg 时自动把本地视频转为 H.264/AAC + faststart 派生版本。
        ("video_transcode", "1"),
        // 存储后端：local = 文件存服务器 uploads 目录（真实可用，默认）；s3 = 仅保留配置占位。
        ("storage_backend", "local"),
        ("s3_enabled", "0"),
        ("s3_endpoint", "https://s3.ap-east-1.amazonaws.com"),
        ("s3_bucket", "your-bucket-name"),
        ("s3_access_key", "AKIAIOSFODNN7EXAMPLE"),
        ("s3_secret_key", "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
        ("s3_cdn_domain", "https://cdn.example.com"),
        ("s3_photo_prefix", "photos/"),
        ("s3_video_prefix", "videos/"),
    ];
    for (k, v) in defaults {
        if db.get_setting(k)?.is_none() {
            db.set_setting(k, v)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insert(db: &Database, title: &str, media_type: &str, sort_order: i32) -> i64 {
        let conn = db.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO works(title,media_type,sort_order) VALUES (?1,?2,?3)",
            params![title, media_type, sort_order],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn ids_by_type(db: &Database, media_type: &str) -> Vec<i64> {
        db.list_works(false)
            .unwrap()
            .into_iter()
            .filter(|w| w.media_type == media_type)
            .map(|w| w.id)
            .collect()
    }

    #[test]
    fn move_work_only_reorders_same_media_type() {
        let db = Database::open(std::path::Path::new(":memory:")).unwrap();
        let v1 = insert(&db, "v1", "video", 0);
        let p1 = insert(&db, "p1", "photo", 1);
        let v2 = insert(&db, "v2", "video", 2);
        let p2 = insert(&db, "p2", "photo", 3);

        // 视频上移只和上一个视频交换，照片顺序保持不变。
        assert!(db.move_work(v2, true).unwrap());
        assert_eq!(ids_by_type(&db, "video"), vec![v2, v1]);
        assert_eq!(ids_by_type(&db, "photo"), vec![p1, p2]);
        assert!(!db.move_work(v2, true).unwrap());

        // 照片下移也只影响照片组。
        assert!(db.move_work(p1, false).unwrap());
        assert_eq!(ids_by_type(&db, "photo"), vec![p2, p1]);
        assert_eq!(ids_by_type(&db, "video"), vec![v2, v1]);
    }

    #[test]
    fn set_settings_updates_all_fields_together() {
        let db = Database::open(std::path::Path::new(":memory:")).unwrap();
        let mut values = std::collections::HashMap::new();
        values.insert("email".to_string(), "a@example.com".to_string());
        values.insert("avatar".to_string(), "assets/img/avatar.jpg".to_string());
        db.set_settings(&values).unwrap();
        assert_eq!(db.get_setting("email").unwrap().as_deref(), Some("a@example.com"));
        assert_eq!(
            db.get_setting("avatar").unwrap().as_deref(),
            Some("assets/img/avatar.jpg")
        );

        values.insert("email".to_string(), "b@example.com".to_string());
        db.set_settings(&values).unwrap();
        assert_eq!(db.get_setting("email").unwrap().as_deref(), Some("b@example.com"));
    }

    #[test]
    fn bulk_set_series_updates_videos_and_photos() {
        let db = Database::open(std::path::Path::new(":memory:")).unwrap();
        let video = insert(&db, "v1", "video", 0);
        let photo = insert(&db, "p1", "photo", 1);
        assert_eq!(
            db.bulk_set_series(&[video, photo], "城市系列").unwrap(),
            2
        );
        let series: Vec<String> = db
            .list_works(false)
            .unwrap()
            .into_iter()
            .map(|w| w.series)
            .collect();
        assert_eq!(series, vec!["城市系列", "城市系列"]);
    }

    #[test]
    fn rename_and_clear_series_update_whole_group() {
        let db = Database::open(std::path::Path::new(":memory:")).unwrap();
        let a = insert(&db, "a", "video", 0);
        let b = insert(&db, "b", "photo", 1);
        let c = insert(&db, "c", "photo", 2);
        db.bulk_set_series(&[a, b], "旧系列").unwrap();
        db.bulk_set_series(&[c], "新系列").unwrap();

        // 重命名到已有系列时合并两组。
        assert_eq!(db.rename_series("旧系列", "新系列").unwrap(), 2);
        let series: Vec<String> = db
            .list_works(false)
            .unwrap()
            .into_iter()
            .map(|w| w.series)
            .collect();
        assert_eq!(series, vec!["新系列", "新系列", "新系列"]);

        // 单组清空与批量清空都只影响指定作品。
        assert_eq!(db.rename_series("新系列", "").unwrap(), 3);
        db.bulk_set_series(&[a], "保留").unwrap();
        assert_eq!(db.bulk_clear_series(&[b, c]).unwrap(), 2);
        let series: Vec<String> = db
            .list_works(false)
            .unwrap()
            .into_iter()
            .map(|w| w.series)
            .collect();
        assert_eq!(series, vec!["保留", "", ""]);
    }
}
