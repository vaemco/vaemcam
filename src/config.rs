use crate::transform::{DenoiseLevel, ImageGrade, Rotation, VideoTransform};
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct LookPreset {
    pub name: String,
    pub grade: ImageGrade,
    pub mirror_h: bool,
    pub flip_v: bool,
    pub denoise: DenoiseLevel,
}

pub fn default_presets() -> Vec<LookPreset> {
    vec![
        LookPreset {
            name: "Natural".into(),
            grade: ImageGrade::default(),
            mirror_h: false,
            flip_v: false,
            denoise: DenoiseLevel::Off,
        },
        LookPreset {
            name: "Discord".into(),
            grade: ImageGrade {
                brightness: 0.06,
                contrast: 1.04,
                saturation: 1.02,
                warmth: 0.0,
                gamma: 1.18,
            },
            mirror_h: false,
            flip_v: false,
            denoise: DenoiseLevel::Off,
        },
        LookPreset {
            name: "Bright Studio".into(),
            grade: ImageGrade {
                brightness: 0.10,
                contrast: 1.08,
                saturation: 1.05,
                warmth: 0.04,
                gamma: 1.22,
            },
            mirror_h: false,
            flip_v: false,
            denoise: DenoiseLevel::Off,
        },
    ]
}

#[derive(Clone, Debug, PartialEq)]
pub struct AppConfig {
    pub transform: VideoTransform,
    pub orientation_locked: bool,
    pub grade: ImageGrade,
    pub denoise: DenoiseLevel,
    pub auto_reconnect: bool,
    pub low_power: bool,
    pub start_in_tray: bool,
    pub close_to_tray: bool,
    pub presets: Vec<LookPreset>,
    pub active_preset: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            transform: VideoTransform::default(),
            orientation_locked: true,
            grade: ImageGrade::default(),
            denoise: DenoiseLevel::Off,
            auto_reconnect: true,
            low_power: false,
            start_in_tray: true,
            close_to_tray: true,
            presets: default_presets(),
            active_preset: None,
        }
    }
}

impl AppConfig {
    pub fn save_preset(
        &mut self,
        name: &str,
        grade: ImageGrade,
        mirror_h: bool,
        flip_v: bool,
        denoise: DenoiseLevel,
    ) {
        if let Some(existing) = self.presets.iter_mut().find(|p| p.name == name) {
            existing.grade = grade;
            existing.mirror_h = mirror_h;
            existing.flip_v = flip_v;
            existing.denoise = denoise;
        } else {
            self.presets.push(LookPreset {
                name: name.to_owned(),
                grade,
                mirror_h,
                flip_v,
                denoise,
            });
        }
        self.active_preset = Some(name.to_owned());
    }
}

fn config_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join("vaemCam").join("settings.json"))
}

fn parse_rotation(value: &Value, default: Rotation) -> Rotation {
    match value.as_u64() {
        Some(0) => Rotation::Deg0,
        Some(90) => Rotation::Deg90,
        Some(180) => Rotation::Deg180,
        Some(270) => Rotation::Deg270,
        _ => default,
    }
}

fn parse_f32(value: &Value, default: f32, min: f32, max: f32) -> f32 {
    value
        .as_f64()
        .filter(|v| v.is_finite())
        .map_or(default, |v| (v as f32).clamp(min, max))
}

fn grade_to_json(grade: ImageGrade) -> Value {
    json!({
        "brightness": grade.brightness,
        "contrast": grade.contrast,
        "saturation": grade.saturation,
        "warmth": grade.warmth,
        "gamma": grade.gamma,
    })
}

fn parse_grade(grade_val: &Value, default: ImageGrade) -> ImageGrade {
    ImageGrade {
        brightness: parse_f32(&grade_val["brightness"], default.brightness, -0.5, 0.5),
        contrast: parse_f32(&grade_val["contrast"], default.contrast, 0.5, 1.8),
        saturation: parse_f32(&grade_val["saturation"], default.saturation, 0.0, 2.0),
        warmth: parse_f32(&grade_val["warmth"], default.warmth, -0.5, 0.5),
        gamma: parse_f32(&grade_val["gamma"], default.gamma, 0.6, 1.6),
    }
}

