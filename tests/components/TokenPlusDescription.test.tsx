import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { createInstance } from "i18next";
import { I18nextProvider } from "react-i18next";
import zh from "@/i18n/locales/zh.json";
import { ApiKeySection } from "@/components/providers/forms/shared/ApiKeySection";

describe("Legacy promotion metadata", () => {
  it("keeps the field hint when a preset still carries a promotion key", async () => {
    const i18n = createInstance();
    await i18n.init({ lng: "zh", resources: { zh: { translation: zh } } });
    const { container } = render(
      <I18nextProvider i18n={i18n}>
        <ApiKeySection
          value=""
          onChange={() => {}}
          category="aggregator"
          shouldShowLink
          websiteUrl="https://www.tokenplus.cn/workspace"
          partnerPromotionKey="tokenplus"
          hint="API key hint"
        />
      </I18nextProvider>,
    );
    expect(screen.getByText("API key hint")).toBeVisible();
    expect(container.textContent).not.toContain("TokenPlus");
  });
});
