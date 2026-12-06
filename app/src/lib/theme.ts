import type { AppearanceConfig, ThemeMode, ThemeSkin } from "./types";

export interface ThemeSkinMeta {
  key: ThemeSkin;
  name: string;
  enName: string;
  description: string;
  motifLabel: string;
  defaultMode: ThemeMode;
  preview: {
    canvas: string;
    sidebar: string;
    accent: string;
    card: string;
    dot: string;
  };
}

export const THEME_SKINS: ThemeSkinMeta[] = [
  {
    key: "ocean",
    name: "海洋",
    enName: "Ocean",
    description: "清澈蔚蓝与层叠浪花，通透清爽",
    motifLabel: "波浪 · 气泡",
    defaultMode: "light",
    preview: {
      canvas: "linear-gradient(135deg, #dbeafe 0%, #cffafe 50%, #e0f2fe 100%)",
      sidebar: "linear-gradient(180deg, rgba(12, 74, 110, 0.88) 0%, rgba(14, 116, 144, 0.86) 100%)",
      accent: "#0284c7",
      card: "rgba(255, 255, 255, 0.88)",
      dot: "#38bdf8",
    },
  },
  {
    key: "maple",
    name: "枫叶",
    enName: "Maple",
    description: "秋日红枫与落叶暮光，温润雅致",
    motifLabel: "红枫 · 落叶",
    defaultMode: "light",
    preview: {
      canvas: "linear-gradient(135deg, #ffedd5 0%, #fee2e2 50%, #fef3c7 100%)",
      sidebar: "linear-gradient(180deg, rgba(124, 45, 18, 0.88) 0%, rgba(154, 52, 18, 0.86) 100%)",
      accent: "#dc4c2e",
      card: "rgba(255, 252, 248, 0.88)",
      dot: "#fb923c",
    },
  },
  {
    key: "rainforest",
    name: "雨林",
    enName: "Rainforest",
    description: "晨雾翠叶与细雨微光，宁静护眼",
    motifLabel: "热带叶 · 细雨",
    defaultMode: "light",
    preview: {
      canvas: "linear-gradient(135deg, #d1fae5 0%, #ccfbf1 52%, #ecfccb 100%)",
      sidebar: "linear-gradient(180deg, rgba(6, 78, 59, 0.9) 0%, rgba(17, 94, 89, 0.86) 100%)",
      accent: "#059669",
      card: "rgba(255, 255, 255, 0.88)",
      dot: "#34d399",
    },
  },
  {
    key: "starry",
    name: "星空",
    enName: "Starry Night",
    description: "深邃星云、星轨与流星，沉浸夜空",
    motifLabel: "繁星 · 流星",
    defaultMode: "dark",
    preview: {
      canvas: "linear-gradient(135deg, #090d1f 0%, #1e1b4b 50%, #0f172a 100%)",
      sidebar: "linear-gradient(180deg, rgba(15, 23, 42, 0.9) 0%, rgba(30, 27, 75, 0.88) 100%)",
      accent: "#818cf8",
      card: "rgba(23, 28, 52, 0.84)",
      dot: "#a78bfa",
    },
  },
  {
    key: "desert",
    name: "沙漠",
    enName: "Desert",
    description: "落日沙丘与流动风沙，柔和松弛",
    motifLabel: "沙丘 · 风沙",
    defaultMode: "light",
    preview: {
      canvas: "linear-gradient(135deg, #fef3c7 0%, #fde68a 42%, #ffedd5 100%)",
      sidebar: "linear-gradient(180deg, rgba(120, 53, 15, 0.88) 0%, rgba(146, 64, 14, 0.85) 100%)",
      accent: "#c9731c",
      card: "rgba(255, 253, 247, 0.88)",
      dot: "#f59e0b",
    },
  },
  {
    key: "sakura",
    name: "樱雾",
    enName: "Sakura",
    description: "春樱粉霞与轻盈飘瓣，温柔灵动",
    motifLabel: "樱瓣 · 柔雾",
    defaultMode: "light",
    preview: {
      canvas: "linear-gradient(135deg, #fce7f3 0%, #f3e8ff 52%, #ffe4e6 100%)",
      sidebar: "linear-gradient(180deg, rgba(131, 24, 67, 0.86) 0%, rgba(107, 33, 168, 0.84) 100%)",
      accent: "#db2777",
      card: "rgba(255, 252, 254, 0.88)",
      dot: "#f472b6",
    },
  },
  {
    key: "cyberpunk",
    name: "赛博夜景",
    enName: "Cyber Night",
    description: "霓虹天际线与赛博网格，未来电光",
    motifLabel: "霓虹 · 城市网格",
    defaultMode: "dark",
    preview: {
      canvas: "linear-gradient(135deg, #090418 0%, #1d0936 52%, #07192b 100%)",
      sidebar: "linear-gradient(180deg, rgba(22, 8, 44, 0.92) 0%, rgba(10, 26, 48, 0.88) 100%)",
      accent: "#ec4899",
      card: "rgba(18, 12, 36, 0.84)",
      dot: "#22d3ee",
    },
  },
  {
    key: "snow_mountain",
    name: "白皑雪山",
    enName: "Alpine Snow",
    description: "凛冽雪峰与飘落冰晶，纯净通透",
    motifLabel: "雪峰 · 飘雪",
    defaultMode: "light",
    preview: {
      canvas: "linear-gradient(135deg, #e2ecf7 0%, #f1f5f9 50%, #dbeafe 100%)",
      sidebar: "linear-gradient(180deg, rgba(30, 58, 95, 0.86) 0%, rgba(51, 84, 122, 0.82) 100%)",
      accent: "#0284c7",
      card: "rgba(255, 255, 255, 0.88)",
      dot: "#bae6fd",
    },
  },
  {
    key: "racing",
    name: "竞速赛车",
    enName: "Model 3 Performance",
    description: "Tesla Model 3 Performance 赛道红与碳纤极速",
    motifLabel: "Model 3P · 竞速流光",
    defaultMode: "dark",
    preview: {
      canvas: "linear-gradient(135deg, #0b0c10 0%, #1c1116 52%, #111319 100%)",
      sidebar: "linear-gradient(180deg, rgba(20, 14, 18, 0.92) 0%, rgba(36, 12, 18, 0.88) 100%)",
      accent: "#e11d48",
      card: "rgba(20, 20, 26, 0.84)",
      dot: "#fb7185",
    },
  },
  {
    key: "spacex",
    name: "SpaceX",
    enName: "Rocket & Orbit",
    description: "火箭升空、地球弧线与星链卫星轨道",
    motifLabel: "火箭 · 卫星轨道",
    defaultMode: "dark",
    preview: {
      canvas: "linear-gradient(135deg, #030712 0%, #0a192f 52%, #040d1e 100%)",
      sidebar: "linear-gradient(180deg, rgba(7, 16, 32, 0.92) 0%, rgba(12, 28, 52, 0.88) 100%)",
      accent: "#38bdf8",
      card: "rgba(12, 20, 36, 0.84)",
      dot: "#f97316",
    },
  },
  {
    key: "classic",
    name: "极简",
    enName: "Classic",
    description: "苹果风格浅灰靛蓝与极简光弧，克制纯粹",
    motifLabel: "极简 · 光弧",
    defaultMode: "system",
    preview: {
      canvas: "linear-gradient(135deg, #eef2ff 0%, #f1f5f9 55%, #e2e8f0 100%)",
      sidebar: "linear-gradient(180deg, rgba(15, 23, 42, 0.9) 0%, rgba(30, 41, 59, 0.88) 100%)",
      accent: "#4f46e5",
      card: "rgba(255, 255, 255, 0.9)",
      dot: "#6366f1",
    },
  },
];

