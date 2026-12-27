use std::sync::Arc;

use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager};

use crate::helpers::power;
use crate::helpers::saver::{self, Tier};
use crate::managers::audio::AudioRecordingManager;
use crate::settings::{self, PowerSaving};

/// The power source as the settings page shows it.
#[derive(Serialize, Type, Debug, Clone, PartialEq, Eq)]
pub struct PowerStatus {
    /// A battery is present (a laptop), plugged in or not.
    pub has_battery: bool,
    pub on_battery: bool,
    pub battery_percent: Option<u8>,
    pub os_saver: bool,
    /// How much the next dictation would save, with the setting applied.
    pub tier: SaverLevel,
}

/// [`Tier`] as sent to the frontend.
#[derive(Serialize, Type, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SaverLevel {
    Full,
    Battery,
    Low,
}

impl From<Tier> for SaverLevel {
    fn from(tier: Tier) -> Self {
        match tier {
            Tier::Full => Self::Full,
            Tier::Battery => Self::Battery,
            Tier::Low => Self::Low,
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn change_power_saving_setting(app: AppHandle, mode: PowerSaving) -> Result<(), String> {
    settings::update_settings(&app, |settings| settings.power_saving = mode);
    app.state::<Arc<AudioRecordingManager>>()
        .power_saving_changed();
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn get_power_state(app: AppHandle) -> PowerStatus {
    let state = power::state();
    let setting = settings::get_settings(&app).power_saving;
    PowerStatus {
        has_battery: state.has_battery(),
        on_battery: state.on_battery,
        battery_percent: state.battery_percent,
        os_saver: state.os_saver,
        tier: saver::saver_tier(setting, &state).into(),
    }
}
