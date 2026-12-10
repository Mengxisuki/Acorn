import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

// 被测组件使用真实实现，只替换 oakApi。
import { OakToolPanel } from "@/components/oak/OakToolPanel";
import type { OakStatus } from "@/lib/api/oak";

// Oak 工具面板的关键路径：默认选中可用 Key → 按协议列出模型 → 写入时提交所选参数。
// 只替换与后端通信的 oakApi，其余（查询、默认值推导、校验）使用真实实现。
const oakMocks = vi.hoisted(() => ({
  listKeys: vi.fn(),
  toolCatalog: vi.fn(),
  toolBinding: vi.fn(),
  applyTool: vi.fn(),
}));

// 保留 oakErrorMessage 等真实函数，只覆盖与后端通信的方法。
vi.mock("@/lib/api/oak", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/api/oak")>();
  return { ...actual, oakApi: { ...actual.oakApi, ...oakMocks } };
});

// 已登录状态：面板只在登录后渲染。
const status: OakStatus = {
  signedIn: true,
  account: { username: "oak-user", displayName: "Oak User", group: "default" },
  expiresAt: 1_900_000_000,
};

// 每个用例使用独立的 QueryClient，避免缓存在用例间串用。
function renderPanel(appId: "claude" | "opencode") {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  // 面板依赖 React Query，需要包在 QueryClientProvider 中。
  render(
    <QueryClientProvider client={client}>
      <OakToolPanel appId={appId} status={status} />
    </QueryClientProvider>,
  );
}

// 通过标签找到下拉框，等它可用后再打开并点选，模拟真实操作顺序。
async function choose(label: string, option: string) {
  const user = userEvent.setup();
  const trigger = await screen.findByLabelText(label);
  await waitFor(() => expect(trigger).toBeEnabled());
  await user.click(trigger);
  // 选项渲染在 portal 里，用 screen 全局查找。
  await user.click(await screen.findByRole("option", { name: option }));
}

beforeEach(() => {
  // jsdom 没有 scrollIntoView，Radix Select 打开列表时会调用它
  Element.prototype.scrollIntoView ??= () => {};
  for (const mock of Object.values(oakMocks)) mock.mockReset();
  // 第一个 Key 不可用，用来验证默认选中的是第一个“可用” Key。
  oakMocks.listKeys.mockResolvedValue([
    {
      id: 1,
      name: "disabled",
      status: 2,
      expiredTime: -1,
      unlimitedQuota: true,
      remainQuota: 0,
      group: "",
    },
    {
      id: 2,
      name: "main",
      status: 1,
      expiredTime: -1,
      unlimitedQuota: true,
      remainQuota: 0,
      group: "",
    },
  ]);
  // 默认未写入过配置。
  oakMocks.toolBinding.mockResolvedValue(null);
  // 写入接口原样回显提交的参数，便于断言。
  oakMocks.applyTool.mockImplementation(
    async (_app, keyId, format, models) => ({
      keyId,
      keyName: "main",
      format,
      models,
      providerId: "oak",
    }),
  );
});

describe("OakToolPanel", () => {
  it("defaults to the first usable key and applies the chosen Claude models", async () => {
    // Claude 只有 Anthropic 一种协议。
    oakMocks.toolCatalog.mockResolvedValue([
      { format: "anthropic", models: ["claude-opus", "claude-haiku"] },
    ]);
    renderPanel("claude");

    await waitFor(() =>
      expect(oakMocks.toolCatalog).toHaveBeenCalledWith("claude", 2),
    );
    // 只有一个协议时不显示协议选择
    expect(screen.queryByLabelText("oak.tool.formatLabel")).toBeNull();

    // 主模型未选时写入按钮不可用。
    const apply = screen.getByRole("button", { name: "oak.tool.apply" });
    expect(apply).toBeDisabled();
    // 依次选择主模型与 Haiku 档位，再提交。
    await choose("oak.tool.modelLabel", "claude-opus");
    await choose("oak.tool.tiers.haikuModel", "claude-haiku");
    await userEvent.setup().click(apply);

    await waitFor(() =>
      expect(oakMocks.applyTool).toHaveBeenCalledWith(
        "claude",
        2,
        "anthropic",
        {
          model: "claude-opus",
          haikuModel: "claude-haiku",
        },
      ),
    );
  });

  it("lists only the models of the selected protocol and resets the model when it changes", async () => {
    oakMocks.toolCatalog.mockResolvedValue([
      // OpenCode 有三种协议；Responses 分组为空用于验证禁用。
      { format: "openai_chat", models: ["gpt-chat"] },
      { format: "anthropic", models: ["claude-opus"] },
      { format: "openai_responses", models: [] },
    ]);
    renderPanel("opencode");

    await choose("oak.tool.modelLabel", "gpt-chat");
    // 换协议后已选模型被清空，必须重新选择。
    await choose("oak.tool.formatLabel", "oak.formats.anthropic");
    expect(
      screen.getByRole("button", { name: "oak.tool.apply" }),
    ).toBeDisabled();

    const user = userEvent.setup();
    await user.click(screen.getByLabelText("oak.tool.modelLabel"));
    // 新协议下的模型列表不应包含旧协议的模型。
    const listbox = await screen.findByRole("listbox");
    expect(
      within(listbox).queryByRole("option", { name: "gpt-chat" }),
    ).toBeNull();
    await user.click(
      within(listbox).getByRole("option", { name: "claude-opus" }),
    );
    await user.click(screen.getByRole("button", { name: "oak.tool.apply" }));

    await waitFor(() =>
      expect(oakMocks.applyTool).toHaveBeenCalledWith(
        "opencode",
        2,
        "anthropic",
        {
          model: "claude-opus",
        },
      ),
    );
  });
});
