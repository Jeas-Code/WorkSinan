import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    // 现有用例只覆盖纯逻辑（格式化、标签解析、过滤与分页），
    // 不依赖 DOM，因此不需要 jsdom，CI 上少装一个重量级依赖。
    environment: "node",
    include: ["src/**/*.test.{ts,tsx}"],
    reporters: ["default"],
  },
});