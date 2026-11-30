//! Packaged appearance data shared with Corral Pi. No filesystem or NSH calls at runtime.

use std::{collections::BTreeMap, sync::OnceLock};

use serde::Deserialize;

const SOURCE: &str = include_str!("../../../../packages/corral-pi/assets/themes/catalog.json");
static CATALOG: OnceLock<Result<Catalog, serde_json::Error>> = OnceLock::new();

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    Light,
    #[default]
    Dark,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Contrast {
    Normal,
    High,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum TerminalColors {
    Catalog,
    TerminalDefault,
}

#[derive(Debug, Deserialize)]
pub struct Preset {
    pub family: String,
    pub label: String,
    pub appearance: Appearance,
    pub contrast: Contrast,
    pub roles: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct DefaultIds {
    light: String,
    dark: String,
}

#[derive(Debug, Deserialize)]
pub struct Catalog {
    pub version: u32,
    defaults: DefaultIds,
    legacy_ids: BTreeMap<String, String>,
    terminal_colors: BTreeMap<String, TerminalColors>,
    pub presets: BTreeMap<String, Preset>,
}

impl Catalog {
    /// For a fixed preset: a known ID or legacy alias wins, even on a different system appearance.
    pub fn resolve(&self, id: Option<&str>, appearance: Appearance) -> Option<(&str, &Preset)> {
        id.and_then(|id| {
            let id = self.legacy_ids.get(id).map_or(id, String::as_str);
            self.presets.get_key_value(id)
        })
        .or_else(|| {
            let default = match appearance {
                Appearance::Light => &self.defaults.light,
                Appearance::Dark => &self.defaults.dark,
            };
            self.presets.get_key_value(default)
        })
        .map(|(id, preset)| (id.as_str(), preset))
    }

    /// For a System slot: the selected preset must match the slot's appearance.
    pub fn resolve_slot(
        &self,
        id: Option<&str>,
        appearance: Appearance,
    ) -> Option<(&str, &Preset)> {
        self.resolve(id, appearance)
            .filter(|(_, preset)| preset.appearance == appearance)
            .or_else(|| self.resolve(None, appearance))
    }

    /// Pass the detected mode (`truecolor`, `256`, `16`, `mono`), or an unknown mode.
    pub fn terminal_colors(&self, mode: &str) -> TerminalColors {
        self.terminal_colors
            .get(mode)
            .or_else(|| self.terminal_colors.get("unknown"))
            .copied()
            .unwrap_or(TerminalColors::TerminalDefault)
    }
}

pub fn catalog() -> Result<&'static Catalog, &'static serde_json::Error> {
    CATALOG
        .get_or_init(|| {
            let catalog: Catalog = serde_json::from_str(SOURCE)?;
            if catalog.version != 1 {
                return Err(serde::de::Error::custom(
                    "unsupported theme catalog version",
                ));
            }
            Ok(catalog)
        })
        .as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_catalog_resolves_fixed_and_system_choices() {
        let catalog = catalog().unwrap();
        let (id, dracula) = catalog
            .resolve(Some("dracula-dark"), Appearance::Light)
            .unwrap();
        assert_eq!(id, "dracula-dark");
        assert!(dracula.roles.contains_key("code_background"));
        assert_eq!(
            catalog.resolve_slot(Some(id), Appearance::Light).unwrap().0,
            "corral-light"
        );
        assert_eq!(
            catalog
                .resolve(Some("contrast"), Appearance::Dark)
                .unwrap()
                .1
                .contrast,
            Contrast::High
        );
        assert_eq!(
            catalog
                .resolve(Some("obsolete"), Appearance::default())
                .unwrap()
                .0,
            "corral-dark"
        );
        assert_eq!(
            catalog.terminal_colors("256"),
            TerminalColors::TerminalDefault
        );
        assert_eq!(
            catalog.terminal_colors("truecolor"),
            TerminalColors::Catalog
        );
        assert_eq!(
            catalog.terminal_colors("unsupported"),
            TerminalColors::TerminalDefault
        );
    }
}
