//! Oak 浏览器授权登录：系统浏览器 + 回环地址 + PKCE（RFC 8252 / RFC 7636）。
//!
//! 流程：
//! 1. 生成 `code_verifier`（32 字节随机数）、S256 `code_challenge` 与 `state`；
//! 2. 在 `127.0.0.1` 的随机端口监听回调，用系统浏览器打开 Oak 的 `/desktop/authorize`；
//! 3. 用户在网页登录并二次验证后，浏览器跳回 `http://127.0.0.1:<端口>/callback?code=…&state=…`；
//! 4. 校验 `state` 后用 `code` + `code_verifier` 调 `POST /api/desktop/token` 换取 PAT。
//!
//! `state` 防止其他网页伪造回调把攻击者的 code 塞给本机（CSRF）；verifier 只在本进程内存里，
//! 即使 code 在浏览器历史或日志中泄露，没有 verifier 也换不到令牌。

use std::time::Duration;

// PKCE 要求 base64url 且不带填充（RFC 7636 §4.1、§4.2）。
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::{endpoints, OakError};

/// 回调路径；与 Oak 授权页回跳的 `redirect_uri` 一致
// 端口每次随机，路径固定；Oak 只校验回调是 127.0.0.1 的非特权端口。
const CALLBACK_PATH: &str = "/callback";
/// 等待用户在浏览器完成授权的最长时间
// 五分钟足够完成网页登录与二次验证，又不会让监听端口长时间悬挂。
pub(crate) const LOGIN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// 单个回调请求的读取上限；只需要请求行，超长请求直接丢弃
const MAX_REQUEST_BYTES: usize = 8 * 1024;

/// 一次登录尝试的 PKCE 与 CSRF 参数
// 三者只存在内存里，登录结束即丢弃；verifier 绝不发给浏览器。
pub(crate) struct LoginSecrets {
    /// PKCE verifier：只在换取令牌时发给 Oak
    pub verifier: String,
    /// S256 challenge：随授权页地址发给浏览器
    pub challenge: String,
    /// 防伪造回调的随机值：浏览器原样带回
    pub state: String,
}

/// 生成 base64url 编码的随机串；`bytes` 是原始随机字节数。
fn random_url_token(bytes: usize) -> Result<String, OakError> {
    // 使用系统密码学安全随机数（ring），不能用伪随机数生成 verifier 与 state。
    let mut buffer = vec![0u8; bytes];
    SystemRandom::new()
        .fill(&mut buffer)
        .map_err(|_| OakError::Protocol("system random generator unavailable".into()))?;
    Ok(URL_SAFE_NO_PAD.encode(buffer))
}

/// S256：`BASE64URL(SHA256(verifier))`，与 Oak 服务端的校验方式相同。
pub(crate) fn code_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

impl LoginSecrets {
    /// verifier 32 字节 → 43 位，state 24 字节 → 32 位，均满足 Oak 授权页的长度要求。
    pub(crate) fn generate() -> Result<Self, OakError> {
        let verifier = random_url_token(32)?;
        Ok(Self {
            challenge: code_challenge(&verifier),
            verifier,
            state: random_url_token(24)?,
        })
    }
}

