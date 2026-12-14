//! Data-driven theme model.
//!
//! Themes are semantic token maps, not hard-coded widget colors. The four
//! built-in themes mirror the product brief and can be overridden by TOML files
//! in `assets/themes`.

use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::DomainError;

/// An 8-bit RGBA color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    /// Opaque RGB color.
    #[must_use]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// RGBA color.
    #[must_use]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Parse `#rgb`, `#rrggbb`, or `#rrggbbaa`.
    pub fn from_hex(input: &str) -> Result<Self, DomainError> {
        let hex = input.trim().trim_start_matches('#');
        let expand = |c: u8| -> u8 { c };
        let parse_pair = |s: &str| -> Result<u8, DomainError> {
            u8::from_str_radix(s, 16)
                .map(expand)
                .map_err(|_| DomainError::InvalidColor(input.to_owned()))
        };
        match hex.len() {
            3 => {
                let r = parse_pair(&hex[0..1].repeat(2))?;
                let g = parse_pair(&hex[1..2].repeat(2))?;
                let b = parse_pair(&hex[2..3].repeat(2))?;
                Ok(Self::rgb(r, g, b))
            }
            6 => Ok(Self::rgb(
                parse_pair(&hex[0..2])?,
                parse_pair(&hex[2..4])?,
                parse_pair(&hex[4..6])?,
            )),
            8 => Ok(Self::rgba(
                parse_pair(&hex[0..2])?,
                parse_pair(&hex[2..4])?,
                parse_pair(&hex[4..6])?,
                parse_pair(&hex[6..8])?,
            )),
            _ => Err(DomainError::InvalidColor(input.to_owned())),
        }
    }

    /// Render as `#rrggbb` or `#rrggbbaa`.
    #[must_use]
    pub fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
        } else {
            format!("#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a)
        }
    }
}

impl FromStr for Color {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_hex(s)
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Color::from_hex(&raw).map_err(serde::de::Error::custom)
    }
}

/// Semantic color tokens shared by the whole application shell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeTokens {
    pub background: Color,
    pub panel: Color,
    pub elevated_panel: Color,
    pub text: Color,
    pub muted_text: Color,
    pub border: Color,
    pub accent: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
    pub selection: Color,
    pub editor_foreground: Color,
    pub editor_background: Color,
    pub terminal_background: Color,
    pub terminal_foreground: Color,
    #[serde(default)]
    pub terminal_palette: Vec<Color>,
    #[serde(default)]
    pub collaborator_colors: Vec<Color>,
}

/// A named theme built from semantic tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Theme {
    pub name: String,
    pub tokens: ThemeTokens,
}

impl Theme {
    /// The default Graphite Violet theme.
    #[must_use]
    pub fn graphite_violet() -> Self {
        Self {
            name: "Graphite Violet".to_owned(),
            tokens: ThemeTokens {
                background: Color::rgb(0x14, 0x12, 0x18),
                panel: Color::rgb(0x1b, 0x18, 0x21),
                elevated_panel: Color::rgb(0x24, 0x20, 0x2b),
                text: Color::rgb(0xe7, 0xe3, 0xef),
                muted_text: Color::rgb(0x9a, 0x92, 0xa8),
                border: Color::rgb(0x35, 0x2f, 0x40),
                accent: Color::rgb(0x9b, 0x7c, 0xf7),
                success: Color::rgb(0x5c, 0xc9, 0x8b),
                warning: Color::rgb(0xe6, 0xb3, 0x4d),
                danger: Color::rgb(0xe8, 0x6a, 0x6a),
                selection: Color::rgba(0x9b, 0x7c, 0xf7, 0x55),
                editor_foreground: Color::rgb(0xe7, 0xe3, 0xef),
                editor_background: Color::rgb(0x14, 0x12, 0x18),
                terminal_background: Color::rgb(0x10, 0x0e, 0x13),
                terminal_foreground: Color::rgb(0xd6, 0xd0, 0xe0),
                terminal_palette: default_palette(),
                collaborator_colors: collaborator_palette(),
            },
        }
    }

    /// Arctic Light theme.
    #[must_use]
    pub fn arctic_light() -> Self {
        Self {
            name: "Arctic Light".to_owned(),
            tokens: ThemeTokens {
                background: Color::rgb(0xf7, 0xf9, 0xfc),
                panel: Color::rgb(0xee, 0xf2, 0xf8),
                elevated_panel: Color::rgb(0xe2, 0xe8, 0xf2),
                text: Color::rgb(0x1c, 0x25, 0x33),
                muted_text: Color::rgb(0x5b, 0x68, 0x7d),
                border: Color::rgb(0xcd, 0xd6, 0xe4),
                accent: Color::rgb(0x2f, 0x6f, 0xed),
                success: Color::rgb(0x1f, 0x9d, 0x62),
                warning: Color::rgb(0xb4, 0x7e, 0x18),
                danger: Color::rgb(0xcf, 0x3a, 0x3a),
                selection: Color::rgba(0x2f, 0x6f, 0xed, 0x40),
                editor_foreground: Color::rgb(0x1c, 0x25, 0x33),
                editor_background: Color::rgb(0xff, 0xff, 0xff),
                terminal_background: Color::rgb(0x1c, 0x25, 0x33),
                terminal_foreground: Color::rgb(0xf7, 0xf9, 0xfc),
                terminal_palette: default_palette(),
                collaborator_colors: collaborator_palette(),
            },
        }
    }

