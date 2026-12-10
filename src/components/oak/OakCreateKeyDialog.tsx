import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { oakErrorMessage, type OakKey } from "@/lib/api/oak";
import { useOakCreateKey } from "@/lib/query/oak";
import { toast } from "@/lib/toast";

// 受控对话框：开关由父组件管理。
interface OakCreateKeyDialogProps {
  /** 是否打开 */
  open: boolean;
  /** 打开状态变化回调 */
  onOpenChange: (open: boolean) => void;
  /** 默认名称，例如 `Acorn-Codex` */
  defaultName: string;
  /** 创建成功后回传新 Key，调用方据此选中它 */
  onCreated: (key: OakKey) => void;
}

/** Oak 允许的 Key 名称长度上限 */
const MAX_NAME_LENGTH = 50;

/**
 * 在 Oak 上新建一个不限额度、永不过期的 Key。额度与可用模型仍受 Oak 账号本身约束；
 * 需要限额或模型限制时，到 Oak 网页编辑这个 Key。
 */
export function OakCreateKeyDialog(props: OakCreateKeyDialogProps) {
  const { t } = useTranslation();
  // 创建成功后查询层会刷新 Key 列表。
  const createKey = useOakCreateKey();
  // 名称输入的本地草稿。
  const [name, setName] = useState(props.defaultName);

  // 每次打开都恢复默认名称，避免沿用上一次的输入
  useEffect(() => {
    if (props.open) setName(props.defaultName);
  }, [props.open, props.defaultName]);

  // 与后端相同的长度规则，提前禁用按钮。
  const trimmed = name.trim();
  // 空名称或超长时禁用创建按钮。
  const valid = trimmed.length > 0 && trimmed.length <= MAX_NAME_LENGTH;

  // 回车与按钮共用同一提交逻辑。
  const submit = () => {
    if (!valid) return;
    createKey.mutate(trimmed, {
      // 先通知父组件选中新 Key，再关闭对话框。
      onSuccess: (key) => {
        toast.success(t("oak.keys.created", { name: key.name }));
        props.onCreated(key);
        props.onOpenChange(false);
      },
      // 失败时保留对话框和输入，方便修改后重试。
      onError: (error) => toast.error(oakErrorMessage(t, error)),
    });
  };

  return (
    <Dialog open={props.open} onOpenChange={props.onOpenChange}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{t("oak.keys.createTitle")}</DialogTitle>
          <DialogDescription>
            {t("oak.keys.createDescription")}
          </DialogDescription>
        </DialogHeader>
        {/* Key 名称：仅用于在 Oak 网页识别，不影响调用 */}
        <div className="space-y-2">
          <Label htmlFor="oak-key-name">{t("oak.keys.nameLabel")}</Label>
          <Input
            id="oak-key-name"
            value={name}
            // 浏览器层面也限制长度，避免输入超长名称
            maxLength={MAX_NAME_LENGTH}
            onChange={(event) => setName(event.target.value)}
            onKeyDown={(event) => {
              {
                /* 回车直接创建 */
              }
              if (event.key === "Enter") submit();
            }}
          />
        </div>
        <DialogFooter>
          <Button variant="neutral" onClick={() => props.onOpenChange(false)}>
            {t("common.cancel")}
          </Button>
          <Button
            variant="solid"
            // 创建中禁用，防止重复创建
            disabled={!valid || createKey.isPending}
            onClick={submit}
          >
            {t("oak.keys.create")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
