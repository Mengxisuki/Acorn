// 工具页主内容的入口组件，App 只渲染它。
import { Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";

import { Button } from "@/components/ui/button";
import { oakErrorMessage } from "@/lib/api/oak";
import type { AppId } from "@/lib/api/types";
import { useOakStatus } from "@/lib/query/oak";

import { OakSignInCard } from "./OakSignInCard";
import { OakToolPanel } from "./OakToolPanel";

/**
 * 工具页主内容：按 Oak 登录状态显示登录卡或配置面板。
 * 读取状态失败（如网络不通）时给出原因和重试，不把失败当成“未登录”。
 */
// appId 透传给配置面板；登录状态与工具无关，所有工具共用。
export function OakToolView(props: { appId: AppId }) {
  const { t } = useTranslation();
  // 登录状态由全局查询缓存共享，切换工具时不会重复校验令牌。
  const status = useOakStatus();

  // 首次校验令牌需要访问 Oak，期间显示加载状态。
  if (status.isLoading) {
    return (
      <div className="flex items-center justify-center gap-2 py-16 text-body text-fg-3">
        <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
        {t("oak.tool.loading")}
      </div>
    );
  }
  // 网络等失败显示原因与重试，用户不会被误导重新登录。
  if (status.isError) {
    return (
      <div className="flex flex-col items-center gap-3 py-16 text-center">
        <p className="text-body text-danger-text">
          {oakErrorMessage(t, status.error)}
        </p>
        {/* 重试只重新读取登录状态，不会触发重新登录 */}
        <Button variant="neutral" onClick={() => void status.refetch()}>
          {t("common.retry")}
        </Button>
      </div>
    );
  }
  // 未登录（或令牌已失效被清除）时显示登录卡。
  if (!status.data?.signedIn) return <OakSignInCard />;
  // 已登录：显示该工具的配置面板。
  return <OakToolPanel appId={props.appId} status={status.data} />;
}
