//! Oak 控制台接口：用桌面 PAT 读取账号、API Key 与模型目录。
//!
//! 所有响应都是 Oak 的 `{ success, message, data }` 外层；`success=false` 时把服务端的
//! 原因原样交给界面，不当成空数据。401 统一映射为 [`OakError::Unauthorized`]，
//! 由上层清除本机登录并提示重新授权。

use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::{endpoints, OakError};

/// 普通读取的超时
// 超时按单条线路计算；线路故障时 endpoints::send 会换下一条重新计时。
const READ_TIMEOUT: Duration = Duration::from_secs(20);
/// 一次读取的 Key 数量上限；Oak 默认每人最多几十个 Key，一页即可覆盖
// 超过一页的情况视为异常配置，届时再分页读取。
const KEY_PAGE_SIZE: u32 = 100;

#[derive(Debug, Deserialize)]
// Oak 控制台接口统一的外层格式；message 是可直接展示给用户的原因。
struct Envelope<T> {
    #[serde(default)]
    // Oak 业务结果；HTTP 200 也可能是 success=false。
    success: bool,
    #[serde(default)]
    // 失败原因，可能为空。
    message: Option<String>,
    // 业务数据；部分写接口成功时为空。
    data: Option<T>,
}

/// 发送带令牌的请求并校验外层 `success`，返回可能为空的 `data`。
/// `idempotent` 决定能否在线路故障时换线重试。
async fn call_envelope<T, F>(token: &str, idempotent: bool, build: F) -> Result<Option<T>, OakError>
where
    T: DeserializeOwned,
    F: Fn(&str) -> reqwest::RequestBuilder,
{
    let response = endpoints::send(idempotent, |base| {
        build(base).bearer_auth(token).timeout(READ_TIMEOUT)
    })
    .await?;
    // 401 单独识别：令牌过期或被网页撤销，界面需要回到登录卡，而不是显示通用错误。
    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err(OakError::Unauthorized);
    }
    // 记录 HTTP 状态，便于在响应格式异常时定位。
    let status = response.status();
    let envelope: Envelope<T> = response
        .json()
        .await
        .map_err(|error| OakError::Protocol(format!("HTTP {status}: {error}")))?;
    if !envelope.success {
        return Err(OakError::Server(
            envelope.message.unwrap_or_else(|| format!("HTTP {status}")),
        ));
    }
    Ok(envelope.data)
}

/// 同 [`call_envelope`]，但要求响应必须带 `data`。
async fn call<T, F>(token: &str, idempotent: bool, build: F) -> Result<T, OakError>
where
    T: DeserializeOwned,
    F: Fn(&str) -> reqwest::RequestBuilder,
{
    call_envelope(token, idempotent, build)
        .await?
        .ok_or_else(|| OakError::Protocol("Oak response has no data".into()))
}

/// 当前登录账号的展示信息
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
// 只取展示需要的字段，余额等信息以 Oak 网页为准，桌面端不缓存。
pub struct OakAccount {
    pub username: String,
    #[serde(default, alias = "display_name")]
    /// 显示名；用户没设置时为空，界面回退显示用户名
    pub display_name: String,
    #[serde(default)]
    /// 用户分组，决定可用模型与价格
    pub group: String,
}

// 同时用于校验令牌是否仍有效（登录状态查询会调用它）。
pub(crate) async fn account(token: &str) -> Result<OakAccount, OakError> {
    call(token, true, |base| {
        crate::proxy::http_client::get().get(format!("{base}/api/user/self"))
    })
    .await
}

/// Oak 上的一个模型调用 Key（列表里是脱敏后的，不含明文）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
// 列表接口返回的 Key 已脱敏，不含明文；明文只在写入工具前通过 reveal 现取。
pub struct OakKey {
    pub id: i64,
    pub name: String,
    /// 1=启用；其余为禁用、过期、额度用尽等不可用状态
    pub status: i64,
    /// -1 表示永不过期（Unix 秒）
    #[serde(alias = "expired_time")]
    pub expired_time: i64,
    #[serde(default, alias = "unlimited_quota")]
    /// 是否不限额度
    pub unlimited_quota: bool,
    #[serde(default, alias = "remain_quota")]
    /// 剩余额度（Oak 内部额度单位），仅在限额时有意义
    pub remain_quota: i64,
    #[serde(default)]
    pub group: String,
}

#[derive(Debug, Deserialize)]
// Oak 分页结构中只需要 items。
struct KeyPage {
    #[serde(default)]
    items: Vec<OakKey>,
}

// 只读取第一页：Oak 对每个用户的 Key 数量有上限，单页足以覆盖。
pub(crate) async fn list_keys(token: &str) -> Result<Vec<OakKey>, OakError> {
    let page: KeyPage = call(token, true, |base| {
        crate::proxy::http_client::get()
            .get(format!("{base}/api/token/"))
            .query(&[("p", "1"), ("size", &KEY_PAGE_SIZE.to_string())])
    })
    .await?;
    Ok(page.items)
}

