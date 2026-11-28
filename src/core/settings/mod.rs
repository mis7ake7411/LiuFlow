use std::{error::Error, fmt};

use serde_json::{Map, Number, Value};

use super::engine::{Mode, OutputScript};

const SETTINGS_VERSION: u64 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModeSwitchKey {
    ShiftTap,
    CtrlSpace,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Settings {
    pub startup_mode: Mode,
    pub output_script: OutputScript,
    pub mixed_input: bool,
    pub compatibility_input: bool,
    pub mode_switch: ModeSwitchKey,
    pub candidate_width: i32,
    pub candidate_zoom_steps: i32,
    pub show_short_code: bool,
    pub show_pronunciation: bool,
    pub allow_width_switch: bool,
    pub candidate_opacity_percent: i32,
    pub typing_sound_enabled: bool,
    pub typing_sound_volume_percent: i32,
    pub excluded_process_patterns: Vec<String>,
    pub excluded_window_title_patterns: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            startup_mode: Mode::Chinese,
            output_script: OutputScript::Traditional,
            mixed_input: false,
            compatibility_input: false,
            mode_switch: ModeSwitchKey::ShiftTap,
            candidate_width: 380,
            candidate_zoom_steps: 10,
            show_short_code: true,
            show_pronunciation: false,
            allow_width_switch: true,
            candidate_opacity_percent: 100,
            typing_sound_enabled: false,
            typing_sound_volume_percent: 30,
            excluded_process_patterns: Vec::new(),
            excluded_window_title_patterns: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SettingsError {
    field: String,
    reason: String,
}

impl SettingsError {
    fn new(field: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            reason: reason.into(),
        }
    }

    pub fn field(&self) -> &str {
        &self.field
    }

    pub fn reason(&self) -> &str {
        &self.reason
    }
}

impl fmt::Display for SettingsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "invalid setting '{}': {}",
            self.field, self.reason
        )
    }
}

impl Error for SettingsError {}

impl Settings {
    pub fn from_json_str(json: &str) -> Result<Self, SettingsError> {
        let value: Value = serde_json::from_str(json)
            .map_err(|error| SettingsError::new("json", format!("invalid JSON: {error}")))?;
        let object = value
            .as_object()
            .ok_or_else(|| SettingsError::new("settings", "must be a JSON object"))?;

        reject_unknown_fields(object)?;
        let version = object
            .get("version")
            .ok_or_else(|| SettingsError::new("version", "is required"))?;
        let version_number = version
            .as_number()
            .filter(|number| is_integer(number))
            .and_then(Number::as_u64)
            .ok_or_else(|| SettingsError::new("version", "must be a nonnegative integer"))?;
        if version_number != SETTINGS_VERSION {
            return Err(SettingsError::new(
                "version",
                format!("unsupported version {version_number}; expected {SETTINGS_VERSION}"),
            ));
        }

        let defaults = Self::default();
        let settings = Self {
            startup_mode: parse_startup_mode(object, defaults.startup_mode)?,
            output_script: parse_output_script(object, defaults.output_script)?,
            mixed_input: optional_bool(object, "mixed_input", defaults.mixed_input)?,
            compatibility_input: optional_bool(
                object,
                "compatibility_input",
                defaults.compatibility_input,
            )?,
            mode_switch: parse_mode_switch(object, defaults.mode_switch)?,
            candidate_width: optional_i32(object, "candidate_width", defaults.candidate_width)?,
            candidate_zoom_steps: optional_i32(
                object,
                "candidate_zoom_steps",
                defaults.candidate_zoom_steps,
            )?,
            show_short_code: optional_bool(object, "show_short_code", defaults.show_short_code)?,
            show_pronunciation: optional_bool(
                object,
                "show_pronunciation",
                defaults.show_pronunciation,
            )?,
            allow_width_switch: optional_bool(
                object,
                "allow_width_switch",
                defaults.allow_width_switch,
            )?,
            candidate_opacity_percent: optional_i32(
                object,
                "candidate_opacity_percent",
                defaults.candidate_opacity_percent,
            )?,
            typing_sound_enabled: optional_bool(
                object,
                "typing_sound_enabled",
                defaults.typing_sound_enabled,
            )?,
            typing_sound_volume_percent: optional_i32(
                object,
                "typing_sound_volume_percent",
                defaults.typing_sound_volume_percent,
            )?,
            excluded_process_patterns: optional_string_array(object, "excluded_process_patterns")?,
            excluded_window_title_patterns: optional_string_array(
                object,
                "excluded_window_title_patterns",
            )?,
        };
        settings.validate()?;
        Ok(settings)
    }

