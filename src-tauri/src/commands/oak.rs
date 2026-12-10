//! Oak 平台相关的 Tauri 命令：登录 / 退出、Key 列表与新建、各工具的模型目录与写入。
//!
//! 错误统一返回 [`OakError`]（`{ code, message }`），界面按 code 翻译。
//! 写入工具配置会读写本机文件，放在阻塞线程池里执行，不占用异步运行时。

use std::str::FromStr;

use tauri::State;

use crate::app_config::AppType;
// 命令层只做参数解析与线程调度，业务逻辑都在 crate::oak 中。
use crate::oak::api::{self, OakKey};
use crate::oak::tools::{self, FormatModels, OakBinding, OakFormat, OakModels};
use crate::oak::{self, OakError, OakStatus, SignOutResult};
use crate::store::AppState;

// 前端传入的应用 id 是外部输入，在命令入口解析成 AppType，内部不再重复校验。
fn parse_app(app: &str) -> Result<AppType, OakError> {
    AppType::from_str(app).map_err(|error| OakError::InvalidInput(error.to_string()))
}

#[tauri::command]
// 界面启动与登录后都会调用；会访问 Oak 校验令牌。
pub async fn oak_status(state: State<'_, AppState>) -> Result<OakStatus, OakError> {
    oak::status(&state.db).await
}

/// 打开系统浏览器完成授权，返回登录后的状态。
#[tauri::command]
// 打开浏览器需要窗口句柄，由命令层注入；登录流程本身在 oak 模块里。
pub async fn oak_sign_in(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<OakStatus, OakError> {
    // 使用宿主的打开方式（AppImage 等环境下的兼容处理见 host_open）。
    oak::sign_in(&state.db, |url| {
        crate::host_open::open_url(&app, url).map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
// 取消会让进行中的 oak_sign_in 返回 CANCELLED。
pub fn oak_cancel_sign_in() {
    oak::cancel_login();
}

#[tauri::command]
// 已写入工具的 Key 不受影响，用户可继续使用或在 Oak 网页删除。
pub async fn oak_sign_out(state: State<'_, AppState>) -> Result<SignOutResult, OakError> {
    oak::sign_out(&state.db).await
}

#[tauri::command]
// 列表是脱敏的，前端拿不到 Key 明文。
pub async fn oak_list_keys(state: State<'_, AppState>) -> Result<Vec<OakKey>, OakError> {
    let token = oak::require_token(&state.db)?;
    oak::forget_if_unauthorized(&state.db, api::list_keys(&token).await)
}

#[tauri::command]
pub async fn oak_create_key(state: State<'_, AppState>, name: String) -> Result<OakKey, OakError> {
    // 去掉首尾空白后再校验长度。
    let name = name.trim().to_string();
    // 与 Oak 的名称长度上限一致，提前在本机拒绝，避免一次必然失败的请求。
    if name.is_empty() || name.chars().count() > 50 {
        return Err(OakError::InvalidInput(
            "API key name must be 1 to 50 characters".into(),
        ));
    }
    let token = oak::require_token(&state.db)?;
    oak::forget_if_unauthorized(&state.db, api::create_key(&token, &name).await)
}

/// 某个工具在某个 Key 下可选的协议与模型
#[tauri::command(rename_all = "camelCase")]
pub async fn oak_tool_catalog(
    state: State<'_, AppState>,
    app: String,
    key_id: i64,
) -> Result<Vec<FormatModels>, OakError> {
    let app = parse_app(&app)?;
    let token = oak::require_token(&state.db)?;
    // 目录按工具支持的协议分组后返回。
    let catalog = oak::forget_if_unauthorized(&state.db, api::key_models(&token, key_id).await)?;
    Ok(tools::group_catalog(&app, &catalog))
}

#[tauri::command]
// 只读本机记录，不访问网络，界面可以在离线时也显示当前配置。
pub fn oak_tool_binding(
    state: State<'_, AppState>,
    app: String,
) -> Result<Option<OakBinding>, OakError> {
    tools::load_binding(&state, &parse_app(&app)?)
}

/// 用选中的 Key、协议与模型写入工具配置。
///
/// 写入前向 Oak 重新读取该 Key 的目录并核对选择，界面的旧数据不能写出无权调用的模型。
#[tauri::command(rename_all = "camelCase")]
pub async fn oak_apply_tool(
    state: State<'_, AppState>,
    app: String,
    key_id: i64,
    format: OakFormat,
    models: OakModels,
) -> Result<OakBinding, OakError> {
    let app = parse_app(&app)?;
    let token = oak::require_token(&state.db)?;
    // 重新读取 Key 列表确认 Key 仍存在，并取到最新名称用于记录。
    let keys = oak::forget_if_unauthorized(&state.db, api::list_keys(&token).await)?;
    // Key 已被删除时明确报错，而不是写入一个不存在的 Key。
    let key = keys
        .into_iter()
        .find(|key| key.id == key_id)
        .ok_or_else(|| OakError::InvalidInput("This API key no longer exists".into()))?;
    let catalog = oak::forget_if_unauthorized(&state.db, api::key_models(&token, key_id).await)?;
    // 校验通过后才读取明文，避免无谓地暴露 Key。
    tools::validate_selection(&app, format, &models, &catalog)?;
    // 明文只在本函数内存在，写入完成后随作用域结束释放。
    let api_key = oak::forget_if_unauthorized(&state.db, api::reveal_key(&token, key_id).await)?;
    // 直连模式写入当前首选线路；路由网关接入后，支持路由的工具改由网关顺延。
    let base = oak::endpoints::bases()
        .await
        .into_iter()
        .next()
        .ok_or_else(|| OakError::Network("no Oak address available".into()))?;

    // 写配置会做文件 IO，放到阻塞线程池执行。
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        tools::apply(
            &state,
            tools::ApplyInput {
                app,
                base: &base,
                api_key: &api_key,
                key_id,
                key_name: &key.name,
                format,
                models: &models,
            },
        )
    })
    .await
    .map_err(|error| OakError::Apply(error.to_string()))?
}

/// 从工具配置中移除 Oak 托管卡
#[tauri::command]
// 只移除 Oak 托管卡，不影响工具里其他来源的配置。
pub async fn oak_remove_tool(state: State<'_, AppState>, app: String) -> Result<(), OakError> {
    let app = parse_app(&app)?;
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || tools::remove(&state, &app))
        .await
        .map_err(|error| OakError::Apply(error.to_string()))?
}
