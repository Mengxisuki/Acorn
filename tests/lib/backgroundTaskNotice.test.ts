import { beforeEach, describe, expect, it, vi } from "vitest";

const warning = vi.fn();
const success = vi.fn();
const getModelsDevSyncConfig = vi.fn();
const saveModelsDevSyncConfig = vi.fn();

vi.mock("@/lib/toast", () => ({
  toast: { warning, success, error: vi.fn() },
}));
vi.mock("@/lib/api/usage", () => ({
  usageApi: { getModelsDevSyncConfig, saveModelsDevSyncConfig },
}));

async function load() {
  vi.resetModules();
  return import("@/lib/backgroundTaskNotice");
}

type Options = { action: { onClick: () => void }; description: string };
const lastOptions = () => warning.mock.calls.at(-1)?.[1] as Options;

describe("notifyBackgroundTaskFailed", () => {
  beforeEach(() => {
    warning.mockReset();
    success.mockReset();
    getModelsDevSyncConfig.mockReset();
    saveModelsDevSyncConfig.mockReset();
  });

  it("shows the models.dev failure at most once per launch", async () => {
    const { notifyBackgroundTaskFailed } = await load();
    notifyBackgroundTaskFailed(
      new Error("error sending request for url (https://models.dev/api.json)"),
    );
    notifyBackgroundTaskFailed("offline");

    const { default: i18n } = await import("@/i18n");
    expect(warning).toHaveBeenCalledTimes(1);
    expect(warning.mock.calls[0][0]).toBe(
      i18n.t("backgroundTask.modelsDevSyncFailed.title"),
    );
    expect(lastOptions().description).toContain(
      i18n.t("backgroundTask.networkError"),
    );
  });

  it("turns off models.dev auto sync from the notice", async () => {
    const config = {
      autoSyncEnabled: true,
      includeCommonModels: true,
      selectedModelKeys: ["a"],
      excludedCommonModelKeys: [],
      lastSyncAt: null,
      lastSyncError: null,
    };
    getModelsDevSyncConfig.mockResolvedValue({ config, configPath: "/x" });
    saveModelsDevSyncConfig.mockResolvedValue(undefined);

    const { notifyBackgroundTaskFailed } = await load();
    notifyBackgroundTaskFailed("offline");
    lastOptions().action.onClick();

    await vi.waitFor(() => expect(success).toHaveBeenCalled());
    expect(saveModelsDevSyncConfig).toHaveBeenCalledWith({
      ...config,
      autoSyncEnabled: false,
    });
  });
});
