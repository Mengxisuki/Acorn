//! Oak 桌面令牌（PAT）的本机存放。
//!
//! - 令牌明文：macOS 钥匙串 / Windows 凭据管理器（`secret_store`）；其他平台没有处处可用的
//!   钥匙串，写在应用目录下仅本人可读（0600）的文件里。
//! - 到期时间等非秘密信息：数据库 settings 表，便于界面展示“何时需要重新登录”。
//!
//! 令牌格式固定为 `nap_` + 43 位 base62（Oak PAT 契约）；写入前校验，既拒绝坏数据，
//! 也保证它可以安全放进 `security -i` 的引号里。

// 到期时间写在主数据库 settings 表，和其他应用设置一样随数据目录走。
use crate::database::Database;

use super::OakError;

/// 钥匙串 service / 凭据目标名前缀
#[cfg(any(target_os = "macos", windows))]
const SECRET_SERVICE: &str = "acorn-oak";
/// 钥匙串 account：每台机器只保存一个 Oak 登录
#[cfg(any(target_os = "macos", windows))]
const SECRET_ACCOUNT: &str = "desktop";
/// settings 表里记录令牌到期时间（Unix 秒）的键
// 到期时间不是秘密，可以随数据库备份导出。
const EXPIRES_AT_KEY: &str = "oak.token_expires_at";

/// 一次登录换得的令牌及其到期时间
#[derive(Debug, Clone, PartialEq, Eq)]
// 不实现 Serialize：令牌明文不应出现在任何序列化输出（日志、导出）里。
pub(crate) struct OakCredential {
    /// Oak PAT 明文（`nap_` 前缀）
    pub token: String,
    /// 到期时间（Unix 秒），0 表示未知
    pub expires_at: i64,
}

/// Oak PAT 的格式：`nap_` 加 43 位 base62。
// 只做格式校验；令牌是否仍有效由 Oak 在请求时判定（失效返回 401）。
pub(crate) fn is_valid_token(token: &str) -> bool {
    token
        .strip_prefix("nap_")
        .is_some_and(|rest| rest.len() == 43 && rest.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// 读取已保存的登录；没有登录返回 `None`。钥匙串读失败要报错，不能当成“未登录”。
pub(crate) fn load(db: &Database) -> Result<Option<OakCredential>, OakError> {
    // 以钥匙串里有没有令牌为准判断是否登录；到期时间只是附带信息。
    let Some(token) = read_secret()? else {
        return Ok(None);
    };
    // 钥匙串里的值被外部改坏时报错，而不是带着坏令牌去请求 Oak。
    if !is_valid_token(&token) {
        return Err(OakError::Storage("stored Oak token is malformed".into()));
    }
    let expires_at = db
        .get_setting(EXPIRES_AT_KEY)
        .map_err(|error| OakError::Storage(error.to_string()))?
        // 到期时间缺失或损坏时记为 0（未知），只影响界面展示，不影响能否调用 Oak。
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(0);
    Ok(Some(OakCredential { token, expires_at }))
}

/// 保存新登录；先写令牌再写到期时间，任一步失败都返回错误。
pub(crate) fn save(db: &Database, credential: &OakCredential) -> Result<(), OakError> {
    // Oak 返回的令牌格式不对时拒绝保存，按协议错误处理。
    if !is_valid_token(&credential.token) {
        return Err(OakError::Protocol("Oak returned a malformed token".into()));
    }
    // 令牌写入失败时不写到期时间，避免留下“有到期时间却没有令牌”的半成品。
    write_secret(&credential.token)?;
    db.set_setting(EXPIRES_AT_KEY, &credential.expires_at.to_string())
        .map_err(|error| OakError::Storage(error.to_string()))
}

/// 清除本机登录（令牌与到期时间）
pub(crate) fn clear(db: &Database) -> Result<(), OakError> {
    // 先删令牌：即使后续删除到期时间失败，本机也已经不再持有可用凭据。
    delete_secret()?;
    db.delete_setting(EXPIRES_AT_KEY)
        .map_err(|error| OakError::Storage(error.to_string()))
}

#[cfg(any(target_os = "macos", windows))]
// 钥匙串不可用（用户拒绝授权等）要报错，不能当作未登录而让用户反复登录。
fn read_secret() -> Result<Option<String>, OakError> {
    crate::secret_store::read(SECRET_SERVICE, SECRET_ACCOUNT)
        .map_err(|error| OakError::Storage(error.to_string()))
}

#[cfg(any(target_os = "macos", windows))]
fn write_secret(token: &str) -> Result<(), OakError> {
    crate::secret_store::write(SECRET_SERVICE, SECRET_ACCOUNT, token)
        .map_err(|error| OakError::Storage(error.to_string()))
}

#[cfg(any(target_os = "macos", windows))]
fn delete_secret() -> Result<(), OakError> {
    crate::secret_store::delete(SECRET_SERVICE, SECRET_ACCOUNT)
        .map_err(|error| OakError::Storage(error.to_string()))
}

/// 没有系统钥匙串的平台：令牌存在应用目录下 0600 的文件里。
#[cfg(not(any(target_os = "macos", windows)))]
// 放在应用数据目录，随“数据目录”设置一起移动。
fn secret_path() -> std::path::PathBuf {
    crate::config::get_app_config_dir().join("oak-token")
}

#[cfg(not(any(target_os = "macos", windows)))]
fn read_secret() -> Result<Option<String>, OakError> {
    match std::fs::read_to_string(secret_path()) {
        Ok(value) => Ok(Some(value.trim().to_string()).filter(|value| !value.is_empty())),
        // 文件不存在即未登录。
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(OakError::Storage(error.to_string())),
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn write_secret(token: &str) -> Result<(), OakError> {
    // 原子写入且权限 0600，同机其他用户不可读。
    crate::config::atomic_write_private(&secret_path(), token.as_bytes())
        .map_err(|error| OakError::Storage(error.to_string()))
}

#[cfg(not(any(target_os = "macos", windows)))]
fn delete_secret() -> Result<(), OakError> {
    match std::fs::remove_file(secret_path()) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(OakError::Storage(error.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    // 包含引号的值会破坏 `security -i` 的命令行，必须在写入前拒绝。
    fn accepts_only_the_oak_pat_format() {
        let valid = format!("nap_{}", "a".repeat(43));
        assert!(is_valid_token(&valid));
        for invalid in [
            "nap_short".to_string(),
            format!("sk-{}", "a".repeat(43)),
            format!("nap_{}\"", "a".repeat(42)),
            format!("nap_{}", "a".repeat(44)),
        ] {
            assert!(!is_valid_token(&invalid), "{invalid}");
        }
    }
}
