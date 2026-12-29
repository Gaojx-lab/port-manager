use std::fs;
use std::path::PathBuf;

use crate::config::{AppResult, default_data_dir};
use crate::model::UiSettings;
use crate::store_util::write_json_atomic;

pub fn ui_settings_path() -> PathBuf {
    default_data_dir().join("rust_ui_settings.json")
}

pub fn load_ui_settings() -> UiSettings {
    let path = ui_settings_path();
    fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice::<UiSettings>(&b).ok())
        .unwrap_or_default()
}

pub fn save_ui_settings(settings: &UiSettings) -> AppResult<()> {
    write_json_atomic(&ui_settings_path(), settings)
}