const STORAGE_KEY = "worksinan.appearance.v2";
const LEGACY_THEME_KEY = "worksinan.theme";

const VALID_SKINS = new Set<ThemeSkin>(THEME_SKINS.map((s) => s.key));

export const DEFAULT_APPEARANCE: AppearanceConfig = {
  skin: "ocean",
  mode: "light",
  hasWallpaper: false,
  wallpaperBlur: 8,
  wallpaperOverlay: 0.24,
  glassOpacity: 0.82,
  stageOpacity: 0.68,
  sidebarOpacity: 0.82,
};

export function getSkinMeta(skin: ThemeSkin): ThemeSkinMeta {
  return THEME_SKINS.find((item) => item.key === skin) ?? THEME_SKINS[0];
}

export function readAppearance(): AppearanceConfig {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as Partial<AppearanceConfig>;
      const skin: ThemeSkin =
        parsed.skin && VALID_SKINS.has(parsed.skin) ? parsed.skin : DEFAULT_APPEARANCE.skin;
      const mode: ThemeMode =
        parsed.mode === "light" || parsed.mode === "dark" || parsed.mode === "system"
          ? parsed.mode
          : DEFAULT_APPEARANCE.mode;
      return {
        skin,
        mode,
        hasWallpaper: Boolean(parsed.hasWallpaper),
        wallpaperBlur: clamp(
          typeof parsed.wallpaperBlur === "number"
            ? parsed.wallpaperBlur
            : DEFAULT_APPEARANCE.wallpaperBlur,
          0,
          24,
        ),
        wallpaperOverlay: clamp(
          typeof parsed.wallpaperOverlay === "number"
            ? parsed.wallpaperOverlay
            : DEFAULT_APPEARANCE.wallpaperOverlay,
          0,
          0.78,
        ),
        glassOpacity: clamp(
          typeof parsed.glassOpacity === "number"
            ? parsed.glassOpacity
            : DEFAULT_APPEARANCE.glassOpacity,
          0.35,
          0.96,
        ),
        stageOpacity: clamp(
          typeof parsed.stageOpacity === "number"
            ? parsed.stageOpacity
            : DEFAULT_APPEARANCE.stageOpacity,
          0.25,
          0.94,
        ),
        sidebarOpacity: clamp(
          typeof parsed.sidebarOpacity === "number"
            ? parsed.sidebarOpacity
            : DEFAULT_APPEARANCE.sidebarOpacity,
          0.35,
          0.96,
        ),
      };
    }
  } catch {
    // 忽略损坏的本地存储，回退到默认主题
  }

  // 兼容旧版 worksinan.theme
  const legacy = localStorage.getItem(LEGACY_THEME_KEY);
  if (legacy === "dark") {
    return { ...DEFAULT_APPEARANCE, skin: "starry", mode: "dark" };
  }
  return { ...DEFAULT_APPEARANCE };
}

