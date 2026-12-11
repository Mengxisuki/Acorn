//! Oak 平台地址：内置引导地址 + 平台“API 信息”下发的线路，按顺序顺延。
//!
//! 顺序规则：`/api/status` 的 `server_address` 在前，其后是 `api_info` 里的各条线路，
//! 最后补上内置引导地址兜底；同一来源（scheme + host + port）只保留一次。
//! 默认使用 `cn.oak.qingshukeji.top`，平台提供的其他线路按顺序尝试。
//!
//! 地址列表只在后端使用，不下发给界面：用户不能配置、修改或查看网关线路。

// 缓存用标准库 Mutex：临界区只做克隆和赋值，不跨 await 持锁。
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::OakError;

/// 内置引导地址：首次启动、或平台状态接口暂时不可用时用它们取线路列表。
const OAK_HOST: &str = "cn.oak.qingshukeji.top";
const BOOTSTRAP_BASES: &[&str] = &["https://cn.oak.qingshukeji.top"];
/// 线路列表的缓存时间；过期后下一次请求前重新读取平台状态。
const REFRESH_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// 读取平台状态的超时；只用于选线，不能拖慢正常请求太久。
const STATUS_TIMEOUT: Duration = Duration::from_secs(8);

/// 一份线路列表及其读取时间，用于判断是否需要重新读取平台状态。
struct Cached {
    /// 按优先级排列的线路地址
    bases: Vec<String>,
    /// 读取时间，用于判断是否过期
    fetched_at: Instant,
}

/// 进程内共享的线路缓存；`None` 表示本次启动还没成功读取过平台状态。
/// 不持久化：每次启动重新读取，避免平台已下线的旧线路长期残留。
static CACHE: Mutex<Option<Cached>> = Mutex::new(None);

#[derive(Debug, Deserialize)]
/// Oak `/api/status` 的外层；只解析选线需要的字段，其余字段忽略。
struct StatusEnvelope {
    #[serde(default)]
    success: bool,
    #[serde(default)]
    data: Option<StatusData>,
}

#[derive(Debug, Deserialize)]
/// 平台状态中与线路相关的部分：服务地址与“API 信息”面板配置。
/// 两个字段都可能缺失（管理员关闭 API 信息面板时没有 `api_info`）。
struct StatusData {
    #[serde(default)]
    /// Oak 系统设置里的服务地址，作为首选线路
    server_address: Option<String>,
    #[serde(default)]
    /// “API 信息”面板配置的线路列表
    api_info: Option<Vec<ApiInfo>>,
}

#[derive(Debug, Deserialize)]
/// API 信息面板的一条线路；只用 `url`，路由说明与描述只给网页展示。
struct ApiInfo {
    #[serde(default)]
    url: String,
}

/// 把平台下发的地址规范为 `https://host[:port]`。
/// 只接受 https 且不带路径、查询、用户信息的地址，防止被下发的数据把密钥引到别处的路径。
pub(crate) fn normalize_base(raw: &str) -> Option<String> {
    // 解析失败或不是合法 URL 的条目直接丢弃，不影响其他线路。
    let mut parsed = url::Url::parse(raw.trim()).ok()?;
    // 逐项拒绝：非 https、无主机、带用户名或密码、带查询、片段或路径。
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !matches!(parsed.path(), "" | "/")
    {
        return None;
    }
    // 平台状态仍可能返回迁移前的域名，统一到当前地址后再去重。
    if parsed.host_str() == Some("oak.qingshukeji.top") {
        parsed.set_host(Some(OAK_HOST)).ok()?;
    }
    // origin 会把主机名转成小写并去掉默认端口，保证同一线路去重时只算一次。
    Some(parsed.origin().ascii_serialization())
}

/// 按“服务地址 → API 信息线路 → 内置引导地址”的顺序合并并去重。
fn order_bases(server_address: Option<&str>, api_info: &[String]) -> Vec<String> {
    // 线路数量很少（通常两三条），线性查重即可，不必引入集合类型。
    let mut ordered = Vec::new();
    let candidates = server_address
        .into_iter()
        .chain(api_info.iter().map(String::as_str))
        // 内置地址放最后：平台下发的顺序优先，内置地址只作兜底。
        .chain(BOOTSTRAP_BASES.iter().copied());
    // 无效地址跳过，有效地址按首次出现的位置保留。
    for candidate in candidates {
        if let Some(base) = normalize_base(candidate) {
            if !ordered.contains(&base) {
                ordered.push(base);
            }
        }
    }
    ordered
}

/// 从一个地址读取平台状态并算出完整线路列表；失败返回 `None`，由调用方换下一个地址。
async fn fetch_bases_from(base: &str) -> Option<Vec<String>> {
    // 使用全局 HTTP 客户端，遵循用户在设置里配置的网络代理。
    let response = crate::proxy::http_client::get()
        .get(format!("{base}/api/status"))
        .timeout(STATUS_TIMEOUT)
        .send()
        .await
        .ok()?;
    // 非 2xx 视为这条线路不可用，换下一条读取；不把错误页面当成状态数据。
    if !response.status().is_success() {
        return None;
    }
    // 响应不是预期 JSON 时同样视为该线路不可用。
    let envelope: StatusEnvelope = response.json().await.ok()?;
    // `success=false` 时 data 不可信，同样按失败处理。
    let data = envelope.data.filter(|_| envelope.success)?;
    // API 信息面板关闭时没有该字段，按空列表处理。
    let api_info: Vec<String> = data
        .api_info
        .unwrap_or_default()
        .into_iter()
        .map(|info| info.url)
        .collect();
    Some(order_bases(data.server_address.as_deref(), &api_info))
}

