//! WorkSinan 外观主题与壁纸配置持久化模块：
//! 负责将前端外观状态同步到 `<workspace_root>/config/appearance.json`，
//! 供 MCP 工具（`get_app_appearance` / `update_app_appearance`）查询和实时修改，
//! 并通过 Tauri 事件 `appearance-updated` 推送到主窗口即时生效。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy)]
pub struct ThemeSkinInfo {
    pub key: &'static str,
    pub name: &'static str,
    pub en_name: &'static str,
    pub default_mode: &'static str,
    pub is_light: bool,
}

/// 与前端 `app/src/lib/theme.ts` 中 `THEME_SKINS` 严格保持一致
pub const THEME_SKINS: &[ThemeSkinInfo] = &[
    ThemeSkinInfo {
        key: "ocean",
        name: "海洋",
        en_name: "Ocean",
        default_mode: "light",
        is_light: true,
    },
    ThemeSkinInfo {
        key: "maple",
        name: "枫叶",
        en_name: "Maple",
        default_mode: "light",
        is_light: true,
    },
    ThemeSkinInfo {
        key: "rainforest",
        name: "雨林",
        en_name: "Rainforest",
        default_mode: "light",
        is_light: true,
    },
    ThemeSkinInfo {
        key: "starry",
        name: "星空",
        en_name: "Starry Night",
        default_mode: "dark",
        is_light: false,
    },
    ThemeSkinInfo {
        key: "desert",
        name: "沙漠",
        en_name: "Desert",
        default_mode: "light",
        is_light: true,
    },
    ThemeSkinInfo {
        key: "sakura",
        name: "樱雾",
        en_name: "Sakura",
        default_mode: "light",
        is_light: true,
    },
    ThemeSkinInfo {
        key: "cyberpunk",
        name: "赛博夜景",
        en_name: "Cyber Night",
        default_mode: "dark",
        is_light: false,
    },
    ThemeSkinInfo {
        key: "snow_mountain",
        name: "白皑雪山",
        en_name: "Alpine Snow",
        default_mode: "light",
        is_light: true,
    },
    ThemeSkinInfo {
        key: "racing",
        name: "竞速赛车",
        en_name: "Model 3 Performance",
        default_mode: "dark",
        is_light: false,
    },
    ThemeSkinInfo {
        key: "spacex",
        name: "SpaceX",
        en_name: "Rocket & Orbit",
        default_mode: "dark",
        is_light: false,
    },
    ThemeSkinInfo {
        key: "classic",
        name: "极简",
        en_name: "Classic",
        default_mode: "system",
        is_light: true,
    },
];

pub fn find_skin(key: &str) -> Option<&'static ThemeSkinInfo> {
    let normalized = key.trim().to_ascii_lowercase();
    THEME_SKINS.iter().find(|s| s.key == normalized)
}

pub fn valid_skin_keys() -> Vec<&'static str> {
    THEME_SKINS.iter().map(|s| s.key).collect()
}

pub fn skin_catalog_json() -> Value {
    let items: Vec<Value> = THEME_SKINS
        .iter()
        .map(|s| {
            json!({
                "key": s.key,
                "name": s.name,
                "enName": s.en_name,
                "defaultMode": s.default_mode,
                "isLight": s.is_light,
            })
        })
        .collect();
    Value::Array(items)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppearanceConfig {
    #[serde(default = "default_skin")]
    pub skin: String,
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default)]
    pub has_wallpaper: bool,
    #[serde(default = "default_wallpaper_blur")]
    pub wallpaper_blur: f64,
    #[serde(default = "default_wallpaper_overlay")]
    pub wallpaper_overlay: f64,
    #[serde(default = "default_glass_opacity")]
    pub glass_opacity: f64,
    #[serde(default = "default_stage_opacity")]
    pub stage_opacity: f64,
    #[serde(default = "default_sidebar_opacity")]
    pub sidebar_opacity: f64,
}

fn default_skin() -> String {
    "ocean".to_string()
}

fn default_mode() -> String {
    "light".to_string()
}

fn default_wallpaper_blur() -> f64 {
    8.0
}

fn default_wallpaper_overlay() -> f64 {
    0.24
}

fn default_glass_opacity() -> f64 {
    0.82
}

fn default_stage_opacity() -> f64 {
    0.68
}

fn default_sidebar_opacity() -> f64 {
    0.82
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            skin: default_skin(),
            mode: default_mode(),
            has_wallpaper: false,
            wallpaper_blur: default_wallpaper_blur(),
            wallpaper_overlay: default_wallpaper_overlay(),
            glass_opacity: default_glass_opacity(),
            stage_opacity: default_stage_opacity(),
            sidebar_opacity: default_sidebar_opacity(),
        }
    }
}