/// 新建一个不限额度、永不过期的 Key；额度与分组仍受 Oak 账号本身约束。
// 新建是写操作，`idempotent=false`：线路已收到请求时不再换线重放，避免重复创建。
pub(crate) async fn create_key(token: &str, name: &str) -> Result<OakKey, OakError> {
    // 额度与有效期交给 Oak 账号管理，Key 本身不设额外限制；分组留空表示使用账号默认分组。
    let body = serde_json::json!({
        "name": name,
        "remain_quota": 0,
        "unlimited_quota": true,
        "expired_time": -1,
        "group": "",
    });
    call(token, false, |base| {
        crate::proxy::http_client::get()
            .post(format!("{base}/api/token/"))
            .json(&body)
    })
    .await
}

#[derive(Debug, Deserialize)]
// reveal 接口返回不带前缀的明文 Key。
struct RevealedKey {
    key: String,
}

/// 读取 Key 明文，并统一成 `sk-` 前缀（Oak 存储时不带前缀）。
// 明文只返回给调用方用于写入工具配置，不缓存、不写日志。
pub(crate) async fn reveal_key(token: &str, key_id: i64) -> Result<String, OakError> {
    let revealed: RevealedKey = call(token, true, |base| {
        crate::proxy::http_client::get().post(format!("{base}/api/token/{key_id}/key"))
    })
    .await?;
    // 空 Key 说明 Oak 响应异常，不能写进工具配置。
    let key = revealed.key.trim();
    if key.is_empty() {
        return Err(OakError::Protocol("Oak returned an empty API key".into()));
    }
    Ok(if key.starts_with("sk-") {
        key.to_string()
    } else {
        format!("sk-{key}")
    })
}

#[derive(Debug, Deserialize)]
// 只关心 legacy：它决定模型目录走账号目录还是 Key 自己的来源策略。
struct PolicyView {
    #[serde(default)]
    legacy: bool,
}

#[derive(Debug, Deserialize)]
struct KeyModels {
    #[serde(default)]
    models: Vec<KeyModel>,
}

#[derive(Debug, Deserialize)]
// 字段含义见 Oak `controller/resource_models.go`：platform_protocols 是平台渠道能力，
// protocols 合并了私有挂靠来源，verified 表示挂靠账号已用 Responses 实测通过。
struct KeyModel {
    id: String,
    #[serde(default)]
    protocols: Vec<String>,
    #[serde(default)]
    verified: bool,
    #[serde(default)]
    platform_protocols: Vec<String>,
}

/// 某个 Key 可用的一个模型及其可用协议（Oak 协议名：claude / responses / chat_completions / gemini）
#[derive(Debug, Clone, PartialEq, Eq)]
// 统一成“模型 + 可用协议”，上层按工具支持的协议分组，不需要知道 Oak 的策略细节。
pub(crate) struct CatalogModel {
    pub id: String,
    /// `None`：历史 Key 走旧目录，Oak 不提供协议信息，任何协议都可尝试
    pub protocols: Option<Vec<String>>,
}

/// 读取 Key 的模型目录，规则与 Oak 网页的客户端导出一致：
/// 历史 Key（`legacy=true`）用账号模型目录；启用来源策略的 Key 只用它自己的权限交集，
/// 平台协议来自 `platform_protocols`，私有挂靠仅在 Responses 实测通过时计入 `responses`。
pub(crate) async fn key_models(token: &str, key_id: i64) -> Result<Vec<CatalogModel>, OakError> {
    // 先读策略判断走哪个目录；两个目录接口都只读，可以安全换线重试。
    let policy: PolicyView = call(token, true, |base| {
        crate::proxy::http_client::get().get(format!("{base}/api/hosting/tokens/{key_id}/policy"))
    })
    .await?;
    // 历史 Key 没有协议信息：保持 Oak 网页导出的既有行为，全部模型都可选。
    if policy.legacy {
        let ids: Vec<String> = call(token, true, |base| {
            crate::proxy::http_client::get().get(format!("{base}/api/user/models"))
        })
        .await?;
        return Ok(ids
            .into_iter()
            .map(|id| CatalogModel {
                id,
                protocols: None,
            })
            .collect());
    }
    // 启用来源策略的 Key 读取它自己的权限交集，不能退回账号目录。
    let catalog: KeyModels = call(token, true, |base| {
        crate::proxy::http_client::get().get(format!("{base}/api/hosting/tokens/{key_id}/models"))
    })
    .await?;
    Ok(catalog
        .models
        .into_iter()
        .map(|model| {
            // 只把实测通过的挂靠 Responses 计入，避免把未验证的挂靠协议当成可用。
            let mut protocols = model.platform_protocols;
            if model.verified
                && model.protocols.iter().any(|p| p == "responses")
                && !protocols.iter().any(|p| p == "responses")
            {
                protocols.push("responses".into());
            }
            CatalogModel {
                id: model.id,
                protocols: Some(protocols),
            }
        })
        .collect())
}

/// 退出登录时撤销本机令牌。令牌已失效（401）也算撤销完成；成功响应的 data 为空。
// 撤销只发一次：线路已收到请求时不重放。
pub(crate) async fn revoke(token: &str) -> Result<(), OakError> {
    match call_envelope::<serde_json::Value, _>(token, false, |base| {
        crate::proxy::http_client::get().delete(format!("{base}/api/desktop/token"))
    })
    .await
    {
        Ok(_) | Err(OakError::Unauthorized) => Ok(()),
        Err(error) => Err(error),
    }
}
