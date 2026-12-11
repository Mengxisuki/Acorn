//! 把 Oak Key 写进各工具的配置。
//!
//! 每个工具只有一张 Oak 托管卡：卡片形状复用深链导入的构造器
//! （`deeplink::build_managed_provider`），写入、切换复用 `ProviderService`，
//! 这里只负责“工具支持哪些协议 → 每种协议的接口地址 → 选中的 Key 与模型”。
//!
//! 用户的选择（Key、协议、模型）记在 settings 表的 `oak.binding.<app>`，
//! 用于界面回显与线路变化后重新写入；Key 明文不落库，每次写入时向 Oak 现取。

// 本文件只做“选择 → 托管卡”的转换与校验，不直接读写工具配置文件。
use serde::{Deserialize, Serialize};

use crate::app_config::AppType;
// 深链请求结构是各工具卡片构造器的统一输入。
use crate::deeplink::DeepLinkImportRequest;
// 写入、切换、删除都走 ProviderService，保证与原有锁和配置同步逻辑一致。
use crate::services::ProviderService;
use crate::store::AppState;

use super::api::CatalogModel;
use super::OakError;

/// 托管卡的固定 id；只用字母，满足 MiniMax Code、DeepSeek Harness、ZCode 等工具的 id 规则。
/// CodeBuddy 例外：它的卡片 id 就是模型名（见 [`provider_id`]）。
const MANAGED_PROVIDER_ID: &str = "oak";
/// 托管卡在各工具里显示的名称
// 名称会出现在部分工具的界面（如 Codex 的 provider 名、Copilot 的 /model 前缀）。
const MANAGED_PROVIDER_NAME: &str = "Oak";

/// Acorn 能写进工具配置的接口协议，与深链的 `apiFormat` 取值一一对应。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
// 序列化为 snake_case，与前端 `OakFormat` 类型保持一致。
pub enum OakFormat {
    /// Anthropic Messages（Claude 系列原生协议）
    Anthropic,
    /// OpenAI Chat Completions（多数第三方工具的通用协议）
    OpenaiChat,
    /// OpenAI Responses（Codex、Grok Build 的原生协议）
    OpenaiResponses,
    /// Gemini 原生 generateContent 协议
    GeminiNative,
}

impl OakFormat {
    /// Oak 模型目录里对应的协议名
    // Oak 目录协议名见 Oak `resourceProtocols`；新增协议时两边要同步。
    fn oak_protocol(self) -> &'static str {
        match self {
            Self::Anthropic => "claude",
            Self::OpenaiChat => "chat_completions",
            Self::OpenaiResponses => "responses",
            Self::GeminiNative => "gemini",
        }
    }

    /// 深链 `apiFormat` 的取值
    // 与 deeplink::ApiFormat::parse 接受的取值一一对应。
    fn link_value(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenaiChat => "openai_chat",
            Self::OpenaiResponses => "openai_responses",
            Self::GeminiNative => "gemini_native",
        }
    }
}

/// 每个工具在直连模式下可用的协议，第一项是默认值。
///
/// Claude Code / Claude Desktop / Codex / Grok Build 的非原生协议需要本地路由转换，
/// 直连只开放原生协议；Gemini CLI 只有原生接口；WorkBuddy、CodeBuddy 只走 Chat Completions。
// 用穷举 match：新增工具时漏写会编译失败，不会悄悄没有可用协议。
pub(crate) fn formats_for(app: &AppType) -> &'static [OakFormat] {
    use OakFormat::*;
    match app {
        AppType::Claude | AppType::ClaudeDesktop => &[Anthropic],
        AppType::Codex | AppType::GrokBuild => &[OpenaiResponses],
        AppType::Gemini => &[GeminiNative],
        // Antigravity 网关支持 Gemini 原生与 OpenAI 兼容两种线协议。
        AppType::Agy => &[GeminiNative, OpenaiChat],
        AppType::WorkBuddy | AppType::Codebuddy => &[OpenaiChat],
        // 以下工具在配置里自带协议字段，三种通用协议都可以直接写入。
        AppType::OpenCode
        | AppType::OpenClaw
        | AppType::Hermes
        | AppType::Pi
        | AppType::Mcode
        | AppType::Kimi
        | AppType::Dsh
        | AppType::Omp
        | AppType::Copilot
        | AppType::ZCode
        | AppType::Qoder => &[OpenaiChat, Anthropic, OpenaiResponses],
    }
}

