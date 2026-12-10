//! Oak 平台接入：账号登录、API Key 与模型目录、把 Key 写进各工具配置。
//!
//! 模块划分：
//! - [`endpoints`]：内置线路与按“API 信息”顺延的请求发送；
//! - [`login`]：浏览器授权（回环地址 + PKCE）与令牌换取；
//! - [`credential`]：桌面令牌的本机存放（系统钥匙串）；
//! - [`api`]：用令牌读取账号、Key、模型目录；
//! - [`tools`]：各工具支持的协议、接口地址与托管卡写入。
//!
//! Tauri 命令在 `commands::oak`，这里只提供不依赖窗口的业务流程。

// 子模块按职责拆分，对外只暴露本文件中的流程函数与类型。
pub(crate) mod api;
pub(crate) mod credential;
pub(crate) mod endpoints;
pub(crate) mod login;
pub(crate) mod tools;

// 登录任务句柄用标准库 Mutex 保存：只在开始 / 取消登录时短暂持有。
use std::sync::Mutex;

use serde::Serialize;

use crate::database::Database;
use crate::error::AppError;

/// Oak 相关失败。序列化为 `{ code, message }`，界面按 code 翻译，message 保留服务端原因。
#[derive(Debug, thiserror::Error, Serialize)]
#[serde(tag = "code", content = "message", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OakError {
    /// 所有线路都连不上或超时
    #[error("Oak network error: {0}")]
    /// 所有线路都连不上或超时
    Network(String),
    /// Oak 返回 `success=false`，内容是服务端给出的原因
    #[error("Oak rejected the request: {0}")]
    Server(String),
    /// 响应格式不符合预期
    #[error("Unexpected Oak response: {0}")]
    Protocol(String),
    /// 本机存储（钥匙串、数据库）读写失败
    #[error("Local storage error: {0}")]
    Storage(String),
    /// 请求参数不合法（协议、模型不在目录中等）
    #[error("{0}")]
    InvalidInput(String),
    /// 写入工具配置失败
    #[error("{0}")]
    Apply(String),
    /// 令牌失效或被撤销，需要重新登录
    #[error("Oak sign-in has expired")]
    Unauthorized,
    /// 尚未登录
    #[error("Not signed in to Oak")]
    NotSignedIn,
    /// 用户在网页上拒绝授权
    #[error("Authorization was denied")]
    Denied,
    /// 用户取消或开始了新的登录
    #[error("Sign-in was cancelled")]
    Cancelled,
    /// 等待浏览器授权超时
    #[error("Sign-in timed out")]
    Timeout,
}

// 写入工具配置复用 ProviderService，它的错误统一归为 Apply 并保留原文。
impl From<AppError> for OakError {
    fn from(error: AppError) -> Self {
        Self::Apply(error.to_string())
    }
}

/// 界面展示的登录状态
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
// 账号信息每次都向 Oak 现取，不在本机缓存，避免展示过期的账号名。
pub struct OakStatus {
    /// 本机是否持有有效令牌
    pub signed_in: bool,
    /// 登录账号；未登录时为空
    pub account: Option<api::OakAccount>,
    /// 令牌到期时间（Unix 秒）；0 表示本机没有记录
    pub expires_at: i64,
}

impl OakStatus {
    // 未登录状态的统一构造，避免各处手写字段。
    fn signed_out() -> Self {
        Self {
            signed_in: false,
            account: None,
            expires_at: 0,
        }
    }
}

/// 进行中的登录任务；开始新登录或取消时中止旧任务，避免两个回调监听同时等待。
// 同一时间只允许一个登录在等待浏览器回调。
static LOGIN_TASK: Mutex<Option<tokio::task::AbortHandle>> = Mutex::new(None);

// 中止旧任务会关闭它的回调监听端口，旧授权页回跳时会连接失败，不会误用。
fn replace_login_task(handle: Option<tokio::task::AbortHandle>) {
    let mut current = LOGIN_TASK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(previous) = current.take() {
        previous.abort();
    }
    *current = handle;
}

/// 取消进行中的登录（没有进行中的登录时什么也不做）
// 把句柄替换为 None 即中止旧任务。
pub(crate) fn cancel_login() {
    replace_login_task(None);
}

