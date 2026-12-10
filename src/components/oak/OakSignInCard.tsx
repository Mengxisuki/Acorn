// 登录卡只在未登录时由 OakToolView 渲染。
import { Loader2, LogIn } from "lucide-react";
import { useTranslation } from "react-i18next";

import { Button } from "@/components/ui/button";
import { oakApi, oakErrorCode, oakErrorMessage } from "@/lib/api/oak";
import { useOakSignIn } from "@/lib/query/oak";
import { toast } from "@/lib/toast";

/**
 * 未登录时的登录卡：点按钮用系统浏览器打开 Oak 授权页，等待用户在网页确认。
 * 等待期间可以取消；用户主动取消不弹错误提示。
 */
export function OakSignInCard() {
  // 所有文案走 i18n，八种语言的键在 `oak.signIn` 下。
  const { t } = useTranslation();
  // 登录是一次长时间等待的变更：期间按钮显示等待状态，并提供取消。
  const signIn = useOakSignIn();

  // 成功后查询层已写入新的登录状态，界面会自动切换到配置面板。
  const start = () =>
    signIn.mutate(undefined, {
      // 成功提示里显示账号显示名，没有显示名时用用户名。
      onSuccess: (status) =>
        toast.success(
          t("oak.signIn.success", {
            name: status.account?.displayName || status.account?.username,
          }),
        ),
      onError: (error) => {
        // 用户主动取消或开始了新的登录，不算错误。
        if (oakErrorCode(error) === "CANCELLED") return;
        // 其余失败（拒绝、超时、网络）给出具体原因。
        toast.error(oakErrorMessage(t, error));
      },
    });

  return (
    <div className="flex flex-col items-center justify-center px-6 py-16 text-center">
      <div className="flex max-w-lg flex-col items-center rounded-panel px-6 py-4">
        {/* 标题与说明：等待期间说明改为“请在浏览器完成登录” */}
        <h2 className="text-section text-fg-1">{t("oak.signIn.title")}</h2>
        <p className="mt-2 max-w-lg text-body text-fg-2">
          {signIn.isPending
            ? t("oak.signIn.waiting")
            : t("oak.signIn.description")}
        </p>
        <div className="mt-5 flex items-center gap-2">
          {/* 等待浏览器授权时禁用登录按钮，避免同时开启多个回调监听 */}
          {signIn.isPending ? (
            <>
              <Button variant="neutral" disabled>
                <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
                {t("oak.signIn.waitingButton")}
              </Button>
              <Button
                variant="quiet"
                onClick={() => void oakApi.cancelSignIn()}
              >
                {t("common.cancel")}
              </Button>
            </>
          ) : (
            // 页面上唯一的实心按钮：登录
            <Button variant="solid" onClick={start}>
              <LogIn className="h-4 w-4" aria-hidden="true" />
              {t("oak.signIn.button")}
            </Button>
          )}
        </div>
      </div>
    </div>
  );
}
