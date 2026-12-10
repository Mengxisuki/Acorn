import {
  useMutation,
  useQuery,
  useQueryClient,
  type QueryClient,
} from "@tanstack/react-query";

import {
  isOakSignedOutError,
  oakApi,
  type OakFormat,
  type OakModels,
} from "@/lib/api/oak";
import type { AppId } from "@/lib/api/types";

// Oak 相关的查询与变更。登录失效（UNAUTHORIZED / NOT_SIGNED_IN）时统一刷新登录状态，
// 让界面回到登录卡；其余错误交给调用方提示。

// 查询键按层级组织，便于退出登录时按前缀清除账号相关缓存。
export const oakKeys = {
  all: ["oak"] as const,
  // 登录状态；登录、退出、令牌失效时刷新。
  status: () => [...oakKeys.all, "status"] as const,
  // Key 列表；新建 Key 后刷新。
  keys: () => [...oakKeys.all, "keys"] as const,
  // 模型目录按工具与 Key 区分。
  catalog: (app: AppId, keyId: number) =>
    [...oakKeys.all, "catalog", app, keyId] as const,
  // 本机写入记录按工具区分。
  binding: (app: AppId) => [...oakKeys.all, "binding", app] as const,
};

/** 登录失效时刷新登录状态；返回是否属于这种情况 */
// 不直接清缓存：重新查询登录状态，由后端判断并清除本机令牌。
function refreshIfSignedOut(client: QueryClient, error: unknown): boolean {
  if (!isOakSignedOutError(error)) return false;
  void client.invalidateQueries({ queryKey: oakKeys.status() });
  return true;
}

/** 登录状态：会访问 Oak 校验令牌，所以不频繁重查 */
export function useOakStatus() {
  return useQuery({
    queryKey: oakKeys.status(),
    queryFn: oakApi.status,
    // 五分钟内复用结果，切换工具不会重复访问 Oak。
    staleTime: 5 * 60 * 1000,
    // 失败直接展示，由用户点重试，避免对 Oak 重复请求。
    retry: false,
  });
}

/** 当前账号的 Key 列表；只在已登录时读取 */
// 未登录时不请求，避免产生必然失败的调用。
export function useOakKeys(enabled: boolean) {
  const client = useQueryClient();
  return useQuery({
    queryKey: oakKeys.keys(),
    queryFn: async () => {
      try {
        return await oakApi.listKeys();
      } catch (error) {
        // 令牌失效时顺带刷新登录状态，再把原错误抛给界面。
        refreshIfSignedOut(client, error);
        throw error;
      }
    },
    enabled,
    retry: false,
  });
}

/** 某个 Key 在某个工具下可选的协议与模型 */
// 没选 Key 时不请求；keyId 为空时的查询键只是占位。
export function useOakCatalog(app: AppId, keyId: number | null) {
  const client = useQueryClient();
  return useQuery({
    queryKey: oakKeys.catalog(app, keyId ?? 0),
    queryFn: async () => {
      try {
        return await oakApi.toolCatalog(app, keyId as number);
      } catch (error) {
        refreshIfSignedOut(client, error);
        throw error;
      }
    },
    enabled: keyId !== null,
    retry: false,
  });
}

/** 工具当前写入的 Oak 选择（本机记录，不访问网络） */
export function useOakBinding(app: AppId) {
  return useQuery({
    queryKey: oakKeys.binding(app),
    // 读取本机记录，不涉及网络与登录状态。
    queryFn: () => oakApi.toolBinding(app),
  });
}

// 登录成功直接写入状态缓存，省去一次校验请求。
export function useOakSignIn() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: oakApi.signIn,
    onSuccess: (status) => {
      client.setQueryData(oakKeys.status(), status);
      // 登录后重新读取 Key 列表（可能换了账号）。
      void client.invalidateQueries({ queryKey: oakKeys.keys() });
    },
  });
}

// 无论撤销成功与否都清理缓存：本机已经退出。
export function useOakSignOut() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: oakApi.signOut,
    onSettled: () => {
      // 退出后清掉账号相关缓存；工具绑定是本机记录，保留
      // 移除而不是失效：退出后不应再显示上一个账号的数据。
      client.removeQueries({ queryKey: oakKeys.keys() });
      client.removeQueries({ queryKey: [...oakKeys.all, "catalog"] });
      void client.invalidateQueries({ queryKey: oakKeys.status() });
    },
  });
}

export function useOakCreateKey() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: oakApi.createKey,
    onSuccess: () =>
      void client.invalidateQueries({ queryKey: oakKeys.keys() }),
    onError: (error) => refreshIfSignedOut(client, error),
  });
}

// 写入成功后用返回的绑定更新缓存，界面立即显示“当前使用”。
export function useOakApplyTool(app: AppId) {
  const client = useQueryClient();
  return useMutation({
    // 写入参数：Key、协议与模型。
    mutationFn: (input: {
      keyId: number;
      format: OakFormat;
      models: OakModels;
    }) => oakApi.applyTool(app, input.keyId, input.format, input.models),
    onSuccess: (binding) => {
      client.setQueryData(oakKeys.binding(app), binding);
      // 写入改变了工具的当前供应商，相关列表与托盘需要刷新
      // 工具的当前供应商变了，托盘与其他页面需要刷新。
      void client.invalidateQueries({ queryKey: ["providers", app] });
    },
    onError: (error) => refreshIfSignedOut(client, error),
  });
}

// 移除后绑定置空，并刷新该工具的供应商缓存。
export function useOakRemoveTool(app: AppId) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => oakApi.removeTool(app),
    onSuccess: () => {
      client.setQueryData(oakKeys.binding(app), null);
      void client.invalidateQueries({ queryKey: ["providers", app] });
    },
  });
}