export function saveAppearance(config: AppearanceConfig): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(config));
    localStorage.setItem(LEGACY_THEME_KEY, config.mode);
  } catch {
    // 忽略写入异常
  }
}

export function resolveIsDark(mode: ThemeMode): boolean {
  if (mode === "dark") return true;
  if (mode === "light") return false;
  return window.matchMedia("(prefers-color-scheme: dark)").matches;
}

export function applyAppearanceToDocument(config: AppearanceConfig): void {
  const root = document.documentElement;
  const dark = resolveIsDark(config.mode);
  root.classList.toggle("dark", dark);
  root.setAttribute("data-skin", config.skin);
  root.setAttribute("data-wallpaper", config.hasWallpaper ? "custom" : "none");
  root.style.setProperty("--ws-wallpaper-blur", `${config.wallpaperBlur}px`);
  root.style.setProperty("--ws-wallpaper-overlay", String(config.wallpaperOverlay));
  root.style.setProperty("--ws-surface-alpha", String(config.glassOpacity));
  root.style.setProperty("--ws-stage-alpha", String(config.stageOpacity));
  root.style.setProperty("--ws-sidebar-alpha", String(config.sidebarOpacity));
  root.style.setProperty(
    "--ws-header-alpha",
    String(clamp(config.stageOpacity + 0.04, 0.3, 0.94)),
  );
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}
