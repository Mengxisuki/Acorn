// 通过 Tauri invoke 调用后端命令，参数名使用 camelCase（后端已设置 rename_all）。
import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";

import type { AppId } from "./types";

// Oak 平台接入的前端封装：命令与 src-tauri/src/commands/oak.rs 一一对应。
// 错误统一是后端 OakError 序列化出的 { code, message }，界面用 oakErrorMessage 翻译。

/** 当前登录账号 */
// 字段名与后端 serde camelCase 输出一致。
export interface OakAccount {
  /** 登录用户名 */
  username: string;
  /** 显示名，可能为空 */
  displayName: string;
  /** 用户或 Key 所属分组 */
  group: string;
}

/** 登录状态；expiresAt 为令牌到期时间（Unix 秒），0 表示本机没有记录 */
export interface OakStatus {
  signedIn: boolean;
  account: OakAccount | null;
  expiresAt: number;
}

/** Oak 上的一个模型调用 Key（脱敏，不含明文） */
export interface OakKey {
  /** Oak 上的 Key id */
  id: number;
  /** Key 名称 */
  name: string;
  /** 1 = 启用；其余为禁用、过期、额度用尽等不可用状态 */
  status: number;
  /** -1 表示永不过期 */
  expiredTime: number;
  unlimitedQuota: boolean;
  remainQuota: number;
  group: string;
}

/** 写进工具配置的接口协议 */
// 取值与后端 OakFormat 的 snake_case 序列化一致，界面用于显示协议名称。
export type OakFormat =
  | "anthropic"
  | "openai_chat"
  | "openai_responses"
  | "gemini_native";

/** 某个协议下可选的模型 */
export interface OakFormatModels {
  /** 协议 */
  format: OakFormat;
  /** 该协议下可选的模型 id */
  models: string[];
}

/** 为工具选定的模型；Claude 系列可另选 Haiku / Sonnet / Opus 档位 */
export interface OakModels {
  /** 主模型，必填 */
  model: string;
  haikuModel?: string;
  sonnetModel?: string;
  opusModel?: string;
}

/** 某个工具当前写入的 Oak 选择 */
export interface OakBinding {
  keyId: number;
  /** 写入时的 Key 名称 */
  keyName: string;
  format: OakFormat;
  models: OakModels;
  /** 写入的托管卡 id */
  providerId: string;
}

/** 退出结果：revoked=false 表示 Oak 未确认撤销令牌，需要到网页手动撤销 */
export interface OakSignOutResult {
  revoked: boolean;
}

// 所有命令都可能抛出 OakError；调用方用 oakErrorMessage 翻译。
export const oakApi = {
  status: (): Promise<OakStatus> => invoke("oak_status"),
  /** 打开系统浏览器完成授权；用户在网页确认后返回新的登录状态 */
  // 最长等待五分钟；期间可调用 cancelSignIn 取消。
  signIn: (): Promise<OakStatus> => invoke("oak_sign_in"),
  cancelSignIn: (): Promise<void> => invoke("oak_cancel_sign_in"),
  signOut: (): Promise<OakSignOutResult> => invoke("oak_sign_out"),
  listKeys: (): Promise<OakKey[]> => invoke("oak_list_keys"),
  // 新建的 Key 不限额度、永不过期。
  createKey: (name: string): Promise<OakKey> =>
    invoke("oak_create_key", { name }),
  toolCatalog: (app: AppId, keyId: number): Promise<OakFormatModels[]> =>
    invoke("oak_tool_catalog", { app, keyId }),
  toolBinding: (app: AppId): Promise<OakBinding | null> =>
    invoke("oak_tool_binding", { app }),
  // 后端会重新核对 Key、协议与模型，再写入工具配置。
  applyTool: (
    app: AppId,
    keyId: number,
    format: OakFormat,
    models: OakModels,
  ): Promise<OakBinding> =>
    invoke("oak_apply_tool", { app, keyId, format, models }),
  removeTool: (app: AppId): Promise<void> => invoke("oak_remove_tool", { app }),
};

/** 后端错误码；与 OakError 的变体一一对应 */
// 后端新增错误变体时，这里与 oakErrorMessage 的 switch 需要同步补上。
export type OakErrorCode =
  | "NETWORK"
  | "SERVER"
  | "PROTOCOL"
  | "STORAGE"
  | "INVALID_INPUT"
  | "APPLY"
  | "UNAUTHORIZED"
  | "NOT_SIGNED_IN"
  | "DENIED"
  | "CANCELLED"
  | "TIMEOUT";

// 后端 OakError 的序列化形状。
interface OakErrorPayload {
  code: OakErrorCode;
  message?: string;
}

// Tauri 把命令错误原样反序列化为对象；字符串等其他形式不是 OakError。
function isOakError(error: unknown): error is OakErrorPayload {
  return (
    typeof error === "object" &&
    error !== null &&
    typeof (error as { code?: unknown }).code === "string"
  );
}

/** 错误码；不是 OakError 时返回 undefined */
export function oakErrorCode(error: unknown): OakErrorCode | undefined {
  return isOakError(error) ? error.code : undefined;
}

/** 登录已失效或未登录：界面应回到登录卡 */
// 查询层据此刷新登录状态，让界面回到登录卡。
export function isOakSignedOutError(error: unknown): boolean {
  const code = oakErrorCode(error);
  return code === "UNAUTHORIZED" || code === "NOT_SIGNED_IN";
}

/**
 * 把后端错误翻译成用户可读的一句话。服务端原因（SERVER / INVALID_INPUT / APPLY）
 * 原样附在后面，便于定位；其余错误只给固定说明，细节已写入日志。
 */
export function oakErrorMessage(t: TFunction, error: unknown): string {
  // 非预期的错误形状（例如命令不存在）也给出可读提示。
  if (!isOakError(error)) {
    return t("oak.errors.unknown", {
      message: error instanceof Error ? error.message : String(error),
    });
  }
  // 服务端原因可能为空（单元变体没有 message），统一按空字符串处理。
  const detail = error.message ?? "";
  switch (error.code) {
    // 网络类错误给固定说明，细节在后端日志。
    case "NETWORK":
      return t("oak.errors.network");
    // 服务端原因已是可读文案，原样展示。
    case "SERVER":
    case "INVALID_INPUT":
    case "APPLY":
      return t("oak.errors.withDetail", { message: detail });
    case "PROTOCOL":
      return t("oak.errors.protocol");
    case "STORAGE":
      return t("oak.errors.storage", { message: detail });
    case "UNAUTHORIZED":
      return t("oak.errors.unauthorized");
    case "NOT_SIGNED_IN":
      return t("oak.errors.notSignedIn");
    case "DENIED":
      return t("oak.errors.denied");
    case "CANCELLED":
      return t("oak.errors.cancelled");
    case "TIMEOUT":
      return t("oak.errors.timeout");
  }
}
