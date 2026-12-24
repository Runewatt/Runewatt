//! What the `runewatt/dashboards/*` and `runewatt/pictures/sources/*` commands answer with.
//!
//! The web app's types are written from these by `web_types.rs`, so a field added, renamed or
//! dropped here reaches it, and its type check says what no longer fits. A dashboard and a theme
//! are JSON documents the rules in `runewatt_pkg` check: the app describes those itself
//! (`web/src/dashboards/types.ts`, `web/src/themes/schema.ts`).

pub(crate) use crate::automations::replies::reply;

use crate::dashboard_pictures::Picture;
use crate::picture_sources::Item;
use runewatt_pkg::pack_fonts::PackFace;
use serde::Serialize;
use serde_json::Value;
use std::ops::Not;

/// A dashboard, as the list shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct DashboardSummary {
    pub dashboard_id: String,
    pub title: String,
    pub icon: String,
    /// The home dashboard nobody saved yet: the app makes it from the areas.
    pub generated: bool,
    /// Its theme's `ref`; null follows the app's.
    pub theme: Option<String>,
    /// How many cards the asker can see.
    pub cards: usize,
}

/// A dashboard was saved or deleted (`runewatt/dashboards/subscribe`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct DashboardEvent {
    #[cfg_attr(test, ts(type = "'saved' | 'deleted'"))]
    pub event: &'static str,
    pub dashboard_id: String,
}

/// A dashboard to take elsewhere, with the user theme it uses.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct DashboardExport {
    #[cfg_attr(test, ts(type = "1"))]
    pub format: u32,
    #[cfg_attr(test, ts(type = "'runewatt-dashboard-export'"))]
    pub kind: &'static str,
    #[cfg_attr(test, ts(type = "Dashboard"))]
    pub dashboard: Value,
    #[cfg_attr(test, ts(type = "DashboardTheme[]"))]
    pub themes: Vec<Value>,
}

// ------------------------------------------------------------- themes and templates

/// A dashboard theme: a user's own, or from an installed theme pack.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct ThemeEntry {
    /// What a dashboard's `theme` holds: `user:<theme id>` or `pack:<pack id>/<theme id>`.
    #[serde(rename = "ref")]
    pub reference: String,
    #[cfg_attr(test, ts(type = "'user' | 'pack'"))]
    pub source: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub pack_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub pack_name: Option<String>,
    #[cfg_attr(test, ts(type = "DashboardTheme"))]
    pub theme: Value,
    /// The pack's fonts that its `type.faces` names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<Vec<PackFace>>"))]
    pub fonts: Vec<PackFace>,
}

/// An app theme (Settings › Appearance) from an installed theme pack.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct AppThemeEntry {
    pub pack_id: String,
    pub pack_name: String,
    #[cfg_attr(test, ts(type = "Theme"))]
    pub theme: Value,
    /// The pack's fonts that the theme names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<Vec<PackFace>>"))]
    pub fonts: Vec<PackFace>,
}

/// A service a template's buttons call.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct TemplateAction {
    pub service: String,
    /// It always asks for confirmation.
    pub sensitive: bool,
}

/// A dashboard template from an installed theme pack.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct TemplateEntry {
    pub pack_id: String,
    pub pack_name: String,
    pub template_id: String,
    pub title: String,
    pub actions: Vec<TemplateAction>,
    #[cfg_attr(test, ts(type = "Dashboard"))]
    pub dashboard: Value,
}

/// A font from an installed theme pack.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct FontPayload {
    pub font_id: String,
    #[cfg_attr(test, ts(type = "'font/woff2'"))]
    pub content_type: &'static str,
    /// The file, in base64.
    pub data: String,
}

// ------------------------------------------------------------- pictures

/// An image an installed theme pack carries, for image cards to show.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct PackArtwork {
    pub asset_id: String,
    #[cfg_attr(test, ts(type = "'pack'"))]
    pub source: &'static str,
    pub pack_id: String,
    pub pack_name: String,
    /// Its file in the pack (`assets/…`).
    pub path: String,
    pub width: u32,
    pub height: u32,
}

/// Where a picture is shown: a dashboard, or a user theme's background.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct PictureUse {
    #[cfg_attr(test, ts(type = "'dashboard' | 'theme'"))]
    pub kind: &'static str,
    pub id: String,
    pub title: String,
}

/// A picture someone uploaded to the picture library.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct UserPicture {
    #[cfg_attr(test, ts(type = "'user'"))]
    pub source: &'static str,
    #[serde(flatten)]
    pub picture: Picture,
    pub used_by: Vec<PictureUse>,
}

/// What removing a picture did.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct PictureDeleteResult {
    /// False when it's still shown somewhere and `force` wasn't set: `used_by` says where.
    pub deleted: bool,
    pub used_by: Vec<PictureUse>,
}

/// A picture from the library or a theme pack.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct AssetPayload {
    pub asset_id: String,
    /// Only ever the type of the image Runewatt encoded.
    #[cfg_attr(test, ts(type = "'image/png' | 'image/jpeg'"))]
    pub content_type: String,
    pub width: u32,
    pub height: u32,
    /// The file, in base64.
    pub data: String,
}

// ------------------------------------------------------------- picture sources

/// Where a slideshow's pictures come from.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct PictureSource {
    pub id: String,
    pub name: String,
    #[cfg_attr(test, ts(type = "'album' | 'folder' | 'url' | 'eink'"))]
    pub kind: &'static str,
    /// "All my pictures" (`library`) and the e-ink frames' photos (`eink`): always there.
    pub builtin: bool,
    pub count: usize,
    /// When its folder was last walked or its address fetched.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub updated: Option<String>,
    /// What went wrong the last time.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub error: Option<String>,
    /// A folder with more pictures than are shown.
    #[serde(skip_serializing_if = "Not::not")]
    #[cfg_attr(test, ts(optional, as = "Option<bool>"))]
    pub truncated: bool,
    /// Its folder (for admins only, like the rest).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub every_minutes: Option<u32>,
}

/// A source's pictures: each loads from `${path}${id}?w=<width>&token=<token>`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct SourceItems {
    pub source: PictureSource,
    pub items: Vec<Item>,
    pub path: String,
    pub token: String,
    /// Unix seconds when the token stops working.
    pub expires: u64,
}

/// What shows a source's pictures: a dashboard, or an e-ink frame (by name).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct SourceUse {
    #[cfg_attr(test, ts(type = "'dashboard' | 'frame'"))]
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub id: Option<String>,
    pub title: String,
}

/// What removing a source did.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(crate) struct SourceRemoveResult {
    /// False when it's still shown somewhere and `force` wasn't set: `used_by` says where.
    pub removed: bool,
    pub used_by: Vec<SourceUse>,
}
