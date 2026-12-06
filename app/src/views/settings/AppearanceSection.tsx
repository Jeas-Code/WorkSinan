import { useRef, useState } from "react";
import type { ChangeEvent, DragEvent } from "react";
import {
  Check,
  ImagePlus,
  Monitor,
  Moon,
  RotateCcw,
  Sparkles,
  Sun,
  Trash2,
  Upload,
} from "lucide-react";
import type { AppearanceConfig, ThemeMode, ThemeSkin, ToastTone } from "../../lib/types";
import { DEFAULT_APPEARANCE, THEME_SKINS } from "../../lib/theme";
import { readImageFileAsDataUrl } from "../../lib/wallpaperDb";
import { cn, errText } from "../../lib/utils";
import { SecondaryButton, SectionCard } from "../../components/ui";

interface Props {
  appearance: AppearanceConfig;
  wallpaperUrl: string | null;
  onChangeAppearance: (patch: Partial<AppearanceConfig>) => void;
  onSelectSkin: (skin: ThemeSkin) => void;
  onUploadWallpaper: (dataUrl: string) => Promise<void>;
  onClearWallpaper: () => Promise<void>;
  notify: (message: string, tone?: ToastTone) => void;
  compact?: boolean;
}

const MODE_OPTIONS: Array<{
  key: ThemeMode;
  label: string;
  icon: typeof Sun;
}> = [
  { key: "light", label: "浅色", icon: Sun },
  { key: "dark", label: "深色", icon: Moon },
  { key: "system", label: "跟随系统", icon: Monitor },
];