/// 某种协议在某个工具里的接口地址（由 Oak 线路地址 `base` 推出）。
///
/// 约定与各工具预设一致：Anthropic 协议用根地址（OpenCode 的 ai-sdk 例外，要带 `/v1`），
/// OpenAI 协议用 `/v1`，Gemini 原生用根地址；WorkBuddy、CodeBuddy 要完整的 Chat Completions 地址。
// 规则来自各工具的预设地址；改动前先核对 `src/config/*ProviderPresets.ts` 中同协议的写法。
pub(crate) fn endpoint_for(app: &AppType, format: OakFormat, base: &str) -> String {
    match (app, format) {
        // 这两个工具的配置要求填写完整请求地址，而不是 base URL。
        (AppType::WorkBuddy | AppType::Codebuddy, _) => format!("{base}/v1/chat/completions"),
        (AppType::OpenCode, OakFormat::Anthropic) => format!("{base}/v1"),
        (_, OakFormat::Anthropic | OakFormat::GeminiNative) => base.to_string(),
        (_, OakFormat::OpenaiChat | OakFormat::OpenaiResponses) => format!("{base}/v1"),
    }
}

/// 一个协议下可选的模型
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
// 返回给界面的分组：协议本身与该协议下按字母排序、去重后的模型 id。
pub struct FormatModels {
    /// 写入时使用的协议
    pub format: OakFormat,
    pub models: Vec<String>,
}

/// 按工具支持的协议分组 Key 的模型目录；历史 Key 没有协议信息，全部模型对每种协议都可选。
// 保留没有模型的协议分组，界面据此显示“该协议没有可用模型”，而不是让选项消失。
pub(crate) fn group_catalog(app: &AppType, catalog: &[CatalogModel]) -> Vec<FormatModels> {
    formats_for(app)
        .iter()
        .map(|format| {
            let mut models: Vec<String> = catalog
                .iter()
                .filter(|model| {
                    model.protocols.as_ref().is_none_or(|protocols| {
                        protocols.iter().any(|p| p == format.oak_protocol())
                    })
                })
                .map(|model| model.id.clone())
                .collect();
            // 排序让下拉列表稳定，不随 Oak 返回顺序变化。
            models.sort();
            models.dedup();
            FormatModels {
                format: *format,
                models,
            }
        })
        .collect()
}

/// 用户为一个工具选定的模型；Claude 系列可另选 Haiku / Sonnet / Opus 档位模型。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
// 档位模型只有 Claude 系列会写入配置，其余工具忽略这几个字段。
pub struct OakModels {
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub haiku_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sonnet_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opus_model: Option<String>,
}

impl OakModels {
    /// 所有非空的模型名，用于逐个核对是否仍在 Key 的目录里
    fn all(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.model.as_str())
            .chain(self.haiku_model.as_deref())
            .chain(self.sonnet_model.as_deref())
            .chain(self.opus_model.as_deref())
            .filter(|model| !model.trim().is_empty())
    }
}

/// 某个工具当前写入的 Oak 选择
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
// 只记录选择，不记录 Key 明文；界面据此回显“当前使用”。
pub struct OakBinding {
    /// Oak 上的 Key id；写入前据此重新读取 Key 与明文
    pub key_id: i64,
    /// 写入时的 Key 名称，仅用于界面展示
    pub key_name: String,
    pub format: OakFormat,
    /// 写入时选定的模型
    pub models: OakModels,
    /// 写入的托管卡 id（CodeBuddy 为模型名），切换模型或移除时据此找到旧卡
    pub provider_id: String,
}

// 每个工具一条记录，键名带应用 id，避免不同工具的选择互相覆盖。
fn binding_key(app: &AppType) -> String {
    format!("oak.binding.{}", app.as_str())
}

