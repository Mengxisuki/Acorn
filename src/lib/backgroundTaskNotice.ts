import i18n from "@/i18n";
import { toast } from "@/lib/toast";
import { usageApi } from "@/lib/api/usage";
import { queryClient } from "@/lib/query";
import { MODELS_DEV_SYNC_CONFIG_QUERY_KEY } from "@/lib/modelsDevAutoSync";
import { extractErrorMessage } from "@/utils/errorUtils";

// 模型定价同步失败时，每次启动最多提示一次。
let shownThisLaunch = false;
const MAX_DETAIL_LENGTH = 300;

/** 连接层失败（reqwest 的原文）：原文又长又只有 URL，换成一句话，原文仍在日志里 */
const NETWORK_FAILURE =
  /error sending request|connect|tunnel|dns error|timed out|timeout/i;

function detailOf(error: unknown): string {
  const text = (extractErrorMessage(error) || String(error)).trim();
  if (NETWORK_FAILURE.test(text)) {
    return i18n.t("backgroundTask.networkError");
  }
  return text.length > MAX_DETAIL_LENGTH
    ? `${text.slice(0, MAX_DETAIL_LENGTH)}…`
    : text;
}

async function disableModelsDevAutoSync() {
  try {
    const state = await usageApi.getModelsDevSyncConfig();
    await usageApi.saveModelsDevSyncConfig({
      ...state.config,
      autoSyncEnabled: false,
    });
    await queryClient.invalidateQueries({
      queryKey: MODELS_DEV_SYNC_CONFIG_QUERY_KEY,
    });
    toast.success(i18n.t("backgroundTask.modelsDevSyncDisabled"), {
      duration: 6000,
    });
  } catch (error) {
    toast.error(
      i18n.t("backgroundTask.disableFailed", { error: detailOf(error) }),
    );
  }
}

export function notifyBackgroundTaskFailed(error: unknown) {
  if (shownThisLaunch) return;
  shownThisLaunch = true;

  const detail = detailOf(error);
  // 启动时可能正盖着别的对话框，给足时间看清楚、点按钮
  const common = { duration: 20000, closeButton: true } as const;

  toast.warning(i18n.t("backgroundTask.modelsDevSyncFailed.title"), {
    ...common,
    description: i18n.t("backgroundTask.modelsDevSyncFailed.description", {
      detail,
    }),
    action: {
      label: i18n.t("backgroundTask.disableModelsDevSync"),
      onClick: () => void disableModelsDevAutoSync(),
    },
  });
}