/// 拼出 Oak 网页授权地址；设备名只用于在授权页和令牌列表中识别这台电脑。
pub(crate) fn authorize_url(
    base: &str,
    redirect_uri: &str,
    secrets: &LoginSecrets,
    device_name: &str,
) -> Result<String, OakError> {
    // 授权页是 Oak 网页的前端路由；未登录时网页会先跳登录页，再带着全部参数回来。
    let mut url = url::Url::parse(&format!("{base}/desktop/authorize"))
        .map_err(|error| OakError::Protocol(error.to_string()))?;
    // 查询参数由 url 库编码，设备名中的空格、中文等字符不会破坏地址。
    url.query_pairs_mut()
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("code_challenge", &secrets.challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", &secrets.state)
        .append_pair("device_name", device_name);
    Ok(url.into())
}

/// 本机名作为设备名：截断到 Oak 允许的 40 个字符；取不到时用通用名称。
pub(crate) fn device_name() -> String {
    // 设备名只是展示用标签，取不到主机名不影响授权，因此允许使用通用名称。
    let raw = hostname().unwrap_or_default();
    let name: String = raw
        .trim()
        // macOS 主机名常带 `.local` 后缀，去掉后在令牌列表里更易读。
        .trim_end_matches(".local")
        .chars()
        .filter(|c| !c.is_control())
        .take(40)
        .collect();
    if name.trim().is_empty() {
        "Desktop".to_string()
    } else {
        name
    }
}

#[cfg(unix)]
// Unix 用 gethostname 系统调用，避免额外依赖。
fn hostname() -> Option<String> {
    let mut buffer = [0u8; 256];
    // SAFETY: 缓冲区在调用期间存活，长度如实传入；返回 0 表示成功并以 NUL 结尾（或被截断）。
    let result = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) };
    // 失败时返回 None，由调用方使用通用设备名。
    if result != 0 {
        return None;
    }
    let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
    String::from_utf8(buffer[..end].to_vec()).ok()
}

#[cfg(windows)]
fn hostname() -> Option<String> {
    // Windows 直接读取系统环境变量 COMPUTERNAME。
    std::env::var("COMPUTERNAME").ok()
}

/// 回调结果：授权成功拿到 code，或用户在网页上拒绝
#[derive(Debug, PartialEq, Eq)]
// 只区分“拿到 code”和“用户拒绝”；格式错误或 state 不符走错误分支。
enum Callback {
    /// 授权成功，携带一次性 code
    Code(String),
    /// 用户在网页上点了拒绝
    Denied,
}

/// 解析一行 HTTP 请求行，只认 `GET /callback?...`；其余请求（如 favicon）返回 `None` 继续等待。
fn parse_callback(request_line: &str, expected_state: &str) -> Option<Result<Callback, OakError>> {
    let mut parts = request_line.split_whitespace();
    // 浏览器回跳一定是 GET；其他方法的请求直接忽略。
    if parts.next()? != "GET" {
        return None;
    }
    // 请求目标只有路径和查询串，补上本机前缀后交给 url 库解析与解码。
    let target = url::Url::parse(&format!("http://127.0.0.1{}", parts.next()?)).ok()?;
    // 非回调路径（如 favicon）返回 None，监听继续等待。
    if target.path() != CALLBACK_PATH {
        return None;
    }
    let mut code = None;
    let mut state = None;
    let mut error = None;
    // 只读取三个约定参数，其余参数忽略。
    for (key, value) in target.query_pairs() {
        match key.as_ref() {
            "code" => code = Some(value.into_owned()),
            "state" => state = Some(value.into_owned()),
            "error" => error = Some(value.into_owned()),
            _ => {}
        }
    }
    // 先校验 state 再看 code / error：伪造的回调无论携带什么都会被拒绝并结束本次登录。
    if state.as_deref() != Some(expected_state) {
        return Some(Err(OakError::Protocol(
            "authorization callback state mismatch".into(),
        )));
    }
    // Oak 授权页拒绝时回传 `error=access_denied`；其他错误值同样按拒绝处理。
    if error.is_some() {
        return Some(Ok(Callback::Denied));
    }
    Some(
        code.filter(|code| !code.is_empty())
            .map(Callback::Code)
            .ok_or_else(|| OakError::Protocol("authorization callback has no code".into())),
    )
}

/// 回调页面：告诉用户可以回到 Acorn；不含任何令牌或 code。
// 页面只含固定文字，不回显任何请求参数，避免把 code 渲染进页面或被注入脚本。
fn callback_page(title: &str, body: &str) -> String {
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Acorn</title></head>\
         <body style=\"font-family:-apple-system,sans-serif;text-align:center;padding-top:80px\">\
         <h2>{title}</h2><p>{body}</p></body></html>"
    );
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n{html}",
        html.len()
    )
}