    pub fn validate(&self) -> Result<(), SettingsError> {
        if !matches!(self.candidate_width, 320 | 380 | 500) {
            return Err(SettingsError::new(
                "candidate_width",
                "must be 320, 380, or 500",
            ));
        }
        if !(3..=30).contains(&self.candidate_zoom_steps) {
            return Err(SettingsError::new(
                "candidate_zoom_steps",
                "must be between 3 and 30, inclusive",
            ));
        }
        if !(0..=100).contains(&self.candidate_opacity_percent)
            || self.candidate_opacity_percent % 10 != 0
        {
            return Err(SettingsError::new(
                "candidate_opacity_percent",
                "must be between 0 and 100 and a multiple of 10",
            ));
        }
        if !(0..=100).contains(&self.typing_sound_volume_percent)
            || self.typing_sound_volume_percent % 10 != 0
        {
            return Err(SettingsError::new(
                "typing_sound_volume_percent",
                "must be between 0 and 100 and a multiple of 10",
            ));
        }
        Ok(())
    }

    pub fn to_json_string(&self) -> Result<String, SettingsError> {
        self.validate()?;

        let startup_mode = match self.startup_mode {
            Mode::Chinese => "chinese",
            Mode::English => "english",
        };
        let output_script = match self.output_script {
            OutputScript::Traditional => "traditional",
            OutputScript::Simplified => "simplified",
        };
        let mode_switch = match self.mode_switch {
            ModeSwitchKey::ShiftTap => "shift",
            ModeSwitchKey::CtrlSpace => "ctrl_space",
        };
        let excluded_process_patterns = serde_json::to_string(&self.excluded_process_patterns)
            .map_err(|error| {
                SettingsError::new(
                    "excluded_process_patterns",
                    format!("could not serialize string array: {error}"),
                )
            })?;
        let excluded_window_title_patterns =
            serde_json::to_string(&self.excluded_window_title_patterns).map_err(|error| {
                SettingsError::new(
                    "excluded_window_title_patterns",
                    format!("could not serialize string array: {error}"),
                )
            })?;

        Ok(format!(
            "{{\n  \"version\": {SETTINGS_VERSION},\n  \"startup_mode\": \"{startup_mode}\",\n  \"output_script\": \"{output_script}\",\n  \"mixed_input\": {},\n  \"compatibility_input\": {},\n  \"mode_switch\": \"{mode_switch}\",\n  \"candidate_width\": {},\n  \"candidate_zoom_steps\": {},\n  \"show_short_code\": {},\n  \"show_pronunciation\": {},\n  \"allow_width_switch\": {},\n  \"candidate_opacity_percent\": {},\n  \"typing_sound_enabled\": {},\n  \"typing_sound_volume_percent\": {},\n  \"excluded_process_patterns\": {excluded_process_patterns},\n  \"excluded_window_title_patterns\": {excluded_window_title_patterns}\n}}",
            self.mixed_input,
            self.compatibility_input,
            self.candidate_width,
            self.candidate_zoom_steps,
            self.show_short_code,
            self.show_pronunciation,
            self.allow_width_switch,
            self.candidate_opacity_percent,
            self.typing_sound_enabled,
            self.typing_sound_volume_percent,
        ))
    }
}

