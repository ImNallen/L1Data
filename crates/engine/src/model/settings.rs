use super::{ProviderConfig, ProviderKind, default_config};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum ColorScheme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    Light,
    Dark,
}

/// A user theme: one card in the picker, holding every variant it was created or imported with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct CustomTheme {
    pub id: String,
    pub name: String,
    pub variants: Vec<CustomThemeVariant>,
}

/// `colors` maps the frontend's token names to CSS colours; the engine only stores it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct CustomThemeVariant {
    pub id: String,
    pub name: String,
    pub appearance: Appearance,
    pub colors: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum Density {
    Compact,
    #[default]
    Standard,
    Spacious,
}

/// `family` is a name the frontend's font registry resolves to a CSS stack; unknown names pass through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FontSetting {
    pub family: String,
    pub size: u16,
}

impl FontSetting {
    fn interface_default() -> Self {
        Self { family: "Inter".into(), size: 13 }
    }

    fn code_default() -> Self {
        Self { family: "JetBrains Mono".into(), size: 13 }
    }
}

/// `System` follows the operating system's reduce-motion accessibility setting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum ReduceMotion {
    #[default]
    System,
    On,
    Off,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum AssistantAccess {
    #[default]
    SchemaOnly,
    Full,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub assistant_access: AssistantAccess,
    pub max_rows: u32,
    pub max_result_bytes: u64,
    pub table_page_size: u32,
    pub stop_on_error: bool,
    pub color_scheme: ColorScheme,
    /// Theme id painted while the scheme resolves to light.
    pub light_theme: String,
    /// Theme id painted while the scheme resolves to dark.
    pub dark_theme: String,
    pub custom_themes: Vec<CustomTheme>,
    pub interface_font: FontSetting,
    /// Used by the SQL editor and the result grid.
    pub code_font: FontSetting,
    pub density: Density,
    /// 0 turns panel animation off.
    pub panel_motion_ms: u16,
    /// Reduced motion snaps panels open and closed and turns menu and dialog movement into a fade.
    pub reduce_motion: ReduceMotion,
    /// Shade each colored connection in the sidebar tree instead of drawing its dot.
    pub tint_connections: bool,
    /// One per `ProviderKind::ALL`, in that order.
    pub providers: Vec<ProviderConfig>,
    /// Seconds between background provider status checks; 0 turns them off.
    pub provider_health_check_secs: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(tag = "kind", rename_all_fields = "camelCase")]
pub enum SettingsError {
    /// The settings apply until the app quits, and the next launch loads the ones last saved.
    Unsaved { message: String },
}

const DEFAULT_PANEL_MOTION_MS: u16 = 150;

const DEFAULT_PROVIDER_HEALTH_CHECK_SECS: u32 = 300;

const DEFAULT_LIGHT_THEME: &str = "l1-light";

const DEFAULT_DARK_THEME: &str = "l1-dark";

fn provider_configs(saved: Vec<ProviderConfig>) -> Vec<ProviderConfig> {
    ProviderKind::ALL
        .iter()
        .map(|&kind| saved.iter().find(|c| c.provider == kind).cloned().unwrap_or_else(|| default_config(kind)))
        .collect()
}

// Hand-written for the same reason as `TableQuery`: settings saved by older builds still load
// (`theme` became `colorScheme`; the theme, font, density, motion, reduce-motion, tint, and provider fields came later), and the TS binding keeps every field required.
impl<'de> Deserialize<'de> for Settings {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Stored {
            #[serde(default)]
            assistant_access: AssistantAccess,
            max_rows: u32,
            max_result_bytes: u64,
            table_page_size: u32,
            stop_on_error: bool,
            #[serde(default, alias = "theme")]
            color_scheme: ColorScheme,
            light_theme: Option<String>,
            dark_theme: Option<String>,
            #[serde(default)]
            custom_themes: Vec<CustomTheme>,
            interface_font: Option<FontSetting>,
            code_font: Option<FontSetting>,
            #[serde(default)]
            density: Density,
            panel_motion_ms: Option<u16>,
            #[serde(default)]
            reduce_motion: ReduceMotion,
            #[serde(default)]
            tint_connections: bool,
            providers: Option<Vec<ProviderConfig>>,
            provider_health_check_secs: Option<u32>,
        }
        let s = Stored::deserialize(d)?;
        Ok(Settings {
            assistant_access: s.assistant_access,
            max_rows: s.max_rows,
            max_result_bytes: s.max_result_bytes,
            table_page_size: s.table_page_size,
            stop_on_error: s.stop_on_error,
            color_scheme: s.color_scheme,
            light_theme: s.light_theme.unwrap_or_else(|| DEFAULT_LIGHT_THEME.into()),
            dark_theme: s.dark_theme.unwrap_or_else(|| DEFAULT_DARK_THEME.into()),
            custom_themes: s.custom_themes,
            interface_font: s.interface_font.unwrap_or_else(FontSetting::interface_default),
            code_font: s.code_font.unwrap_or_else(FontSetting::code_default),
            density: s.density,
            panel_motion_ms: s.panel_motion_ms.unwrap_or(DEFAULT_PANEL_MOTION_MS),
            reduce_motion: s.reduce_motion,
            tint_connections: s.tint_connections,
            providers: provider_configs(s.providers.unwrap_or_default()),
            provider_health_check_secs: s.provider_health_check_secs.unwrap_or(DEFAULT_PROVIDER_HEALTH_CHECK_SECS),
        })
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            assistant_access: AssistantAccess::SchemaOnly,
            max_rows: 200_000,
            max_result_bytes: 512 * 1024 * 1024,
            table_page_size: 500,
            stop_on_error: true,
            color_scheme: ColorScheme::System,
            light_theme: DEFAULT_LIGHT_THEME.into(),
            dark_theme: DEFAULT_DARK_THEME.into(),
            custom_themes: Vec::new(),
            interface_font: FontSetting::interface_default(),
            code_font: FontSetting::code_default(),
            density: Density::Standard,
            panel_motion_ms: DEFAULT_PANEL_MOTION_MS,
            reduce_motion: ReduceMotion::System,
            tint_connections: false,
            providers: provider_configs(Vec::new()),
            provider_health_check_secs: DEFAULT_PROVIDER_HEALTH_CHECK_SECS,
        }
    }
}
