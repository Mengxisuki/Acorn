// 图标仅作装饰，均设置 aria-hidden，按钮文字承载可访问名称。
import { Loader2, LogOut, Plus } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

// 工具名称沿用侧栏的显示名，保证提示文字与侧栏一致。
import { APP_DISPLAY_NAME } from "@/components/shell/AppGlyph";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  oakErrorMessage,
  type OakFormat,
  type OakKey,
  type OakModels,
  type OakStatus,
} from "@/lib/api/oak";
import type { AppId } from "@/lib/api/types";
import {
  useOakApplyTool,
  useOakBinding,
  useOakCatalog,
  useOakKeys,
  useOakRemoveTool,
  useOakSignOut,
} from "@/lib/query/oak";
import { toast } from "@/lib/toast";

import { OakCreateKeyDialog } from "./OakCreateKeyDialog";

// status 由上层的 OakToolView 传入，这里只在已登录时渲染。
interface OakToolPanelProps {
  /** 当前工具；决定可选协议与写入目标 */
  appId: AppId;
  /** 已登录的状态，提供账号名 */
  status: OakStatus;
}

/** 可选档位模型的“不设置”占位值（Radix Select 不接受空字符串） */
// 选中它表示该档位不写入配置。
const NONE = "__none__";
/** Claude 系列可另选的档位模型字段 */
// 顺序即界面从左到右的显示顺序。
const TIER_FIELDS = ["haikuModel", "sonnetModel", "opusModel"] as const;
type TierField = (typeof TIER_FIELDS)[number];

/** Key 是否可用：Oak 的 status=1 表示启用 */
// 不可用的 Key 仍然列出但禁用，让用户知道它存在，需要到 Oak 网页处理。
const isUsableKey = (key: OakKey) => key.status === 1;

/**
 * 工具页的 Oak 配置面板：选择或新建 Key → 选协议与模型 → 写入工具配置。
 *
 * 选项全部来自 Oak 当前返回的目录；写入时后端还会重新核对，界面过期不会写出无权调用的模型。
 */