// 记录损坏时报错而不是当作未绑定，避免界面误以为没写过配置而产生重复卡片。
pub(crate) fn load_binding(
    state: &AppState,
    app: &AppType,
) -> Result<Option<OakBinding>, OakError> {
    let Some(raw) = state
        .db
        .get_setting(&binding_key(app))
        .map_err(|error| OakError::Storage(error.to_string()))?
    else {
        return Ok(None);
    };
    serde_json::from_str(&raw).map(Some).map_err(|error| {
        OakError::Storage(format!(
            "Oak binding for {} is corrupted: {error}",
            app.as_str()
        ))
    })
}

fn save_binding(state: &AppState, app: &AppType, binding: &OakBinding) -> Result<(), OakError> {
    let raw =
        // 序列化失败只可能是程序错误，同样作为存储错误返回。
        serde_json::to_string(binding).map_err(|error| OakError::Storage(error.to_string()))?;
    state
        .db
        .set_setting(&binding_key(app), &raw)
        .map_err(|error| OakError::Storage(error.to_string()))
}

/// 托管卡 id：CodeBuddy 的卡片 id 是模型名，其余工具固定为 `oak`。
// id 决定写进工具配置里的键名，同一工具重复写入时据此原地更新。
fn provider_id(app: &AppType, models: &OakModels) -> String {
    if matches!(app, AppType::Codebuddy) {
        models.model.trim().to_string()
    } else {
        MANAGED_PROVIDER_ID.to_string()
    }
}

/// 写入前的完整校验：协议必须是工具支持的，选中的每个模型都必须仍在 Key 的目录里。
// 这是写入前的最后一道校验：界面可能使用了过期的目录，必须以 Oak 当前返回为准。
pub(crate) fn validate_selection(
    app: &AppType,
    format: OakFormat,
    models: &OakModels,
    catalog: &[CatalogModel],
) -> Result<(), OakError> {
    if !formats_for(app).contains(&format) {
        return Err(OakError::InvalidInput(format!(
            "{} does not support this protocol",
            app.display_name()
        )));
    }
    // 主模型必填：所有工具的卡片都需要默认模型。
    if models.model.trim().is_empty() {
        return Err(OakError::InvalidInput("Select a model".into()));
    }
    // 复用界面同一套分组规则，避免界面与后端对“可选模型”的理解不一致。
    let grouped = group_catalog(app, catalog);
    let allowed = grouped
        .iter()
        .find(|group| group.format == format)
        .map(|group| group.models.as_slice())
        .unwrap_or_default();
    if let Some(missing) = models
        .all()
        .find(|model| !allowed.iter().any(|m| m == model))
    {
        return Err(OakError::InvalidInput(format!(
            "Model '{missing}' is not available for this API key and protocol"
        )));
    }
    Ok(())
}

/// 写入工具配置所需的全部输入（Key 明文由调用方现取）
// 用借用避免复制 Key 明文；调用方在写入完成后即可丢弃。
pub(crate) struct ApplyInput<'a> {
    /// 目标工具
    pub app: AppType,
    /// Oak 线路地址（直连写入时的首选线路）
    pub base: &'a str,
    /// Key 明文（已统一为 sk- 前缀）
    pub api_key: &'a str,
    pub key_id: i64,
    pub key_name: &'a str,
    pub format: OakFormat,
    pub models: &'a OakModels,
}

/// 托管卡对应的深链请求：名称固定为 Oak，地址按工具与协议推出。
// 复用深链请求结构，是为了让托管卡与链接导入共用同一套各工具配置构造逻辑。
fn managed_request(input: &ApplyInput<'_>) -> DeepLinkImportRequest {
    // 空字符串的档位模型视为未设置，不写进配置。
    let optional = |model: &Option<String>| model.clone().filter(|m| !m.trim().is_empty());
    DeepLinkImportRequest {
        version: "v1".into(),
        resource: "provider".into(),
        app: Some(input.app.as_str().to_string()),
        name: Some(MANAGED_PROVIDER_NAME.into()),
        // 托管卡总是立即启用：用户点“写入配置”就是要让工具马上使用它。
        enabled: Some(true),
        homepage: Some(input.base.to_string()),
        endpoint: Some(endpoint_for(&input.app, input.format, input.base)),
        api_key: Some(input.api_key.to_string()),
        model: Some(input.models.model.trim().to_string()),
        haiku_model: optional(&input.models.haiku_model),
        sonnet_model: optional(&input.models.sonnet_model),
        opus_model: optional(&input.models.opus_model),
        api_format: Some(input.format.link_value().to_string()),
        ..Default::default()
    }
}

