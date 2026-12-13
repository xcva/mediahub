//! 运行时配置：全部来自环境变量，容器内由 docker-compose 注入。
use std::env;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Config {
    /// 监听地址，默认 0.0.0.0:8080
    pub addr: String,
    /// 数据库文件路径
    pub db_path: PathBuf,
    /// 静态资源目录（编译进镜像的 assets）
    pub assets_dir: PathBuf,
    /// 本地上传目录；默认放在数据库同级的 uploads 下，随数据卷持久化
    pub upload_dir: PathBuf,
    /// 站点子路径，如 /portfolio；空表示根路径
    pub base_path: String,
    /// 管理员账号
    pub admin_user: String,
    /// 登录会话签名密钥（生产必须替换）
    pub session_secret: Vec<u8>,
    /// 信任反代传来的 X-Forwarded-For（nginx 场景开启）
    pub trust_proxy: bool,
    /// 会话有效期（小时）
    pub session_hours: i64,
    /// HTTPS 反代时给 Cookie 加 Secure 标志
    pub cookie_secure: bool,
}

impl Config {
    pub fn from_env() -> Self {
        let base_path = normalize_base_path(&env::var("BASE_PATH").unwrap_or_default());
        let secret_seed = env::var("SESSION_SECRET")
            .unwrap_or_else(|_| "mediahub-dev-secret-CHANGE-ME-in-production".to_string());
        let db_path = PathBuf::from(
            env::var("DB_PATH").unwrap_or_else(|_| "/app/data/mediahub.db".to_string()),
        );
        let default_upload_dir = db_path
            .parent()
            .map(|p| p.join("uploads"))
            .unwrap_or_else(|| PathBuf::from("/app/data/uploads"));

        Self {
            addr: env::var("ADDR").unwrap_or_else(|_| "0.0.0.0:8789".to_string()),
            db_path,
            upload_dir: PathBuf::from(
                env::var("UPLOAD_DIR").unwrap_or_else(|_| default_upload_dir.to_string_lossy().into()),
            ),
            assets_dir: PathBuf::from(
                env::var("ASSETS_DIR").unwrap_or_else(|_| "/app/assets".to_string()),
            ),
            base_path,
            admin_user: env::var("ADMIN_USER").unwrap_or_else(|_| "admin".to_string()),
            session_secret: secret_seed.into_bytes(),
            trust_proxy: env::var("TRUST_PROXY")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(true), // 默认信任：本方案前置 nginx
            session_hours: env::var("SESSION_HOURS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(72),
            cookie_secure: env::var("COOKIE_SECURE")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false),
        }
    }

    /// Cookie 的 Path：子路径部署时必须是 /portfolio/，否则 cookie 不会随请求发送
    pub fn cookie_path(&self) -> String {
        if self.base_path.is_empty() {
            "/".to_string()
        } else {
            format!("{}/", self.base_path)
        }
    }
}

/// 规范化为 `/xxx` 或空串，去掉首尾斜杠
pub fn normalize_base_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('/');
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("/{trimmed}")
    }
}