    /// Midnight Blue theme.
    #[must_use]
    pub fn midnight_blue() -> Self {
        Self {
            name: "Midnight Blue".to_owned(),
            tokens: ThemeTokens {
                background: Color::rgb(0x0c, 0x14, 0x24),
                panel: Color::rgb(0x11, 0x1c, 0x30),
                elevated_panel: Color::rgb(0x18, 0x26, 0x3e),
                text: Color::rgb(0xdf, 0xe8, 0xf6),
                muted_text: Color::rgb(0x8a, 0x9c, 0xb8),
                border: Color::rgb(0x27, 0x39, 0x56),
                accent: Color::rgb(0x4d, 0x9c, 0xff),
                success: Color::rgb(0x4b, 0xce, 0x9a),
                warning: Color::rgb(0xf0, 0xbf, 0x5a),
                danger: Color::rgb(0xf0, 0x6b, 0x7a),
                selection: Color::rgba(0x4d, 0x9c, 0xff, 0x55),
                editor_foreground: Color::rgb(0xdf, 0xe8, 0xf6),
                editor_background: Color::rgb(0x0c, 0x14, 0x24),
                terminal_background: Color::rgb(0x09, 0x10, 0x1c),
                terminal_foreground: Color::rgb(0xdf, 0xe8, 0xf6),
                terminal_palette: default_palette(),
                collaborator_colors: collaborator_palette(),
            },
        }
    }

    /// Forest Terminal theme.
    #[must_use]
    pub fn forest_terminal() -> Self {
        Self {
            name: "Forest Terminal".to_owned(),
            tokens: ThemeTokens {
                background: Color::rgb(0x0e, 0x16, 0x11),
                panel: Color::rgb(0x13, 0x1e, 0x17),
                elevated_panel: Color::rgb(0x1b, 0x2a, 0x20),
                text: Color::rgb(0xd7, 0xea, 0xdc),
                muted_text: Color::rgb(0x8a, 0xa8, 0x95),
                border: Color::rgb(0x2b, 0x40, 0x33),
                accent: Color::rgb(0x6c, 0xd8, 0x8f),
                success: Color::rgb(0x6c, 0xd8, 0x8f),
                warning: Color::rgb(0xd8, 0xc8, 0x6c),
                danger: Color::rgb(0xd8, 0x6c, 0x6c),
                selection: Color::rgba(0x6c, 0xd8, 0x8f, 0x50),
                editor_foreground: Color::rgb(0xd7, 0xea, 0xdc),
                editor_background: Color::rgb(0x0e, 0x16, 0x11),
                terminal_background: Color::rgb(0x0a, 0x10, 0x0c),
                terminal_foreground: Color::rgb(0xd7, 0xea, 0xdc),
                terminal_palette: default_palette(),
                collaborator_colors: collaborator_palette(),
            },
        }
    }

    /// The four built-in themes in default order.
    #[must_use]
    pub fn builtins() -> Vec<Self> {
        vec![
            Self::graphite_violet(),
            Self::arctic_light(),
            Self::midnight_blue(),
            Self::forest_terminal(),
        ]
    }

    /// Look up a built-in theme by name (case insensitive).
    #[must_use]
    pub fn builtin(name: &str) -> Option<Self> {
        Self::builtins()
            .into_iter()
            .find(|theme| theme.name.eq_ignore_ascii_case(name))
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::graphite_violet()
    }
}

fn default_palette() -> Vec<Color> {
    vec![
        Color::rgb(0x1a, 0x1a, 0x1a),
        Color::rgb(0xcc, 0x55, 0x55),
        Color::rgb(0x55, 0xcc, 0x88),
        Color::rgb(0xcc, 0xbb, 0x55),
        Color::rgb(0x55, 0x88, 0xcc),
        Color::rgb(0xcc, 0x55, 0xcc),
        Color::rgb(0x55, 0xcc, 0xcc),
        Color::rgb(0xcc, 0xcc, 0xcc),
        Color::rgb(0x66, 0x66, 0x66),
        Color::rgb(0xff, 0x77, 0x77),
        Color::rgb(0x77, 0xff, 0xaa),
        Color::rgb(0xff, 0xdd, 0x77),
        Color::rgb(0x77, 0xaa, 0xff),
        Color::rgb(0xff, 0x77, 0xff),
        Color::rgb(0x77, 0xff, 0xff),
        Color::rgb(0xff, 0xff, 0xff),
    ]
}

fn collaborator_palette() -> Vec<Color> {
    vec![
        Color::rgb(0x9b, 0x7c, 0xf7),
        Color::rgb(0x4d, 0x9c, 0xff),
        Color::rgb(0x6c, 0xd8, 0x8f),
        Color::rgb(0xf0, 0xbf, 0x5a),
        Color::rgb(0xf0, 0x6b, 0x7a),
        Color::rgb(0x6c, 0xd8, 0xd8),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_variants() {
        assert_eq!(Color::from_hex("#fff").unwrap(), Color::rgb(255, 255, 255));
        assert_eq!(
            Color::from_hex("9b7cf7").unwrap(),
            Color::rgb(0x9b, 0x7c, 0xf7)
        );
        assert_eq!(
            Color::from_hex("#9b7cf780").unwrap(),
            Color::rgba(0x9b, 0x7c, 0xf7, 0x80)
        );
        assert!(Color::from_hex("#xyz").is_err());
    }

    #[test]
    fn roundtrips_hex() {
        let color = Color::rgba(1, 2, 3, 4);
        assert_eq!(Color::from_hex(&color.to_hex()).unwrap(), color);
    }

    #[test]
    fn has_four_builtin_themes() {
        let themes = Theme::builtins();
        assert_eq!(themes.len(), 4);
        assert!(Theme::builtin("graphite violet").is_some());
        assert!(Theme::builtin("does not exist").is_none());
    }
}