fn reject_unknown_fields(object: &Map<String, Value>) -> Result<(), SettingsError> {
    const KNOWN_FIELDS: [&str; 16] = [
        "version",
        "startup_mode",
        "output_script",
        "mixed_input",
        "compatibility_input",
        "mode_switch",
        "candidate_width",
        "candidate_zoom_steps",
        "show_short_code",
        "show_pronunciation",
        "allow_width_switch",
        "candidate_opacity_percent",
        "typing_sound_enabled",
        "typing_sound_volume_percent",
        "excluded_process_patterns",
        "excluded_window_title_patterns",
    ];

    if let Some(field) = object
        .keys()
        .find(|field| !KNOWN_FIELDS.contains(&field.as_str()))
    {
        return Err(SettingsError::new(field, "unknown field"));
    }
    Ok(())
}

fn optional_string_array(
    object: &Map<String, Value>,
    field: &'static str,
) -> Result<Vec<String>, SettingsError> {
    let Some(value) = object.get(field) else {
        return Ok(Vec::new());
    };
    let values = value
        .as_array()
        .ok_or_else(|| SettingsError::new(field, "must be an array of strings"))?;
    values
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| SettingsError::new(field, "must be an array of strings"))
        })
        .collect()
}

fn parse_startup_mode(object: &Map<String, Value>, default: Mode) -> Result<Mode, SettingsError> {
    let Some(value) = object.get("startup_mode") else {
        return Ok(default);
    };
    match value.as_str() {
        Some("chinese") => Ok(Mode::Chinese),
        Some("english") => Ok(Mode::English),
        Some(_) => Err(SettingsError::new(
            "startup_mode",
            "must be 'chinese' or 'english'",
        )),
        None => Err(SettingsError::new("startup_mode", "must be a string")),
    }
}

fn parse_output_script(
    object: &Map<String, Value>,
    default: OutputScript,
) -> Result<OutputScript, SettingsError> {
    let Some(value) = object.get("output_script") else {
        return Ok(default);
    };
    match value.as_str() {
        Some("traditional") => Ok(OutputScript::Traditional),
        Some("simplified") => Ok(OutputScript::Simplified),
        Some(_) => Err(SettingsError::new(
            "output_script",
            "must be 'traditional' or 'simplified'",
        )),
        None => Err(SettingsError::new("output_script", "must be a string")),
    }
}

fn parse_mode_switch(
    object: &Map<String, Value>,
    default: ModeSwitchKey,
) -> Result<ModeSwitchKey, SettingsError> {
    let Some(value) = object.get("mode_switch") else {
        return Ok(default);
    };
    match value.as_str() {
        Some("shift") => Ok(ModeSwitchKey::ShiftTap),
        Some("ctrl_space") => Ok(ModeSwitchKey::CtrlSpace),
        Some(_) => Err(SettingsError::new(
            "mode_switch",
            "must be 'shift' or 'ctrl_space'",
        )),
        None => Err(SettingsError::new("mode_switch", "must be a string")),
    }
}

fn optional_bool(
    object: &Map<String, Value>,
    field: &'static str,
    default: bool,
) -> Result<bool, SettingsError> {
    object
        .get(field)
        .map(|value| {
            value
                .as_bool()
                .ok_or_else(|| SettingsError::new(field, "must be a boolean"))
        })
        .unwrap_or(Ok(default))
}

fn optional_i32(
    object: &Map<String, Value>,
    field: &'static str,
    default: i32,
) -> Result<i32, SettingsError> {
    let Some(value) = object.get(field) else {
        return Ok(default);
    };
    let number = value
        .as_number()
        .filter(|number| is_integer(number))
        .ok_or_else(|| SettingsError::new(field, "must be an integer"))?;
    let value = number
        .as_i64()
        .or_else(|| {
            number
                .as_u64()
                .and_then(|number| i64::try_from(number).ok())
        })
        .and_then(|number| i32::try_from(number).ok())
        .ok_or_else(|| SettingsError::new(field, "must fit in a 32-bit integer"))?;
    Ok(value)
}

fn is_integer(number: &Number) -> bool {
    number.is_i64() || number.is_u64()
}
