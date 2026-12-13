//! 登录鉴权 + 防爆破。
//!
//! 策略（按需求：仅 IP 计数，递增封禁）：
//!   - 同一 IP 累计失败达到 3 次 -> 封禁 1 分钟
//!   - 之后每多失败一次，封禁时间递增：1min -> 5min -> 15min -> 1h -> 24h（封顶）
//!   - 封禁期内直接拒绝，不校验密码（避免计时侧信道）
//!   - 成功登录清零该 IP 的失败记录
//!   - 计数维度是 IP（不区分账号），满足"仅 IP"的选择
use crate::config::Config;
use crate::db::Database;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Argon2, Params};
use chrono::Utc;
use dioxus_fullstack_core::FullstackContext;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::sync::Arc;

type HmacSha256 = Hmac<Sha256>;

#[derive(Clone)]
pub struct AuthState {
    pub db: Arc<Database>,
    pub cfg: Arc<Config>,
    /// 生成的 argon2 密码哈希（启动时由 ADMIN_PASSWORD 或默认口令生成）
    pub password_hash: Arc<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LoginError {
    /// 账号或密码错误（模糊提示）
    InvalidCredentials,
    /// 已被封禁，返回剩余秒数
    Banned(i64),
    /// 内部错误
    Internal,
}

impl LoginError {
    pub fn message(&self) -> String {
        match self {
            LoginError::InvalidCredentials => "账号或密码错误，请重试".to_string(),
            LoginError::Banned(secs) => format!(
                "尝试次数过多，账号已被临时锁定，请在 {} 秒后重试",
                (*secs).max(1)
            ),
            LoginError::Internal => "服务暂时不可用，请稍后再试".to_string(),
        }
    }
}

/// 递增封禁阶梯（秒）：达到 3 次后按下标取值，超出用最后一个
const BAN_LADDER: &[i64] = &[
    60,       // 第 3 次失败：1 分钟
    300,      // 第 4 次：5 分钟
    900,      // 第 5 次：15 分钟
    3600,     // 第 6 次：1 小时
    86400,    // 第 7 次及以后：24 小时封顶
];
const FAIL_THRESHOLD: i64 = 3;

impl AuthState {
    pub fn new(db: Arc<Database>, cfg: Arc<Config>) -> Self {
        let password_hash = hash_password(
            &std::env::var("ADMIN_PASSWORD")
                .unwrap_or_else(|_| "ChangeMe123!".to_string()),
        )
        .expect("hash admin password");
        Self { db, cfg, password_hash: Arc::new(password_hash) }
    }

    /// 从 server function 的请求上下文提取真实 IP。
    /// 前置 nginx 时信任 X-Forwarded-For 的最左值；否则用 socket 地址。
    pub fn client_ip(&self, ctx: &FullstackContext) -> String {
        let parts = ctx.parts_mut();
        if self.cfg.trust_proxy {
            if let Some(xff) = parts.headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
                if let Some(first) = xff.split(',').next() {
                    let ip = first.trim();
                    if !ip.is_empty() {
                        return ip.to_string();
                    }
                }
            }
        }
        parts
            .extensions
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .map(|ci| ci.0.ip().to_string())
            .unwrap_or_else(|| "unknown".to_string())
    }

    /// 校验登录。返回 Ok(()) 表示成功；失败时返回 LoginError。
    pub fn login(&self, ip: &str, username: &str, password: &str) -> Result<(), LoginError> {
        let now = Utc::now().timestamp();
        let (fail_count, banned_until) = self.db.attempt_state(ip).map_err(|e| {
            tracing::error!("attempt_state failed: {e}");
            LoginError::Internal
        })?;

        // 封禁期内：直接拒绝
        if banned_until > now {
            return Err(LoginError::Banned(banned_until - now));
        }

        let user_ok = username == self.cfg.admin_user;
        let pass_ok = verify_password(password, &self.password_hash);

        if user_ok && pass_ok {
            if let Err(e) = self.db.clear_failures(ip) {
                tracing::warn!("clear_failures failed: {e}");
            }
            return Ok(());
        }

        // 失败：递增计数与封禁
        let new_count = fail_count + 1;
        let new_ban = if new_count >= FAIL_THRESHOLD {
            let idx = (new_count - FAIL_THRESHOLD) as usize;
            let dur = BAN_LADDER[idx.min(BAN_LADDER.len() - 1)];
            now + dur
        } else {
            0
        };
        if let Err(e) = self.db.record_failure(ip, new_count, new_ban, now) {
            tracing::error!("record_failure failed: {e}");
        }

        // 第 3 次失败也告知已被封禁
        if new_ban > now {
            Err(LoginError::Banned(new_ban - now))
        } else {
            Err(LoginError::InvalidCredentials)
        }
    }

    /// 生成签名会话 value：base64(username)|exp|hex(hmac)
    pub fn make_session(&self, username: &str) -> String {
        let exp = Utc::now().timestamp() + self.cfg.session_hours * 3600;
        let payload = format!("{}|{}", username, exp);
        let sig = Self::sign(&self.cfg.session_secret, &payload);
        format!("{}|{}", payload, sig)
    }

    /// 校验会话签名与有效期
    pub fn verify_session(&self, value: &str) -> bool {
        let parts: Vec<&str> = value.splitn(3, '|').collect();
        if parts.len() != 3 {
            return false;
        }
        let payload = format!("{}|{}", parts[0], parts[1]);
        let expected = Self::sign(&self.cfg.session_secret, &payload);
        if expected != parts[2] {
            return false;
        }
        let exp: i64 = match parts[1].parse() {
            Ok(v) => v,
            Err(_) => return false,
        };
        exp > Utc::now().timestamp() && parts[0] == self.cfg.admin_user
    }

    fn sign(secret: &[u8], payload: &str) -> String {
        let mut mac = HmacSha256::new_from_slice(secret).expect("hmac key");
        mac.update(payload.as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }
}

pub fn hash_password(password: &str) -> argon2::password_hash::Result<String> {
    let salt = SaltString::generate(&mut argon2::password_hash::rand_core::OsRng);
    let argon = Argon2::new(
        argon2::Algorithm::Argon2id,
        argon2::Version::V0x13,
        Params::DEFAULT,
    );
    Ok(argon.hash_password(password.as_bytes(), &salt)?.to_string())
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    match PasswordHash::new(hash) {
        Ok(parsed) => Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok(),
        Err(_) => false,
    }
}
