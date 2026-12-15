//! RGB colour type with hex (de)serialization and contrast helpers.

use std::fmt;
use std::str::FromStr;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ColorError {
    #[error("цвет должен быть в формате #rrggbb, получено {0:?}")]
    Invalid(String),
}

impl Color {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub const fn from_u32(rgb: u32) -> Self {
        Self::new((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    }

    pub fn parse(s: &str) -> Result<Self, ColorError> {
        let hex = s.strip_prefix('#').ok_or_else(|| ColorError::Invalid(s.into()))?;
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ColorError::Invalid(s.into()));
        }
        let r = u8::from_str_radix(&hex[0..2], 16).map_err(|_| ColorError::Invalid(s.into()))?;
        let g = u8::from_str_radix(&hex[2..4], 16).map_err(|_| ColorError::Invalid(s.into()))?;
        let b = u8::from_str_radix(&hex[4..6], 16).map_err(|_| ColorError::Invalid(s.into()))?;
        Ok(Self::new(r, g, b))
    }

    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    pub const fn to_u32(self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | self.b as u32
    }

    /// Linear mix in sRGB space; `t = 0.0` yields `self`, `t = 1.0` yields `other`.
    pub fn mix(self, other: Color, t: f32) -> Color {
        let t = t.clamp(0.0, 1.0);
        let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Color::new(m(self.r, other.r), m(self.g, other.g), m(self.b, other.b))
    }

    fn channel_luminance(c: u8) -> f32 {
        let v = c as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }

    pub fn relative_luminance(self) -> f32 {
        0.2126 * Self::channel_luminance(self.r)
            + 0.7152 * Self::channel_luminance(self.g)
            + 0.0722 * Self::channel_luminance(self.b)
    }

    pub fn contrast(self, other: Color) -> f32 {
        let (a, b) = (self.relative_luminance(), other.relative_luminance());
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    }

    pub fn is_dark(self) -> bool {
        self.relative_luminance() < 0.4
    }

    pub fn with_alpha(self, alpha: f32) -> u32 {
        let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
        (self.to_u32() << 8) | a
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl FromStr for Color {
    type Err = ColorError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ColorVisitor;
        impl Visitor<'_> for ColorVisitor {
            type Value = Color;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a #rrggbb colour string")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Color, E> {
                Color::parse(v).map_err(E::custom)
            }
        }
        deserializer.deserialize_str(ColorVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats_hex() {
        let c = Color::parse("#7aA2f7").unwrap();
        assert_eq!(c, Color::new(0x7a, 0xa2, 0xf7));
        assert_eq!(c.to_hex(), "#7aa2f7");
        assert!(Color::parse("7aa2f7").is_err());
        assert!(Color::parse("#xyzxyz").is_err());
    }

    #[test]
    fn contrast_matches_wcag_limits() {
        let black = Color::new(0, 0, 0);
        let white = Color::new(255, 255, 255);
        assert!((black.contrast(white) - 21.0).abs() < 0.01);
        assert!((black.contrast(black) - 1.0).abs() < 0.001);
        let fg = Color::parse("#c0caf5").unwrap();
        let bg = Color::parse("#1a1b26").unwrap();
        assert!(fg.contrast(bg) > 7.0);
    }

    #[test]
    fn serde_roundtrip() {
        let c = Color::parse("#1a1b26").unwrap();
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(json, "\"#1a1b26\"");
        let back: Color = serde_json::from_str(&json).unwrap();
        assert_eq!(c, back);
    }
}