pub fn to_json(config: &AppConfig) -> Value {
    let presets: Vec<Value> = config
        .presets
        .iter()
        .map(|p| {
            json!({
                "name": p.name,
                "grade": grade_to_json(p.grade),
                "mirror_h": p.mirror_h,
                "flip_v": p.flip_v,
                "denoise": p.denoise.as_str(),
            })
        })
        .collect();
    json!({
        "version": 1,
        "transform": {
            "rotation": config.transform.rotation.degrees(),
            "mirror_h": config.transform.mirror_h,
            "flip_v": config.transform.flip_v,
        },
        "orientation_locked": config.orientation_locked,
        "grade": grade_to_json(config.grade),
        "denoise": config.denoise.as_str(),
        "auto_reconnect": config.auto_reconnect,
        "low_power": config.low_power,
        "start_in_tray": config.start_in_tray,
        "close_to_tray": config.close_to_tray,
        "presets": presets,
        "active_preset": config.active_preset,
    })
}

pub fn from_json(value: &Value) -> AppConfig {
    let defaults = AppConfig::default();
    if !value.is_object() {
        return defaults;
    }

    let transform_val = &value["transform"];
    let transform = VideoTransform {
        rotation: parse_rotation(&transform_val["rotation"], defaults.transform.rotation),
        mirror_h: transform_val["mirror_h"]
            .as_bool()
            .unwrap_or(defaults.transform.mirror_h),
        flip_v: transform_val["flip_v"]
            .as_bool()
            .unwrap_or(defaults.transform.flip_v),
    };

    let grade = parse_grade(&value["grade"], defaults.grade);

    let denoise = value["denoise"]
        .as_str()
        .map_or(defaults.denoise, DenoiseLevel::from_str_name);

    let parsed_presets: Vec<LookPreset> = value["presets"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let name = item["name"].as_str()?.trim();
                    if name.is_empty() {
                        return None;
                    }
                    Some(LookPreset {
                        name: name.to_owned(),
                        grade: parse_grade(&item["grade"], ImageGrade::default()),
                        mirror_h: item["mirror_h"].as_bool().unwrap_or(false),
                        flip_v: item["flip_v"].as_bool().unwrap_or(false),
                        denoise: item["denoise"]
                            .as_str()
                            .map_or(DenoiseLevel::Off, DenoiseLevel::from_str_name),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let presets = if parsed_presets.is_empty() {
        defaults.presets
    } else {
        parsed_presets
    };
    let active_preset = value["active_preset"]
        .as_str()
        .filter(|name| presets.iter().any(|p| p.name == *name))
        .map(str::to_owned);

    AppConfig {
        transform,
        orientation_locked: value["orientation_locked"]
            .as_bool()
            .unwrap_or(defaults.orientation_locked),
        grade,
        denoise,
        auto_reconnect: value["auto_reconnect"]
            .as_bool()
            .unwrap_or(defaults.auto_reconnect),
        low_power: value["low_power"].as_bool().unwrap_or(defaults.low_power),
        start_in_tray: value["start_in_tray"]
            .as_bool()
            .unwrap_or(defaults.start_in_tray),
        close_to_tray: value["close_to_tray"]
            .as_bool()
            .unwrap_or(defaults.close_to_tray),
        presets,
        active_preset,
    }
}

pub fn load() -> AppConfig {
    let Some(path) = config_path() else {
        return AppConfig::default();
    };
    let Ok(contents) = std::fs::read_to_string(path) else {
        return AppConfig::default();
    };
    let Ok(value) = serde_json::from_str::<Value>(&contents) else {
        return AppConfig::default();
    };
    from_json(&value)
}

pub fn save(config: &AppConfig) {
    let Some(path) = config_path() else {
        return;
    };
    let Some(parent) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let Ok(serialized) = serde_json::to_string_pretty(&to_json(config)) else {
        return;
    };
    let tmp = path.with_file_name("settings.json.tmp");
    if std::fs::write(&tmp, serialized).is_err() {
        return;
    }
    if std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_expected() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.transform.rotation, Rotation::Deg180);
        assert!(!cfg.transform.mirror_h);
        assert!(!cfg.transform.flip_v);
        assert!(cfg.orientation_locked);
        assert_eq!(cfg.grade, ImageGrade::default());
        assert_eq!(cfg.denoise, DenoiseLevel::Off);
        assert!(cfg.auto_reconnect);
        assert!(!cfg.low_power);
        assert!(cfg.start_in_tray);
        assert!(cfg.close_to_tray);
    }

    #[test]
    fn round_trip_preserves_all_fields() {
        let cfg = AppConfig {
            transform: VideoTransform {
                rotation: Rotation::Deg270,
                mirror_h: true,
                flip_v: true,
            },
            orientation_locked: false,
            grade: ImageGrade {
                brightness: 0.15,
                contrast: 1.25,
                saturation: 0.85,
                warmth: -0.2,
                gamma: 1.1,
            },
            denoise: DenoiseLevel::Medium,
            auto_reconnect: false,
            low_power: true,
            start_in_tray: false,
            close_to_tray: false,
            presets: default_presets(),
            active_preset: Some("Discord".into()),
        };
        let encoded = to_json(&cfg);
        let decoded = from_json(&encoded);
        assert_eq!(decoded, cfg);
    }

    #[test]
    fn presets_seed_on_legacy_json_save_and_clamp() {
        let legacy = json!({
            "version": 1,
            "transform": { "rotation": 180, "mirror_h": true, "flip_v": false }
        });
        let mut parsed = from_json(&legacy);
        assert_eq!(parsed.presets.len(), 3);
        assert_eq!(parsed.presets[1].name, "Discord");
        assert_eq!(parsed.active_preset, None);

        let custom_grade = ImageGrade {
            brightness: 0.12,
            contrast: 1.05,
            saturation: 0.98,
            warmth: -0.05,
            gamma: 1.25,
        };
        parsed.save_preset("Discord", custom_grade, true, false, DenoiseLevel::Low);
        let round_tripped = from_json(&to_json(&parsed));
        assert_eq!(round_tripped.active_preset.as_deref(), Some("Discord"));
        let discord = round_tripped
            .presets
            .iter()
            .find(|p| p.name == "Discord")
            .unwrap();
        assert_eq!(discord.grade, custom_grade);
        assert!(discord.mirror_h);
        assert!(!discord.flip_v);
        assert_eq!(discord.denoise, DenoiseLevel::Low);

        let bad_presets = json!({
            "presets": [
                { "name": "   ", "grade": {} },
                { "name": "Custom", "grade": { "brightness": 5.0, "gamma": 0.1 }, "denoise": "bad" }
            ],
            "active_preset": "Missing"
        });
        let cleaned = from_json(&bad_presets);
        assert_eq!(cleaned.presets.len(), 1);
        assert_eq!(cleaned.presets[0].name, "Custom");
        assert_eq!(cleaned.presets[0].grade.brightness, 0.5);
        assert_eq!(cleaned.presets[0].grade.gamma, 0.6);
        assert_eq!(cleaned.presets[0].denoise, DenoiseLevel::Off);
        assert_eq!(cleaned.active_preset, None);
    }

    #[test]
    fn partial_and_invalid_json_falls_back_and_clamps() {
        let defaults = AppConfig::default();
        assert_eq!(from_json(&Value::Null), defaults);
        assert_eq!(from_json(&json!([])), defaults);
        assert_eq!(from_json(&json!({})), defaults);

        let partial = json!({
            "transform": {
                "rotation": 45,
                "mirror_h": "yes",
                "flip_v": true
            },
            "grade": {
                "brightness": 9.0,
                "contrast": -1.0,
                "saturation": 5.0,
                "warmth": -2.0,
                "gamma": 0.1
            },
            "denoise": "unknown",
            "low_power": true,
            "start_in_tray": "invalid"
        });
        let parsed = from_json(&partial);
        assert_eq!(parsed.transform.rotation, Rotation::Deg180);
        assert!(!parsed.transform.mirror_h);
        assert!(parsed.transform.flip_v);
        assert!(parsed.orientation_locked);
        assert_eq!(parsed.grade.brightness, 0.5);
        assert_eq!(parsed.grade.contrast, 0.5);
        assert_eq!(parsed.grade.saturation, 2.0);
        assert_eq!(parsed.grade.warmth, -0.5);
        assert_eq!(parsed.grade.gamma, 0.6);
        assert_eq!(parsed.denoise, DenoiseLevel::Off);
        assert!(parsed.auto_reconnect);
        assert!(parsed.low_power);
        assert!(parsed.start_in_tray);
        assert!(parsed.close_to_tray);
    }
}
