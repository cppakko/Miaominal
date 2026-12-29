//! Per-desktop settings. No device identifiers or credentials are persisted.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RdpDisplayMode {
    #[default]
    Fit,
    Actual,
    Dynamic,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RdpResolution {
    #[default]
    Auto,
    Hd,
    FullHd,
    Qhd,
    Uhd,
}

impl RdpResolution {
    pub fn dimensions(self) -> Option<(u16, u16)> {
        match self {
            Self::Auto => None,
            Self::Hd => Some((1280, 720)),
            Self::FullHd => Some((1920, 1080)),
            Self::Qhd => Some((2560, 1440)),
            Self::Uhd => Some((3840, 2160)),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RdpAudio {
    #[default]
    Disabled,
    Local,
    Remote,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RdpShortcuts {
    Local,
    #[default]
    Remote,
    Fullscreen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct RdpPreferences {
    pub clipboard: bool,
    pub audio: RdpAudio,
    pub microphone: bool,
    pub camera: bool,
    pub shortcuts: RdpShortcuts,
    pub display: RdpDisplayMode,
    pub resolution: RdpResolution,
    pub fullscreen: bool,
}

impl Default for RdpPreferences {
    fn default() -> Self {
        Self {
            clipboard: true,
            audio: RdpAudio::Disabled,
            microphone: false,
            camera: false,
            shortcuts: RdpShortcuts::Remote,
            display: RdpDisplayMode::Fit,
            resolution: RdpResolution::Auto,
            fullscreen: false,
        }
    }
}

impl RdpPreferences {
    /// Preserve the original .rdp launch defaults for unconfigured hosts.
    pub fn external_defaults() -> Self {
        Self {
            fullscreen: true,
            audio: RdpAudio::Local,
            shortcuts: RdpShortcuts::Fullscreen,
            display: RdpDisplayMode::Dynamic,
            ..Self::default()
        }
    }

    pub fn fixed_size(self) -> Option<(u16, u16)> {
        if self.display == RdpDisplayMode::Dynamic {
            None
        } else {
            self.resolution.dimensions()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::RdpProfile;

    #[test]
    fn legacy_profiles_do_not_share_capture_devices_and_settings_round_trip() {
        let mut profile: RdpProfile = serde_json::from_str(r#"{"domain":"LAB"}"#).unwrap();
        assert_eq!(profile.desktop, None);
        for settings in [
            RdpPreferences::default(),
            RdpPreferences::external_defaults(),
        ] {
            assert!(!settings.microphone && !settings.camera);
        }
        let mut options = RdpPreferences {
            clipboard: false,
            microphone: true,
            camera: true,
            audio: RdpAudio::Remote,
            display: RdpDisplayMode::Actual,
            shortcuts: RdpShortcuts::Local,
            resolution: RdpResolution::Qhd,
            fullscreen: true,
        };
        assert_eq!(options.fixed_size(), Some((2560, 1440)));
        profile.desktop = Some(options);
        let data = serde_json::to_vec(&profile).unwrap();
        assert_eq!(
            serde_json::from_slice::<RdpProfile>(&data).unwrap(),
            profile
        );
        options.display = RdpDisplayMode::Dynamic;
        assert_eq!(options.fixed_size(), None);
    }
}
