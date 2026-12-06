import type { AppearanceConfig, ThemeSkin, ToastTone } from "../lib/types";
import { Modal } from "./ui";
import { AppearanceContent } from "../views/settings/AppearanceSection";

interface Props {
  open: boolean;
  onClose: () => void;
  appearance: AppearanceConfig;
  wallpaperUrl: string | null;
  onChangeAppearance: (patch: Partial<AppearanceConfig>) => void;
  onSelectSkin: (skin: ThemeSkin) => void;
  onUploadWallpaper: (dataUrl: string) => Promise<void>;
  onClearWallpaper: () => Promise<void>;
  notify: (message: string, tone?: ToastTone) => void;
}

export function ThemeQuickModal({
  open,
  onClose,
  appearance,
  wallpaperUrl,
  onChangeAppearance,
  onSelectSkin,
  onUploadWallpaper,
  onClearWallpaper,
  notify,
}: Props) {
  return (
    <Modal
      open={open}
      onClose={onClose}
      title="个性化主题与背景"
      description="切换主题皮肤、浅色/深色模式或自定义本地壁纸，实时生效"
      width="max-w-3xl"
    >
      <AppearanceContent
        appearance={appearance}
        wallpaperUrl={wallpaperUrl}
        onChangeAppearance={onChangeAppearance}
        onSelectSkin={onSelectSkin}
        onUploadWallpaper={onUploadWallpaper}
        onClearWallpaper={onClearWallpaper}
        notify={notify}
        compact
      />
    </Modal>
  );
}