export function AppearanceContent({
  appearance,
  wallpaperUrl,
  onChangeAppearance,
  onSelectSkin,
  onUploadWallpaper,
  onClearWallpaper,
  notify,
  compact = false,
}: Props) {
  const fileInputRef = useRef<HTMLInputElement>(null);
  const [dragging, setDragging] = useState(false);
  const [uploading, setUploading] = useState(false);

  const handleFile = async (file: File | undefined) => {
    if (!file) return;
    setUploading(true);
    try {
      const dataUrl = await readImageFileAsDataUrl(file);
      await onUploadWallpaper(dataUrl);
      notify("自定义背景图已应用", "success");
    } catch (error) {
      notify(errText(error), "error");
    } finally {
      setUploading(false);
      if (fileInputRef.current) fileInputRef.current.value = "";
    }
  };

  const handleFileChange = (event: ChangeEvent<HTMLInputElement>) => {
    void handleFile(event.target.files?.[0]);
  };

  const handleDrop = (event: DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    setDragging(false);
    void handleFile(event.dataTransfer.files?.[0]);
  };

  const resetEffects = () => {
    onChangeAppearance({
      wallpaperBlur: DEFAULT_APPEARANCE.wallpaperBlur,
      wallpaperOverlay: DEFAULT_APPEARANCE.wallpaperOverlay,
      glassOpacity: DEFAULT_APPEARANCE.glassOpacity,
      stageOpacity: DEFAULT_APPEARANCE.stageOpacity,
      sidebarOpacity: DEFAULT_APPEARANCE.sidebarOpacity,
    });
    notify("毛玻璃与背景参数已恢复默认", "info");
  };

  return (
    <div className="space-y-6">
      {/* 主题皮肤画廊 */}
      <div>
        <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
          <div>
            <p className="text-xs font-semibold text-slate-800">主题皮肤（{THEME_SKINS.length} 套）</p>
            <p className="mt-0.5 text-[11px] text-slate-400">
              每套皮肤均内置专属氛围元素点缀，支持独立搭配浅色 / 深色模式
            </p>
          </div>
          <div className="inline-flex items-center gap-1 rounded-[10px] bg-slate-100/90 p-1">
            {MODE_OPTIONS.map((item) => {
              const Icon = item.icon;
              const active = appearance.mode === item.key;
              return (
                <button
                  key={item.key}
                  type="button"
                  onClick={() => onChangeAppearance({ mode: item.key })}
                  className={cn(
                    "inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-[11px] font-medium transition",
                    active
                      ? "bg-white text-slate-900 shadow-sm"
                      : "text-slate-500 hover:text-slate-700",
                  )}
                >
                  <Icon size={12} />
                  {item.label}
                </button>
              );
            })}
          </div>
        </div>

        {wallpaperUrl ? (
          <div className="mb-3 flex items-center justify-between gap-2 rounded-lg border border-indigo-200/70 bg-indigo-50/70 px-3 py-2 text-[11px] text-indigo-700">
            <span>当前已启用自定义背景图，清除后可完整展示主题专属壁纸与元素点缀。</span>
            <button
              type="button"
              onClick={() => {
                void onClearWallpaper().then(() => notify("已清除自定义背景图，已恢复主题专属背景", "info"));
              }}
              className="shrink-0 font-medium underline underline-offset-2 hover:opacity-80"
            >
              清除壁纸
            </button>
          </div>
        ) : null}

        <div
          className={cn(
            "grid gap-3",
            compact
              ? "grid-cols-2 sm:grid-cols-3"
              : "grid-cols-2 sm:grid-cols-3 lg:grid-cols-4",
          )}
        >
          {THEME_SKINS.map((skin) => {
            const active = appearance.skin === skin.key;
            return (
              <button
                key={skin.key}
                type="button"
                onClick={() => onSelectSkin(skin.key)}
                className={cn(
                  "group relative flex flex-col overflow-hidden rounded-xl border p-2.5 text-left transition-all duration-200 hover:-translate-y-0.5",
                  active
                    ? "border-indigo-500 bg-indigo-50/70 ring-2 ring-indigo-200"
                    : "border-slate-200/80 bg-white/70 hover:border-slate-300 hover:bg-white",
                )}
              >
                {/* 迷你 macOS 风格界面预览 */}
                <div
                  className="relative mb-2.5 flex h-20 w-full gap-1.5 overflow-hidden rounded-[10px] p-1.5 shadow-inner"
                  style={{ background: skin.preview.canvas }}
                >
                  <div
                    className="flex w-7 shrink-0 flex-col gap-1 rounded-md p-1"
                    style={{ background: skin.preview.sidebar }}
                  >
                    <span
                      className="h-2 w-2 rounded-full"
                      style={{ background: skin.preview.dot }}
                    />
                    <span className="h-1.5 w-full rounded-full bg-white/35" />
                    <span className="h-1.5 w-4/5 rounded-full bg-white/20" />
                    <span className="mt-auto h-1.5 w-full rounded-full bg-white/20" />
                  </div>
                  <div
                    className="flex flex-1 flex-col gap-1.5 rounded-md p-1.5 backdrop-blur-sm"
                    style={{ background: skin.preview.card }}
                  >
                    <div className="flex items-center justify-between">
                      <span className="h-1.5 w-10 rounded-full bg-slate-400/40" />
                      <span
                        className="h-2.5 w-6 rounded"
                        style={{ background: skin.preview.accent }}
                      />
                    </div>
                    <div className="grid flex-1 grid-cols-2 gap-1">
                      <span className="rounded bg-slate-400/15" />
                      <span className="rounded bg-slate-400/15" />
                    </div>
                  </div>
                  {active ? (
                    <span
                      className="absolute right-2 top-2 flex h-5 w-5 items-center justify-center rounded-full text-white shadow"
                      style={{ background: skin.preview.accent }}
                    >
                      <Check size={12} strokeWidth={3} />
                    </span>
                  ) : null}
                </div>

                <div className="flex items-center justify-between gap-1 px-0.5">
                  <span className="truncate text-xs font-semibold text-slate-800">{skin.name}</span>
                  <span className="shrink-0 rounded bg-slate-100 px-1.5 py-0.5 text-[9.5px] text-slate-500">
                    {skin.motifLabel}
                  </span>
                </div>
                <p className="mt-0.5 line-clamp-1 px-0.5 text-[10.5px] text-slate-500">
                  {skin.description}
                </p>
              </button>
            );
          })}
        </div>
      </div>

      {/* 自定义背景图 */}
      <div className="rounded-xl border border-slate-200/80 bg-slate-50/60 p-4">
        <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <div className="flex h-7 w-7 items-center justify-center rounded-lg bg-indigo-50 text-indigo-600">
              <Sparkles size={14} />
            </div>
            <div>
              <p className="text-xs font-semibold text-slate-800">自定义背景图与毛玻璃质感</p>
              <p className="text-[11px] text-slate-400">
                上传本地图片作为全局壁纸，搭配磨砂玻璃卡片自动透出氛围光感
              </p>
            </div>
          </div>
          <div className="flex items-center gap-2">
            <SecondaryButton onClick={resetEffects}>
              <RotateCcw size={12} /> 恢复参数
            </SecondaryButton>
            {wallpaperUrl ? (
              <SecondaryButton
                onClick={() => {
                  void onClearWallpaper().then(() => notify("已移除自定义背景图", "info"));
                }}
              >
                <Trash2 size={12} /> 清除背景图
              </SecondaryButton>
            ) : null}
          </div>
        </div>

        <input
          ref={fileInputRef}
          type="file"
          accept="image/*"
          onChange={handleFileChange}
          className="hidden"
        />

        <div className="grid gap-4 md:grid-cols-12">
          {/* 上传/预览区 */}
          <div
            onDragOver={(event) => {
              event.preventDefault();
              setDragging(true);
            }}
            onDragLeave={() => setDragging(false)}
            onDrop={handleDrop}
            onClick={() => fileInputRef.current?.click()}
            className={cn(
              "group relative flex min-h-[140px] cursor-pointer flex-col items-center justify-center overflow-hidden rounded-[10px] border-2 border-dashed p-4 text-center transition md:col-span-5",
              dragging
                ? "border-indigo-500 bg-indigo-50/70"
                : "border-slate-300/80 bg-white/70 hover:border-indigo-400 hover:bg-white",
            )}
          >
            {wallpaperUrl ? (
              <>
                <img
                  src={wallpaperUrl}
                  alt="当前自定义背景"
                  className="absolute inset-0 h-full w-full object-cover"
                />
                <div className="absolute inset-0 bg-slate-950/35 opacity-0 transition group-hover:opacity-100" />
                <div className="relative z-10 flex flex-col items-center gap-1.5 rounded-lg bg-slate-950/55 px-3.5 py-2 text-white backdrop-blur-md">
                  <Upload size={15} />
                  <span className="text-[11px] font-medium">
                    {uploading ? "正在处理图片…" : "点击或拖入更换背景图"}
                  </span>
                </div>
              </>
            ) : (
              <div className="flex flex-col items-center gap-2 text-slate-500">
                <div className="flex h-10 w-10 items-center justify-center rounded-[10px] bg-indigo-50 text-indigo-600">
                  <ImagePlus size={18} />
                </div>
                <div>
                  <p className="text-xs font-medium text-slate-700">
                    {uploading ? "正在加载图片…" : "点击选择或拖拽图片到此处"}
                  </p>
                  <p className="mt-0.5 text-[10.5px] text-slate-400">
                    支持 JPG / PNG / WebP / GIF，仅保存在本机浏览器存储中
                  </p>
                </div>
              </div>
            )}
          </div>

          {/* 质感参数滑块 */}
          <div className="flex flex-col justify-center space-y-3 md:col-span-7">
            <div>
              <div className="mb-1 flex items-center justify-between text-[11px]">
                <span className="font-medium text-slate-700">主界面不透明度</span>
                <span className="font-mono text-slate-500">
                  {Math.round(appearance.stageOpacity * 100)}%
                </span>
              </div>
              <input
                type="range"
                min={0}
                max={96}
                step={2}
                value={Math.round(appearance.stageOpacity * 100)}
                onChange={(event) =>
                  onChangeAppearance({
                    stageOpacity: Number(event.target.value) / 100,
                  })
                }
                className="h-1.5 w-full cursor-pointer accent-indigo-600"
              />
              <p className="mt-0.5 text-[10px] text-slate-400">
                控制主舞台与顶栏的毛玻璃浓度，调至 0% 可完全透出清晰背景图
              </p>
            </div>

            <div>
              <div className="mb-1 flex items-center justify-between text-[11px]">
                <span className="font-medium text-slate-700">菜单栏不透明度</span>
                <span className="font-mono text-slate-500">
                  {Math.round(appearance.sidebarOpacity * 100)}%
                </span>
              </div>
              <input
                type="range"
                min={0}
                max={96}
                step={2}
                value={Math.round(appearance.sidebarOpacity * 100)}
                onChange={(event) =>
                  onChangeAppearance({
                    sidebarOpacity: Number(event.target.value) / 100,
                  })
                }
                className="h-1.5 w-full cursor-pointer accent-indigo-600"
              />
              <p className="mt-0.5 text-[10px] text-slate-400">
                控制左侧导航栏的毛玻璃浓度，调低可透出背景色彩与壁纸
              </p>
            </div>

            <div>
              <div className="mb-1 flex items-center justify-between text-[11px]">
                <span className="font-medium text-slate-700">卡片毛玻璃不透明度</span>
                <span className="font-mono text-slate-500">
                  {Math.round(appearance.glassOpacity * 100)}%
                </span>
              </div>
              <input
                type="range"
                min={20}
                max={96}
                step={2}
                value={Math.round(appearance.glassOpacity * 100)}
                onChange={(event) =>
                  onChangeAppearance({
                    glassOpacity: Number(event.target.value) / 100,
                  })
                }
                className="h-1.5 w-full cursor-pointer accent-indigo-600"
              />
              <p className="mt-0.5 text-[10px] text-slate-400">
                调低可增强卡片透底感，调高可提升文字阅读对比度
              </p>
            </div>

            <div className="grid gap-3 pt-0.5 sm:grid-cols-2">
              <div>
                <div className="mb-1 flex items-center justify-between text-[11px]">
                  <span className="font-medium text-slate-700">背景图模糊度</span>
                  <span className="font-mono text-slate-500">{appearance.wallpaperBlur}px</span>
                </div>
                <input
                  type="range"
                  min={0}
                  max={24}
                  step={1}
                  disabled={!wallpaperUrl}
                  value={appearance.wallpaperBlur}
                  onChange={(event) =>
                    onChangeAppearance({ wallpaperBlur: Number(event.target.value) })
                  }
                  className="h-1.5 w-full cursor-pointer accent-indigo-600 disabled:cursor-not-allowed disabled:opacity-40"
                />
              </div>

              <div>
                <div className="mb-1 flex items-center justify-between text-[11px]">
                  <span className="font-medium text-slate-700">背景柔光遮罩浓度</span>
                  <span className="font-mono text-slate-500">
                    {Math.round(appearance.wallpaperOverlay * 100)}%
                  </span>
                </div>
                <input
                  type="range"
                  min={0}
                  max={75}
                  step={3}
                  disabled={!wallpaperUrl}
                  value={Math.round(appearance.wallpaperOverlay * 100)}
                  onChange={(event) =>
                    onChangeAppearance({
                      wallpaperOverlay: Number(event.target.value) / 100,
                    })
                  }
                  className="h-1.5 w-full cursor-pointer accent-indigo-600 disabled:cursor-not-allowed disabled:opacity-40"
                />
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

export function AppearanceSection(props: Props) {
  return (
    <SectionCard
      title="外观与主题皮肤"
      description="支持海洋、枫叶、雨林、星空、沙漠、樱雾等主题皮肤，并可上传本地图片自定义壁纸与毛玻璃质感"
    >
      <AppearanceContent {...props} />
    </SectionCard>
  );
}