export function OakToolPanel(props: OakToolPanelProps) {
  const { t } = useTranslation();
  // 提示文案与默认 Key 名称都使用工具显示名。
  const appName = APP_DISPLAY_NAME[props.appId];
  // 数据来源：Key 列表与工具绑定先读取；模型目录依赖选中的 Key，在下面按需读取。
  const keys = useOakKeys(props.status.signedIn);
  // 本机记录的已写入选择，用于默认值回填与“当前使用”展示。
  const binding = useOakBinding(props.appId);
  // 写入、移除、退出三个变更各自维护 pending 状态，用于禁用对应按钮。
  const apply = useOakApplyTool(props.appId);
  const remove = useOakRemoveTool(props.appId);
  const signOut = useOakSignOut();

  // 三项选择都是本地草稿，只有点“写入配置”才会提交给后端。
  const [keyId, setKeyId] = useState<number | null>(null);
  const [format, setFormat] = useState<OakFormat | null>(null);
  const [models, setModels] = useState<OakModels>({ model: "" });
  // 新建密钥对话框的开关；新建成功后会自动选中新 Key。
  const [createOpen, setCreateOpen] = useState(false);
  // 目录按“工具 + Key”缓存，切换回已看过的组合时不重复请求。
  const catalog = useOakCatalog(props.appId, keyId);

  // 切换工具时重置选择：默认沿用该工具已写入的 Key，否则选第一个可用 Key
  useEffect(() => {
    setKeyId(null);
    setFormat(null);
    setModels({ model: "" });
  }, [props.appId]);
  useEffect(() => {
    // 只在尚未选择时设默认值，用户手动选择后不再被覆盖。
    if (keyId !== null || !keys.data) return;
    const bound = keys.data.find((key) => key.id === binding.data?.keyId);
    // 已绑定的 Key 优先；它被删除或停用后退回第一个可用 Key。
    const initial = bound ?? keys.data.find(isUsableKey);
    // 没有可用 Key 时保持未选择，界面提示新建。
    if (initial) setKeyId(initial.id);
  }, [keys.data, binding.data, keyId]);

  // 目录加载后确定协议：优先已写入的协议，否则第一个有模型的协议
  useEffect(() => {
    // 同理：协议只在首次加载目录时推导默认值。
    if (!catalog.data || format !== null) return;
    // 只有当前选中的就是已写入的那个 Key 时，才回填之前选过的模型。
    const bound = binding.data?.keyId === keyId ? binding.data : undefined;
    const preferred =
      catalog.data.find((group) => group.format === bound?.format) ??
      catalog.data.find((group) => group.models.length > 0) ??
      catalog.data[0];
    // 工具没有任何协议分组时不设默认值（理论上不会发生）。
    if (!preferred) return;
    setFormat(preferred.format);
    // 协议与上次一致才回填模型，否则让用户重新选择。
    if (bound && bound.format === preferred.format) setModels(bound.models);
  }, [catalog.data, binding.data, keyId, format]);

  // 当前协议下可选的模型；模型、档位下拉都只从这里取值。
  const formatModels = useMemo(
    () => catalog.data?.find((group) => group.format === format)?.models ?? [],
    [catalog.data, format],
  );
  // 只有一种协议的工具（如 Claude Code、Codex）不显示协议选择，减少干扰。
  const showFormatSelect = (catalog.data?.length ?? 0) > 1;
  // 档位模型只对 Claude Code / Claude Desktop 有意义。
  const showTiers =
    props.appId === "claude" || props.appId === "claude-desktop";
  // 提交前的本地校验：主模型与已选档位都必须在当前目录里；后端还会再校验一次。
  const selectionValid =
    keyId !== null &&
    format !== null &&
    formatModels.includes(models.model) &&
    TIER_FIELDS.every(
      (field) => !models[field] || formatModels.includes(models[field] ?? ""),
    );

  // 换 Key 后目录会变，协议与模型都要重新选择。
  const changeKey = (value: string) => {
    setKeyId(Number(value));
    setFormat(null);
    setModels({ model: "" });
  };
  // 换协议后模型列表会变，清空已选模型。
  const changeFormat = (value: string) => {
    setFormat(value as OakFormat);
    setModels({ model: "" });
  };
  // “不设置”映射为 undefined，提交时不会写入该档位。
  const changeTier = (field: TierField, value: string) =>
    setModels((current) => ({
      ...current,
      [field]: value === NONE ? undefined : value,
    }));

  // 写入成功后查询层会刷新绑定与供应商缓存，这里只负责提示结果。
  const submit = () => {
    if (!selectionValid || keyId === null || format === null) return;
    apply.mutate(
      { keyId, format, models },
      {
        onSuccess: () => toast.success(t("oak.tool.applied", { app: appName })),
        onError: (error) => toast.error(oakErrorMessage(t, error)),
      },
    );
  };

  // 只移除 Oak 托管卡，工具里其他配置不受影响。
  const removeConfig = () =>
    remove.mutate(undefined, {
      onSuccess: () => toast.success(t("oak.tool.removed", { app: appName })),
      onError: (error) => toast.error(oakErrorMessage(t, error)),
    });

  // revoked=false 时本机已退出，但需要提醒用户去网页撤销令牌。
  const doSignOut = () =>
    signOut.mutate(undefined, {
      onSuccess: (result) =>
        result.revoked
          ? toast.success(t("oak.signOut.success"))
          : toast.warning(t("oak.signOut.notRevoked")),
      onError: (error) => toast.error(oakErrorMessage(t, error)),
    });

  // 账号与当前绑定用于页面顶部两条信息栏。
  const account = props.status.account;
  const current = binding.data;

  return (
    <div className="space-y-4">
      {/* 账号条：显示当前登录账号与退出按钮 */}
      <div className="flex items-center justify-between rounded-panel border border-border bg-surface px-4 py-3">
        <div className="min-w-0">
          <div className="truncate text-body font-semibold text-fg-1">
            {account?.displayName || account?.username}
          </div>
          <div className="text-caption text-fg-3">
            {t("oak.account.signedIn")}
          </div>
        </div>
        <Button
          variant="quiet"
          size="sm"
          // 退出过程中禁用，避免重复撤销
          disabled={signOut.isPending}
          onClick={doSignOut}
        >
          <LogOut className="h-4 w-4" aria-hidden="true" />
          {t("oak.signOut.button")}
        </Button>
      </div>

      {/* 当前配置：该工具已写入 Oak 时显示所用 Key 与模型，并可移除 */}
      {current && (
        <div className="flex items-center justify-between rounded-panel border border-border bg-subtle px-4 py-3">
          <div className="min-w-0 text-body text-fg-2">
            {t("oak.tool.current", {
              key: current.keyName,
              model: current.models.model,
            })}
          </div>
          <Button
            variant="neutral"
            size="sm"
            // 移除过程中禁用，防止重复点击
            disabled={remove.isPending}
            onClick={removeConfig}
          >
            {t("oak.tool.remove")}
          </Button>
        </div>
      )}

      {/* 配置表单：Key → 协议 → 模型（Claude 另有档位）→ 写入 */}
      <section className="space-y-4 rounded-panel border border-border bg-surface px-4 py-4">
        <h2 className="text-section text-fg-1">
          {t("oak.tool.title", { app: appName })}
        </h2>

        <div className="space-y-2">
          <Label htmlFor="oak-key">{t("oak.tool.keyLabel")}</Label>
          <div className="flex gap-2">
            <Select
              value={keyId === null ? undefined : String(keyId)}
              onValueChange={changeKey}
              // 列表加载中或没有 Key 时禁用下拉
              disabled={keys.isLoading || !keys.data?.length}
            >
              <SelectTrigger id="oak-key" className="flex-1">
                <SelectValue
                  placeholder={
                    keys.isLoading
                      ? t("oak.tool.loading")
                      : t("oak.tool.keyPlaceholder")
                  }
                />
              </SelectTrigger>
              <SelectContent>
                {keys.data?.map((key) => (
                  <SelectItem
                    key={key.id}
                    value={String(key.id)}
                    // 不可用的 Key 可见但不可选
                    disabled={!isUsableKey(key)}
                  >
                    {isUsableKey(key)
                      ? key.name
                      : t("oak.tool.keyUnavailable", { name: key.name })}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            {/* 新建入口始终可用，即使已有 Key */}
            <Button variant="neutral" onClick={() => setCreateOpen(true)}>
              <Plus className="h-4 w-4" aria-hidden="true" />
              {t("oak.keys.create")}
            </Button>
          </div>
          {keys.isError && (
            // Key 列表读取失败时显示 Oak 返回的原因
            <p className="text-caption text-danger-text">
              {oakErrorMessage(t, keys.error)}
            </p>
          )}
          {keys.data && keys.data.length === 0 && (
            // 空列表提示：引导用户新建 Key
            <p className="text-caption text-fg-3">{t("oak.tool.noKeys")}</p>
          )}
        </div>

        {/* 目录加载中与加载失败的状态，失败时显示 Oak 返回的原因 */}
        {keyId !== null && catalog.isLoading && (
          <div className="flex items-center gap-2 text-body text-fg-3">
            <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
            {t("oak.tool.loadingModels")}
          </div>
        )}
        {catalog.isError && (
          <p className="text-caption text-danger-text">
            {oakErrorMessage(t, catalog.error)}
          </p>
        )}

        {/* 协议选择：没有模型的协议禁用，但仍然显示 */}
        {catalog.data && showFormatSelect && (
          <div className="space-y-2">
            <Label htmlFor="oak-format">{t("oak.tool.formatLabel")}</Label>
            <Select value={format ?? undefined} onValueChange={changeFormat}>
              <SelectTrigger id="oak-format">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {catalog.data.map((group) => (
                  <SelectItem
                    key={group.format}
                    value={group.format}
                    // 该协议没有可用模型时不可选
                    disabled={group.models.length === 0}
                  >
                    {t(`oak.formats.${group.format}`)}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        )}

        {/* 主模型选择：当前协议下没有模型时给出原因 */}
        {catalog.data && format !== null && (
          <div className="space-y-2">
            <Label htmlFor="oak-model">{t("oak.tool.modelLabel")}</Label>
            <Select
              value={models.model || undefined}
              onValueChange={(value) =>
                setModels((current) => ({ ...current, model: value }))
              }
              // 当前协议没有模型时禁用模型下拉
              disabled={formatModels.length === 0}
            >
              <SelectTrigger id="oak-model">
                <SelectValue placeholder={t("oak.tool.modelPlaceholder")} />
              </SelectTrigger>
              <SelectContent>
                {formatModels.map((model) => (
                  <SelectItem key={model} value={model}>
                    {model}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            {formatModels.length === 0 && (
              <p className="text-caption text-fg-3">
                {t("oak.tool.noModels", { app: appName })}
              </p>
            )}
          </div>
        )}

        {/* Claude 档位模型：可选，不设置时由 Claude 使用主模型或自身默认值 */}
        {showTiers && format !== null && formatModels.length > 0 && (
          <div className="grid gap-3 sm:grid-cols-3">
            {TIER_FIELDS.map((field) => (
              <div key={field} className="space-y-2">
                <Label htmlFor={`oak-${field}`}>
                  {t(`oak.tool.tiers.${field}`)}
                </Label>
                <Select
                  value={models[field] ?? NONE}
                  onValueChange={(value) => changeTier(field, value)}
                >
                  <SelectTrigger id={`oak-${field}`}>
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {/* “不设置”选项排在最前 */}
                    <SelectItem value={NONE}>
                      {t("oak.tool.tierDefault")}
                    </SelectItem>
                    {formatModels.map((model) => (
                      <SelectItem key={model} value={model}>
                        {model}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
            ))}
          </div>
        )}

        <div className="flex justify-end">
          <Button
            variant="solid"
            // 选择不完整或正在写入时不可提交
            disabled={!selectionValid || apply.isPending}
            onClick={submit}
          >
            {apply.isPending && (
              <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
            )}
            {t("oak.tool.apply")}
          </Button>
        </div>
      </section>

      {/* 默认名称带上工具名，便于在 Oak 网页区分各工具使用的 Key */}
      <OakCreateKeyDialog
        open={createOpen}
        onOpenChange={setCreateOpen}
        defaultName={`Acorn-${appName}`}
        // 新建成功后直接切到新 Key，并重新加载它的模型目录
        onCreated={(key) => changeKey(String(key.id))}
      />
    </div>
  );
}
