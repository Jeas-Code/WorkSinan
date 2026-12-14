import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invoke(...args),
}));

import { api } from "./api";
import { DEFAULT_APPEARANCE } from "./theme";

describe("api 外观同步命令参数契约", () => {
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockResolvedValue(DEFAULT_APPEARANCE);
  });

  it("syncAppAppearance 必须以 appearance 为键传参（与 Rust 命令形参名一致）", async () => {
    await api.syncAppAppearance(DEFAULT_APPEARANCE);
    expect(invoke).toHaveBeenCalledWith("sync_app_appearance", {
      appearance: DEFAULT_APPEARANCE,
    });
    // 回归防护：曾误传 config 键导致 Tauri 参数解析失败、外观从未落盘
    expect(invoke.mock.calls[0][1]).not.toHaveProperty("config");
  });

  it("getAppAppearance 读取后端持久化的外观配置", async () => {
    await api.getAppAppearance();
    expect(invoke).toHaveBeenCalledWith("get_app_appearance");
  });
});