impl AppearanceConfig {
    pub fn sanitized(mut self) -> Self {
        self.skin = find_skin(&self.skin)
            .map(|s| s.key.to_string())
            .unwrap_or_else(default_skin);
        self.mode = match self.mode.trim().to_ascii_lowercase().as_str() {
            "light" => "light".to_string(),
            "dark" => "dark".to_string(),
            "system" => "system".to_string(),
            _ => default_mode(),
        };
        self.wallpaper_blur = self.wallpaper_blur.clamp(0.0, 24.0);
        self.wallpaper_overlay = self.wallpaper_overlay.clamp(0.0, 0.78);
        self.glass_opacity = self.glass_opacity.clamp(0.35, 0.96);
        self.stage_opacity = self.stage_opacity.clamp(0.25, 0.94);
        self.sidebar_opacity = self.sidebar_opacity.clamp(0.35, 0.96);
        self
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AppearanceUpdatePatch {
    pub skin: Option<String>,
    pub mode: Option<String>,
    pub clear_wallpaper: Option<bool>,
    pub reset_effects: Option<bool>,
    pub wallpaper_blur: Option<f64>,
    pub wallpaper_overlay: Option<f64>,
    pub glass_opacity: Option<f64>,
    pub stage_opacity: Option<f64>,
    pub sidebar_opacity: Option<f64>,
}

pub fn appearance_config_path(workspace_root: &Path) -> PathBuf {
    workspace_root.join("config").join("appearance.json")
}

pub fn load_appearance(workspace_root: &Path) -> AppearanceConfig {
    let path = appearance_config_path(workspace_root);
    fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<AppearanceConfig>(&raw).ok())
        .map(AppearanceConfig::sanitized)
        .unwrap_or_default()
}

pub fn save_appearance(
    workspace_root: &Path,
    cfg: &AppearanceConfig,
) -> Result<AppearanceConfig, String> {
    let clean = cfg.clone().sanitized();
    let path = appearance_config_path(workspace_root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
    }
    let text =
        serde_json::to_string_pretty(&clean).map_err(|e| format!("序列化外观配置失败: {e}"))?;
    fs::write(&path, text).map_err(|e| format!("写入外观配置失败: {e}"))?;
    Ok(clean)
}

/// 应用 MCP 传入的局部外观更新，返回 `(更新后的完整配置, 是否需要清除前端自定义壁纸)`
pub fn apply_appearance_patch(
    workspace_root: &Path,
    patch: &AppearanceUpdatePatch,
) -> Result<(AppearanceConfig, bool), String> {
    let mut cfg = load_appearance(workspace_root);

    if let Some(ref skin_raw) = patch.skin {
        let skin = find_skin(skin_raw).ok_or_else(|| {
            format!(
                "不支持的主题皮肤「{}」，可选值：{}",
                skin_raw.trim(),
                valid_skin_keys().join(", ")
            )
        })?;
        cfg.skin = skin.key.to_string();
        // 未显式指定 mode 时自动跟随该皮肤的默认明暗模式（与前端 selectSkin 行为一致）
        if patch.mode.is_none() {
            cfg.mode = skin.default_mode.to_string();
        }
    }

    if let Some(ref mode_raw) = patch.mode {
        let normalized = mode_raw.trim().to_ascii_lowercase();
        if !matches!(normalized.as_str(), "light" | "dark" | "system") {
            return Err(format!(
                "不支持的明暗模式「{}」，仅支持 light / dark / system",
                mode_raw.trim()
            ));
        }
        cfg.mode = normalized;
    }

    let clear_wallpaper = patch.clear_wallpaper.unwrap_or(false);
    if clear_wallpaper {
        cfg.has_wallpaper = false;
    }

    if patch.reset_effects.unwrap_or(false) {
        let def = AppearanceConfig::default();
        cfg.wallpaper_blur = def.wallpaper_blur;
        cfg.wallpaper_overlay = def.wallpaper_overlay;
        cfg.glass_opacity = def.glass_opacity;
        cfg.stage_opacity = def.stage_opacity;
        cfg.sidebar_opacity = def.sidebar_opacity;
    }

    if let Some(v) = patch.wallpaper_blur {
        cfg.wallpaper_blur = v;
    }
    if let Some(v) = patch.wallpaper_overlay {
        cfg.wallpaper_overlay = v;
    }
    if let Some(v) = patch.glass_opacity {
        cfg.glass_opacity = v;
    }
    if let Some(v) = patch.stage_opacity {
        cfg.stage_opacity = v;
    }
    if let Some(v) = patch.sidebar_opacity {
        cfg.sidebar_opacity = v;
    }

    let saved = save_appearance(workspace_root, &cfg)?;
    Ok((saved, clear_wallpaper))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_save_and_patch_appearance_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        let initial = load_appearance(root);
        assert_eq!(initial.skin, "ocean");
        assert_eq!(initial.mode, "light");
        assert!(!initial.has_wallpaper);

        let with_bg = AppearanceConfig {
            has_wallpaper: true,
            glass_opacity: 0.35,
            ..initial
        };
        save_appearance(root, &with_bg).unwrap();
        assert!(load_appearance(root).has_wallpaper);

        // 切换浅色皮肤 + 清除背景图 + 恢复默认毛玻璃参数
        let (updated, cleared) = apply_appearance_patch(
            root,
            &AppearanceUpdatePatch {
                skin: Some("rainforest".to_string()),
                clear_wallpaper: Some(true),
                reset_effects: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(cleared);
        assert_eq!(updated.skin, "rainforest");
        assert_eq!(updated.mode, "light");
        assert!(!updated.has_wallpaper);
        assert!((updated.glass_opacity - 0.82).abs() < f64::EPSILON);

        // 切深色皮肤且不传 mode 时应自动跟随 dark
        let (dark_cfg, _) = apply_appearance_patch(
            root,
            &AppearanceUpdatePatch {
                skin: Some("starry".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(dark_cfg.skin, "starry");
        assert_eq!(dark_cfg.mode, "dark");

        // 非法皮肤与非法 mode 应返回明确错误
        assert!(apply_appearance_patch(
            root,
            &AppearanceUpdatePatch {
                skin: Some("nonexistent".to_string()),
                ..Default::default()
            }
        )
        .is_err());
        assert!(apply_appearance_patch(
            root,
            &AppearanceUpdatePatch {
                mode: Some("sepia".to_string()),
                ..Default::default()
            }
        )
        .is_err());
    }
}
