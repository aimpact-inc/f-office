//! Typed open options parsed once at the WebAssembly border from JavaScript JSON.

use f_office::{Limits, Options};
use serde::Deserialize;

use crate::document::{Error, options_with_markup};

/// Resource limit preset accepted by JavaScript open options (`"default"` or `"mobile"`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LimitProfile {
    /// Standard document resource limits ([`Limits::default`]).
    #[default]
    Default,
    /// Constrained mobile/browser limits ([`Limits::mobile`]).
    Mobile,
}

/// Typed options parsed once at the WebAssembly border from a JSON `OpenOptions` payload.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenOptions {
    /// Target ID (from `Target::all`). Defaults to the crate's default target when omitted.
    #[serde(default)]
    pub target: Option<String>,
    /// Local clock timestamp (`YYYY-MM-DDTHH:MM:SSZ`) for `DATE` and `TIME` fields.
    #[serde(default)]
    pub now: Option<String>,
    /// Resource limits preset (`"default"` or `"mobile"`).
    #[serde(default)]
    pub limits: Option<LimitProfile>,
    /// Markup display mode (`"no-markup"`, `"simple-markup"`, `"all-markup"`, or `"original"`).
    #[serde(default)]
    pub markup_mode: Option<String>,
    /// Additional font families treated as installed on the Word target for one document.
    #[serde(default)]
    pub installed_fonts: Option<Vec<String>>,
}

impl OpenOptions {
    /// Parses optional JSON into [`OpenOptions`], returning defaults when `options_json` is `None`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Options`] when `options_json` is malformed JSON or contains unknown fields
    /// or invalid field values.
    pub fn from_json(options_json: Option<&str>) -> Result<Self, Error> {
        let Some(json) = options_json else {
            return Ok(Self::default());
        };
        serde_json::from_str(json).map_err(|error| Error::Options(error.to_string()))
    }

    /// Converts these border options into validated engine [`Options`].
    ///
    /// # Errors
    ///
    /// Returns an error when `target`, `now`, or `markup_mode` is invalid.
    pub fn into_options(self) -> Result<Options, Error> {
        let mut options = options_with_markup(
            self.target.as_deref(),
            self.now.as_deref(),
            self.markup_mode.as_deref(),
        )?;
        if self.limits == Some(LimitProfile::Mobile) {
            options.limits = Limits::mobile();
        }
        if let Some(families) = self.installed_fonts {
            for family in families {
                let trimmed = family.trim();
                if !trimmed.is_empty() {
                    options
                        .configuration
                        .fonts
                        .installed
                        .insert(trimmed.to_owned(), true);
                }
            }
        }
        Ok(options)
    }
}

/// Parses optional JSON `OpenOptions` at the WebAssembly border into engine [`Options`].
///
/// # Errors
///
/// Returns an error when `options_json` cannot be parsed or any option value is invalid.
pub fn options_from_json(options_json: Option<&str>) -> Result<Options, Error> {
    OpenOptions::from_json(options_json)?.into_options()
}

#[cfg(test)]
mod tests;