/// 取当前的线路列表（第一项优先）。
///
/// 缓存过期时按已知顺序逐个读取平台状态；全部失败时：有旧列表就继续用旧列表并记日志，
/// 没有旧列表就退回内置引导地址——两者都是确定可用的 Oak 地址，不会把请求发去未知位置。
pub(crate) async fn bases() -> Vec<String> {
    // 先在锁内取出已知列表，再在锁外做网络请求，避免持锁等待网络。
    let known = {
        let cache = CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match cache.as_ref() {
            // 缓存未过期：直接使用，不访问网络。
            Some(cached) if cached.fetched_at.elapsed() < REFRESH_INTERVAL => {
                return cached.bases.clone();
            }
            // 缓存过期：用旧列表的顺序去读取新状态，旧列表里可用的线路最先尝试。
            Some(cached) => cached.bases.clone(),
            // 首次读取：只有内置引导地址可用。
            None => order_bases(None, &[]),
        }
    };
    // 任一线路读到状态就采用它给出的完整列表；所有线路给出的是同一份平台配置。
    for base in &known {
        if let Some(fresh) = fetch_bases_from(base).await {
            let mut cache = CACHE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *cache = Some(Cached {
                bases: fresh.clone(),
                fetched_at: Instant::now(),
            });
            return fresh;
        }
    }
    log::warn!("[Oak] 所有线路的平台状态都读取失败，沿用已知线路");
    known
}

/// 按线路顺序发送请求：网络层失败（连不上、超时）或网关类 5xx 时换下一条线路。
///
/// `idempotent=false` 的请求（如新建 Key）只在“连接没建立”时换线，
/// 已经发出的写请求不重放，避免在两条线路上各创建一次。
pub(crate) async fn send<F>(idempotent: bool, build: F) -> Result<reqwest::Response, OakError>
where
    F: Fn(&str) -> reqwest::RequestBuilder,
{
    // 记住最后一次失败原因，所有线路都失败时返回给调用方，便于界面提示与排查。
    let mut last_error = None;
    // 每条线路独立构造请求：`build` 只依赖线路地址，重试时不会携带上一条线路的状态。
    for base in bases().await {
        match build(&base).send().await {
            // 网关类 5xx 只对可重放的请求换线，写请求原样返回给调用方。
            Ok(response) if idempotent && is_gateway_failure(response.status()) => {
                log::warn!("[Oak] 线路返回 HTTP {}，尝试下一条", response.status());
                last_error = Some(OakError::Network(format!("HTTP {}", response.status())));
            }
            // 其余响应（含 4xx、401）交给调用方处理：这类错误换线路也不会变好。
            Ok(response) => return Ok(response),
            // 连接失败说明请求没有到达 Oak，任何请求都可以换线；超时则只对可重放请求换线。
            Err(error) if error.is_connect() || (idempotent && error.is_timeout()) => {
                log::warn!("[Oak] 线路不可用，尝试下一条: {error}");
                last_error = Some(OakError::Network(error.to_string()));
            }
            // 非连接类错误（如请求构造失败）换线路无意义，直接返回。
            Err(error) => return Err(OakError::Network(error.to_string())),
        }
    }
    Err(last_error.unwrap_or_else(|| OakError::Network("no Oak address available".into())))
}

/// 502/503/504 通常来自线路前置的网关，换一条线路有机会成功；其余状态码交给调用方。
fn is_gateway_failure(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 502..=504)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    // 服务地址与 API 信息里重复的线路只保留第一次出现的位置。
    fn server_address_comes_first_then_api_info_then_bootstrap() {
        let ordered = order_bases(
            Some("https://primary.example.com/"),
            &[
                "https://backup.example.com".to_string(),
                "https://primary.example.com".to_string(),
            ],
        );
        assert_eq!(
            ordered,
            vec![
                "https://primary.example.com",
                "https://backup.example.com",
                "https://cn.oak.qingshukeji.top",
            ]
        );
    }

    #[test]
    fn redirects_the_legacy_host_and_deduplicates_it() {
        let ordered = order_bases(
            Some("https://Oak.QingShuKeJi.top/"),
            &["https://cn.oak.qingshukeji.top".to_string()],
        );
        assert_eq!(ordered, BOOTSTRAP_BASES.to_vec());
    }

    #[test]
    // 平台数据属于外部输入：http、带路径或带凭据的地址都不能用于发送密钥。
    fn rejects_unsafe_addresses_from_the_platform() {
        for raw in [
            "http://cn.oak.qingshukeji.top",
            "https://user@cn.oak.qingshukeji.top",
            "https://cn.oak.qingshukeji.top/v1",
            "https://cn.oak.qingshukeji.top/?x=1",
            "not a url",
        ] {
            assert_eq!(normalize_base(raw), None, "{raw}");
        }
        assert_eq!(
            normalize_base("https://CN.Oak.QingShuKeJi.top:8443/").as_deref(),
            Some("https://cn.oak.qingshukeji.top:8443")
        );
    }

    #[test]
    // 平台状态完全读不到时，仍有内置地址可以尝试，不会出现空列表。
    fn bootstrap_addresses_are_always_available() {
        assert_eq!(order_bases(None, &[]), BOOTSTRAP_BASES.to_vec());
    }
}