/// 读取一个连接的请求行；超出上限或连接异常返回 `None`。
async fn read_request_line(stream: &mut TcpStream) -> Option<String> {
    // 只读到第一行（请求行）为止，不解析请求头和正文。
    let mut buffer = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    loop {
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
        // 设读取上限：本机其他程序发来的超长请求不能让监听无限占用内存。
        if buffer.windows(2).any(|pair| pair == b"\r\n") || buffer.len() >= MAX_REQUEST_BYTES {
            break;
        }
    }
    // 请求行按 ASCII 解析即可；非法字节替换后不会匹配回调路径。
    let text = String::from_utf8_lossy(&buffer);
    text.lines().next().map(str::to_string)
}

/// 等待浏览器回调，返回授权 code。用户拒绝、state 不符时返回错误并结束本次登录。
pub(crate) async fn wait_for_callback(
    listener: TcpListener,
    expected_state: &str,
) -> Result<String, OakError> {
    loop {
        // 一次处理一个连接：浏览器的预取、favicon 等请求返回 404 后继续等待真正的回调。
        let (mut stream, _) = listener
            .accept()
            .await
            .map_err(|error| OakError::Network(error.to_string()))?;
        // 读不到请求行（连接被提前关闭）时继续等待下一个连接。
        let Some(line) = read_request_line(&mut stream).await else {
            continue;
        };
        let Some(result) = parse_callback(&line, expected_state) else {
            let _ = stream
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
            continue;
        };
        // 根据结果回给浏览器一张说明页，用户能看到下一步该做什么。
        let page = match &result {
            Ok(Callback::Code(_)) => callback_page(
                "Acorn 授权完成 / Authorization complete",
                "请返回 Acorn 继续，可以关闭此页面。Return to Acorn; you can close this page.",
            ),
            Ok(Callback::Denied) => callback_page(
                "已取消授权 / Authorization cancelled",
                "可以关闭此页面。You can close this page.",
            ),
            Err(_) => callback_page(
                "授权失败 / Authorization failed",
                "请在 Acorn 中重新登录。Sign in again from Acorn.",
            ),
        };
        // 回写页面失败（浏览器已关闭）不影响登录结果，忽略写入错误。
        let _ = stream.write_all(page.as_bytes()).await;
        let _ = stream.shutdown().await;
        return match result? {
            Callback::Code(code) => Ok(code),
            Callback::Denied => Err(OakError::Denied),
        };
    }
}

#[derive(Debug, Deserialize)]
/// Oak 换取接口的外层：失败时 message 是服务端给出的原因（例如 code 已失效）。
struct TokenEnvelope {
    #[serde(default)]
    success: bool,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    data: Option<IssuedToken>,
}

/// Oak 签发的桌面令牌
#[derive(Debug, Deserialize)]
// 明文令牌只在内存中经过这里，随后立即写入钥匙串。
pub(crate) struct IssuedToken {
    pub token: String,
    pub expires_at: i64,
}