/// 生成并写入托管卡，切换为当前使用；成功后记录绑定。
///
/// 已有托管卡时原地更新，CodeBuddy 换了模型时先删旧卡，避免留下指向旧模型的卡片。
pub(crate) fn apply(state: &AppState, input: ApplyInput<'_>) -> Result<OakBinding, OakError> {
    let app = input.app.clone();
    let id = provider_id(&app, input.models);
    let request = managed_request(&input);
    // 先构造卡片再动现有配置：构造失败时不会删掉旧卡。
    let provider = crate::deeplink::build_managed_provider(&app, &request, &id)?;

    // CodeBuddy 的卡片 id 随模型变化：换模型时要先删掉旧卡，否则会留下指向旧模型的卡片。
    let previous = load_binding(state, &app)?;
    if let Some(previous) = previous
        .as_ref()
        .filter(|previous| previous.provider_id != id)
    {
        remove_card(state, &app, &previous.provider_id)?;
    }
    // 已存在则更新：MiniMax Code、Kimi 等工具的 add 遇到同名键会拒绝写入。
    let exists = state.db.get_provider_by_id(&id, &app)?.is_some();
    if exists {
        ProviderService::update(state, app.clone(), Some(&id), provider)?;
    } else {
        ProviderService::add(state, app.clone(), provider, true)?;
    }
    // 切换式工具需要显式切到托管卡；累加式工具在 add / update 时已写进配置。
    if !app.spec().additive {
        ProviderService::switch(state, app.clone(), &id)?;
    }

    let binding = OakBinding {
        key_id: input.key_id,
        key_name: input.key_name.to_string(),
        format: input.format,
        models: input.models.clone(),
        provider_id: id,
    };
    // 绑定在配置写入成功后才保存，失败时不会留下与实际配置不一致的记录。
    save_binding(state, &app, &binding)?;
    Ok(binding)
}

/// 从工具配置与 Acorn 列表中移除一张托管卡；卡片已不存在也算成功。
// 累加式工具要先从工具配置里拿掉，再删 Acorn 里的记录；切换式工具由 delete 处理。
fn remove_card(state: &AppState, app: &AppType, id: &str) -> Result<(), OakError> {
    // 卡片已被用户或其他流程删除时直接视为成功。
    if state.db.get_provider_by_id(id, app)?.is_none() {
        return Ok(());
    }
    if app.spec().additive {
        ProviderService::remove_from_live_config(state, app.clone(), id)?;
    }
    ProviderService::delete(state, app.clone(), id)?;
    Ok(())
}