/// 浏览器授权登录。`open_browser` 由调用方提供（需要窗口句柄），这里只负责流程本身。
///
/// 成功后令牌写入钥匙串并返回最新状态；用户拒绝、超时、取消都返回对应错误，不保存任何内容。
pub(crate) async fn sign_in<F>(db: &Database, open_browser: F) -> Result<OakStatus, OakError>
where
    F: FnOnce(&str) -> Result<(), String>,
{
    // 先准备好随机参数与监听端口，再打开浏览器：浏览器回跳时监听一定已经就绪。
    let secrets = login::LoginSecrets::generate()?;
    let (listener, redirect_uri) = login::bind_callback().await?;
    // 授权页与换取接口使用同一条线路；code 存在 Oak 共享数据库里，换线也能换取。
    let base = endpoints::bases()
        .await
        .into_iter()
        .next()
        .ok_or_else(|| OakError::Network("no Oak address available".into()))?;
    // 设备名会出现在 Oak 授权页和令牌列表里。
    let url = login::authorize_url(&base, &redirect_uri, &secrets, &login::device_name())?;

    // 等待回调放进独立任务，才能被“取消登录”或新的登录中止。
    let state = secrets.state.clone();
    let waiter = tokio::spawn(async move {
        tokio::time::timeout(
            login::LOGIN_TIMEOUT,
            login::wait_for_callback(listener, &state),
        )
        .await
    });
    replace_login_task(Some(waiter.abort_handle()));
    // 浏览器打不开时立即中止等待，不让用户空等五分钟。
    if let Err(error) = open_browser(&url) {
        cancel_login();
        return Err(OakError::Apply(format!(
            "Failed to open the browser: {error}"
        )));
    }

    // 区分超时、取消与其他失败，界面据此显示不同提示（取消不弹错误）。
    let code = match waiter.await {
        Ok(Ok(result)) => result?,
        Ok(Err(_elapsed)) => return Err(OakError::Timeout),
        Err(join) if join.is_cancelled() => return Err(OakError::Cancelled),
        Err(join) => return Err(OakError::Protocol(join.to_string())),
    };
    // 换取成功才保存令牌；换取失败时本机不留任何登录信息。
    let issued = login::exchange(&code, &secrets.verifier, &redirect_uri).await?;
    // 令牌写入钥匙串；到期时间写入数据库。
    credential::save(
        db,
        &credential::OakCredential {
            token: issued.token,
            expires_at: issued.expires_at,
        },
    )?;
    status(db).await
}

/// 读取登录状态；令牌已失效时清除本机登录并返回未登录。
// 网络失败直接返回错误，不能把“暂时连不上 Oak”显示成“未登录”。
pub(crate) async fn status(db: &Database) -> Result<OakStatus, OakError> {
    let Some(saved) = credential::load(db)? else {
        return Ok(OakStatus::signed_out());
    };
    match api::account(&saved.token).await {
        Ok(account) => Ok(OakStatus {
            signed_in: true,
            account: Some(account),
            expires_at: saved.expires_at,
        }),
        // 令牌已失效：清掉本机记录，返回未登录，让界面显示登录卡。
        Err(OakError::Unauthorized) => {
            credential::clear(db)?;
            Ok(OakStatus::signed_out())
        }
        Err(error) => Err(error),
    }
}

/// 取当前令牌；未登录返回 [`OakError::NotSignedIn`]。
// 需要令牌的命令统一入口，未登录时返回明确的错误码。
pub(crate) fn require_token(db: &Database) -> Result<String, OakError> {
    credential::load(db)?
        .map(|saved| saved.token)
        .ok_or(OakError::NotSignedIn)
}

/// 令牌在调用中被判定失效时清除本机登录，让界面回到登录页；其余错误原样返回。
// 所有用令牌的命令都经过这里，保证令牌失效后本机状态与 Oak 一致。
pub(crate) fn forget_if_unauthorized<T>(
    db: &Database,
    result: Result<T, OakError>,
) -> Result<T, OakError> {
    if matches!(result, Err(OakError::Unauthorized)) {
        credential::clear(db)?;
    }
    result
}

/// 退出结果：`revoked=false` 表示本机已退出，但 Oak 未确认撤销令牌（例如网络不通），
/// 界面应提示用户到 Oak 网页的“个人访问令牌”里手动撤销。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignOutResult {
    pub revoked: bool,
}

/// 退出登录：先请求 Oak 撤销令牌，无论成败都清除本机登录。
// 本机清除不依赖网络：断网时也能退出，撤销结果单独告诉界面。
pub(crate) async fn sign_out(db: &Database) -> Result<SignOutResult, OakError> {
    let Some(saved) = credential::load(db)? else {
        return Ok(SignOutResult { revoked: true });
    };
    // 撤销失败只记日志并告知界面，不阻止本机退出。
    let revoked = match api::revoke(&saved.token).await {
        Ok(()) => true,
        Err(error) => {
            log::warn!("[Oak] 撤销桌面令牌失败，仅清除本机登录: {error}");
            false
        }
    };
    credential::clear(db)?;
    Ok(SignOutResult { revoked })
}