/// 用 code + verifier 换取令牌。code 只能用一次，所以这里不做线路顺延重放：
/// 连接建立前失败才换线路（`idempotent=false`）。
pub(crate) async fn exchange(
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> Result<IssuedToken, OakError> {
    // redirect_uri 必须与授权时完全一致，Oak 会逐字比对。
    let body = serde_json::json!({
        "code": code,
        "code_verifier": verifier,
        "redirect_uri": redirect_uri,
    });
    // 换取接口是匿名接口，不带任何凭据。
    let response = endpoints::send(false, |base| {
        crate::proxy::http_client::get()
            .post(format!("{base}/api/desktop/token"))
            .timeout(Duration::from_secs(20))
            .json(&body)
    })
    .await?;
    let envelope: TokenEnvelope = response
        .json()
        .await
        .map_err(|error| OakError::Protocol(error.to_string()))?;
    // 只有 success=true 且带 data 才算成功，其余一律返回服务端原因。
    match envelope.data {
        Some(issued) if envelope.success => Ok(issued),
        _ => {
            Err(OakError::Server(envelope.message.unwrap_or_else(|| {
                "Oak rejected the desktop sign-in".into()
            })))
        }
    }
}

/// 绑定回调监听，返回监听器与对应的 `redirect_uri`。
// 端口 0 由系统分配空闲端口，避免与本机其他服务冲突。
pub(crate) async fn bind_callback() -> Result<(TcpListener, String), OakError> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|error| OakError::Network(error.to_string()))?;
    let port = listener
        .local_addr()
        .map_err(|error| OakError::Network(error.to_string()))?
        .port();
    Ok((listener, format!("http://127.0.0.1:{port}{CALLBACK_PATH}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    // 与 RFC 示例对齐，保证和 Oak 服务端（Go 实现）算出相同的 challenge。
    fn challenge_matches_rfc7636_example() {
        // RFC 7636 附录 B 的示例 verifier 与 challenge
        assert_eq!(
            code_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    // 长度必须满足 Oak 授权页与服务端的格式校验。
    fn generated_secrets_fit_oak_limits() {
        let secrets = LoginSecrets::generate().unwrap();
        assert_eq!(secrets.verifier.len(), 43);
        assert_eq!(secrets.challenge.len(), 43);
        assert!(secrets.state.len() >= 16 && secrets.state.len() <= 128);
        assert_eq!(code_challenge(&secrets.verifier), secrets.challenge);
    }

    #[test]
    // 覆盖成功、拒绝、state 不符、无关路径与非 GET 请求五种情况。
    fn callback_requires_matching_state() {
        assert_eq!(
            parse_callback("GET /callback?code=abc&state=s1 HTTP/1.1", "s1")
                .unwrap()
                .unwrap(),
            Callback::Code("abc".into())
        );
        assert_eq!(
            parse_callback("GET /callback?error=access_denied&state=s1 HTTP/1.1", "s1")
                .unwrap()
                .unwrap(),
            Callback::Denied
        );
        assert!(
            parse_callback("GET /callback?code=abc&state=other HTTP/1.1", "s1")
                .unwrap()
                .is_err()
        );
        assert!(parse_callback("GET /favicon.ico HTTP/1.1", "s1").is_none());
        assert!(parse_callback("POST /callback?code=abc&state=s1 HTTP/1.1", "s1").is_none());
    }

    #[test]
    // 授权地址必须带上 PKCE 参数，且绝不能出现 verifier。
    fn authorize_url_carries_pkce_and_state() {
        let secrets = LoginSecrets {
            verifier: "v".into(),
            challenge: "c".repeat(43),
            state: "s".repeat(32),
        };
        let url = authorize_url(
            "https://cn.oak.qingshukeji.top",
            "http://127.0.0.1:5000/callback",
            &secrets,
            "MacBook",
        )
        .unwrap();
        let parsed = url::Url::parse(&url).unwrap();
        assert_eq!(parsed.path(), "/desktop/authorize");
        let pairs: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(pairs["redirect_uri"], "http://127.0.0.1:5000/callback");
        assert_eq!(pairs["code_challenge_method"], "S256");
        assert_eq!(pairs["device_name"], "MacBook");
        assert!(!pairs.contains_key("code_verifier"));
    }

    #[tokio::test]
    // 端到端走一遍真实监听：无关请求被忽略，回调请求拿到 code 并返回成功页面。
    async fn callback_listener_returns_the_code() {
        let (listener, redirect) = bind_callback().await.unwrap();
        let port = url::Url::parse(&redirect).unwrap().port().unwrap();
        let waiter = tokio::spawn(async move { wait_for_callback(listener, "state-1").await });
        // 先来一个无关请求，监听器应继续等待真正的回调
        let mut other = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        other
            .write_all(b"GET /favicon.ico HTTP/1.1\r\n\r\n")
            .await
            .unwrap();
        let mut sink = Vec::new();
        let _ = other.read_to_end(&mut sink).await;
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        stream
            .write_all(b"GET /callback?code=one-time&state=state-1 HTTP/1.1\r\nHost: x\r\n\r\n")
            .await
            .unwrap();
        let mut page = Vec::new();
        let _ = stream.read_to_end(&mut page).await;
        assert!(String::from_utf8_lossy(&page).contains("200 OK"));
        assert_eq!(waiter.await.unwrap().unwrap(), "one-time");
    }
}