/// 移除某个工具的 Oak 配置与绑定
// 没有绑定时只清理记录，重复移除是安全的。
pub(crate) fn remove(state: &AppState, app: &AppType) -> Result<(), OakError> {
    if let Some(binding) = load_binding(state, app)? {
        remove_card(state, app, &binding.provider_id)?;
    }
    state
        .db
        .delete_setting(&binding_key(app))
        .map_err(|error| OakError::Storage(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    // 构造目录条目；protocols 为 None 表示历史 Key 的无协议目录。
    fn model(id: &str, protocols: Option<&[&str]>) -> CatalogModel {
        CatalogModel {
            id: id.into(),
            protocols: protocols.map(|list| list.iter().map(|p| p.to_string()).collect()),
        }
    }

    #[test]
    // 保证每个工具在每种可选协议下都能生成卡片，且 Key 与模型确实写进了配置。
    fn every_app_and_format_builds_a_managed_card() {
        let models = OakModels {
            model: "oak-model".into(),
            ..Default::default()
        };
        for app in AppType::all() {
            for format in formats_for(&app) {
                let input = ApplyInput {
                    app: app.clone(),
                    base: "https://cn.oak.qingshukeji.top",
                    api_key: "sk-test",
                    key_id: 1,
                    key_name: "test",
                    format: *format,
                    models: &models,
                };
                let id = provider_id(&app, &models);
                let provider =
                    crate::deeplink::build_managed_provider(&app, &managed_request(&input), &id)
                        .unwrap_or_else(|error| panic!("{} {format:?}: {error}", app.as_str()));
                assert_eq!(provider.id, id);
                let config = provider.settings_config.to_string();
                assert!(
                    config.contains("sk-test"),
                    "{} {format:?}: {config}",
                    app.as_str()
                );
                assert!(
                    config.contains("oak-model"),
                    "{} {format:?}: {config}",
                    app.as_str()
                );
            }
        }
    }

    #[test]
    // 所有工具都至少有一种可写入的协议。
    fn every_app_has_a_default_format() {
        for app in AppType::all() {
            assert!(!formats_for(&app).is_empty(), "{}", app.as_str());
        }
    }

    #[test]
    // 逐项核对与各工具预设一致的地址写法。
    fn endpoints_follow_each_tools_convention() {
        let base = "https://cn.oak.qingshukeji.top";
        assert_eq!(
            endpoint_for(&AppType::Claude, OakFormat::Anthropic, base),
            base
        );
        assert_eq!(
            endpoint_for(&AppType::Codex, OakFormat::OpenaiResponses, base),
            format!("{base}/v1")
        );
        assert_eq!(
            endpoint_for(&AppType::Gemini, OakFormat::GeminiNative, base),
            base
        );
        assert_eq!(
            endpoint_for(&AppType::OpenCode, OakFormat::Anthropic, base),
            format!("{base}/v1")
        );
        assert_eq!(
            endpoint_for(&AppType::WorkBuddy, OakFormat::OpenaiChat, base),
            format!("{base}/v1/chat/completions")
        );
    }

    #[test]
    // 模型只出现在它支持的协议分组里。
    fn catalog_is_grouped_by_oak_protocol() {
        let catalog = [
            model("claude-opus", Some(&["claude"])),
            model("gpt-5", Some(&["responses", "chat_completions"])),
            model("gemini-pro", Some(&["gemini"])),
        ];
        let codex = group_catalog(&AppType::Codex, &catalog);
        assert_eq!(codex.len(), 1);
        assert_eq!(codex[0].models, vec!["gpt-5"]);
        let claude = group_catalog(&AppType::Claude, &catalog);
        assert_eq!(claude[0].models, vec!["claude-opus"]);
        let opencode = group_catalog(&AppType::OpenCode, &catalog);
        assert_eq!(opencode[0].format, OakFormat::OpenaiChat);
        assert_eq!(opencode[0].models, vec!["gpt-5"]);
    }

    #[test]
    // 历史 Key 没有协议信息，全部模型都可选。
    fn legacy_catalog_offers_every_model() {
        let catalog = [model("a", None), model("b", None)];
        let grouped = group_catalog(&AppType::Claude, &catalog);
        assert_eq!(grouped[0].models, vec!["a", "b"]);
    }

    #[test]
    // 覆盖：协议不匹配、档位模型不在目录、工具不支持该协议三种拒绝情况。
    fn selection_must_stay_inside_the_key_catalog() {
        let catalog = [
            model("claude-opus", Some(&["claude"])),
            model("gpt-5", Some(&["responses"])),
        ];
        let ok = OakModels {
            model: "claude-opus".into(),
            ..Default::default()
        };
        assert!(validate_selection(&AppType::Claude, OakFormat::Anthropic, &ok, &catalog).is_ok());
        let wrong_protocol = OakModels {
            model: "gpt-5".into(),
            ..Default::default()
        };
        assert!(validate_selection(
            &AppType::Claude,
            OakFormat::Anthropic,
            &wrong_protocol,
            &catalog
        )
        .is_err());
        let extra = OakModels {
            model: "claude-opus".into(),
            haiku_model: Some("missing".into()),
            ..Default::default()
        };
        assert!(
            validate_selection(&AppType::Claude, OakFormat::Anthropic, &extra, &catalog).is_err()
        );
        assert!(validate_selection(&AppType::Codex, OakFormat::Anthropic, &ok, &catalog).is_err());
    }
}
