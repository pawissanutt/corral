//! An ACP profile's mode, model and effort chosen from its last probe: the agent's own list
//! when it reported exactly one option of the field's category, else the free-text field.
//! The New build sheet reads the same catalog for its overrides.

use corral_protocol::acp::{AcpConfigOption, AcpProbe, AcpProbeOutcome};

use super::State;
use crate::model::daemon::Feed;

/// A profile key set from an agent-reported option, matched by the option's explicit category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Mode,
    Model,
    Effort,
}

impl Setting {
    pub const ALL: [Self; 3] = [Self::Mode, Self::Model, Self::Effort];

    pub fn key(self) -> &'static str {
        match self {
            Self::Mode => "acp_mode",
            Self::Model => "model",
            Self::Effort => "effort",
        }
    }

    fn category(self) -> &'static str {
        match self {
            Self::Mode => "mode",
            Self::Model => "model",
            Self::Effort => "thought_level",
        }
    }

    /// The probe's one option of this category. Never inferred from an option ID: with none
    /// or several, the agent has not said which one this is.
    pub fn catalog(self, probe: Option<&AcpProbe>) -> Option<&AcpConfigOption> {
        let AcpProbeOutcome::Ok { settings } = &probe?.outcome else {
            return None;
        };
        let mut matches = settings
            .options
            .iter()
            .filter(|option| option.category.as_deref() == Some(self.category()));
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    }
}

/// Whether the option advertises `value` exactly once, so the ID names one value.
pub fn offered(option: Option<&AcpConfigOption>, value: &str) -> bool {
    option.is_some_and(|option| {
        !value.is_empty() && option.values.iter().filter(|item| item.id == value).count() == 1
    })
}

/// Agent-supplied text with terminal and bidi controls escaped, so a label shows literally.
pub fn inert(value: &str) -> String {
    let mut shown = String::new();
    for ch in value.chars() {
        if ch.is_control()
            || matches!(ch, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            shown.extend(ch.escape_unicode());
        } else {
            shown.push(ch);
        }
    }
    shown
}

/// Added under the free-text field while no probe offers a list.
pub const PROBE_HINT: &str = "Probe the saved profile to choose from the agent's list.";

/// The free-text field's note: the field's own, then how to get the agent's list.
pub fn text_note(note: Option<&str>) -> String {
    match note {
        Some(note) => format!("{note} {PROBE_HINT}"),
        None => PROBE_HINT.into(),
    }
}

/// The values the last matching probe offers for one field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalog {
    probed_at: String,
    option: AcpConfigOption,
}

impl State {
    /// The list a profile's field offers, while its last probe matches the saved profile apart
    /// from the option IDs themselves (choosing one must not take the list away).
    pub fn acp_catalog(&self, feed: &Feed, profile: &str, setting: Setting) -> Option<Catalog> {
        let probe = self.acp_probe.catalog(&self.config, feed, profile)?;
        let option = setting.catalog(Some(&probe))?.clone();
        Some(Catalog {
            probed_at: probe.probed_at,
            option,
        })
    }
}

/// What choosing an item does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// Clears the key: the agent's default.
    Unset,
    /// Writes this exact ID.
    Id(String),
    /// Shows the free-text field for an ID the list does not hold.
    Type,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// The test id's last part.
    pub key: String,
    pub label: String,
    pub selected: bool,
    pub pick: Pick,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub items: Vec<Item>,
    /// The selected item's label, which the trigger shows.
    pub current: String,
    pub note: String,
}

const UNSET: &str = "Agent default (unset)";
const TYPE: &str = "Type an ID…";

impl Catalog {
    /// The items for the draft's `value`: the unset item, each advertised value, a value the
    /// probe does not advertise (kept, never dropped), then a way to type any ID.
    pub fn menu(&self, value: &str) -> Menu {
        let option = Some(&self.option);
        let mut items = vec![Item {
            key: "unset".into(),
            label: UNSET.into(),
            selected: value.is_empty(),
            pick: Pick::Unset,
        }];
        items.extend(
            self.option
                .values
                .iter()
                .enumerate()
                .filter(|(_, item)| offered(option, &item.id))
                .map(|(index, item)| {
                    let mut label = format!("{} · {}", inert(&item.name), inert(&item.id));
                    if item.id == self.option.current_value {
                        label.push_str(" (reported current)");
                    }
                    Item {
                        key: index.to_string(),
                        label,
                        selected: item.id == value,
                        pick: Pick::Id(item.id.clone()),
                    }
                }),
        );
        if !value.is_empty() && !offered(option, value) {
            items.push(Item {
                key: "custom".into(),
                label: format!("{} · not in the last probe", inert(value)),
                selected: true,
                pick: Pick::Id(value.into()),
            });
        }
        items.push(Item {
            key: "type".into(),
            label: TYPE.into(),
            selected: false,
            pick: Pick::Type,
        });
        let current = items
            .iter()
            .find(|item| item.selected)
            .map(|item| item.label.clone())
            .unwrap_or_default();
        Menu {
            items,
            current,
            note: format!(
                "From the last probe at {}. A launch negotiates again.",
                inert(&self.probed_at)
            ),
        }
    }
}

impl Menu {
    /// What a screen reader says for the trigger.
    pub fn spoken(&self, label: &str) -> String {
        format!("{label}: {}", self.current)
    }
}

#[cfg(test)]
mod tests {
    use corral_protocol::acp::{AcpOptionValue, AcpSessionSettings};
    use corral_protocol::app::{ACP_SETTINGS_V1, SETTINGS_V1};
    use corral_protocol::rows::SettingsSnapshot;

    use super::*;
    use crate::model::settings::document::{ListEdit, Path};
    use crate::model::settings::editor::{Edit, Editor};

    const SAVED: &str = "[harnesses.agy]\nacp_argv = ['agy', 'acp']\n[profiles.agy]\nharness = 'agy'\neffort = 'max'\n";

    fn option(id: &str, category: &str, values: &[&str]) -> AcpConfigOption {
        AcpConfigOption {
            id: id.into(),
            name: id.into(),
            category: Some(category.into()),
            current_value: values.first().copied().unwrap_or_default().into(),
            values: values
                .iter()
                .map(|id| AcpOptionValue {
                    id: (*id).into(),
                    name: id.to_uppercase(),
                    description: None,
                })
                .collect(),
        }
    }

    fn probed(options: Vec<AcpConfigOption>) -> (State, Feed) {
        let state = State {
            config: Editor {
                saved: Some(SAVED.into()),
                draft: SAVED.into(),
                revision: Some("r1".into()),
                ..Editor::default()
            },
            ..State::default()
        };
        let mut feed = crate::model::preview::feed(0, String::new(), String::new(), None);
        feed.capabilities
            .extend([SETTINGS_V1.into(), ACP_SETTINGS_V1.into()]);
        feed.settings = Some(SettingsSnapshot {
            revision: Some("r1".into()),
            acp_probes: vec![AcpProbe {
                profile: "agy".into(),
                probed_at: "2026-11-28T10:00:00Z".into(),
                outcome: AcpProbeOutcome::Ok {
                    settings: AcpSessionSettings {
                        options,
                        ..AcpSessionSettings::default()
                    },
                },
            }],
            ..SettingsSnapshot::default()
        });
        (state, feed)
    }

    fn picks(menu: &Menu) -> Vec<(Pick, bool)> {
        menu.items
            .iter()
            .map(|item| (item.pick.clone(), item.selected))
            .collect()
    }

    #[test]
    fn a_single_category_option_lists_its_ids_after_unset_and_survives_choosing_one() {
        let (mut state, feed) = probed(vec![option("thinking", "thought_level", &["low", "max"])]);
        let catalog = state.acp_catalog(&feed, "agy", Setting::Effort).unwrap();
        let id = |id: &str| Pick::Id(id.into());
        assert_eq!(
            picks(&catalog.menu("max")),
            [
                (Pick::Unset, false),
                (id("low"), false),
                (id("max"), true),
                (Pick::Type, false)
            ]
        );
        // Writing the choice to the draft keeps the list: the probe still matches.
        state.edit_config(Edit::Text(
            Path::entry("profiles", "agy", "effort"),
            "low".into(),
        ));
        assert_eq!(
            state.acp_catalog(&feed, "agy", Setting::Effort),
            Some(catalog)
        );
    }

    #[test]
    fn a_value_the_probe_does_not_advertise_stays_selected_and_choosable() {
        let (state, feed) = probed(vec![option("model", "model", &["a"])]);
        let menu = state
            .acp_catalog(&feed, "agy", Setting::Model)
            .unwrap()
            .menu("vendor/custom");
        let custom = Pick::Id("vendor/custom".into());
        assert_eq!(
            picks(&menu),
            [
                (Pick::Unset, false),
                (Pick::Id("a".into()), false),
                (custom, true),
                (Pick::Type, false)
            ]
        );
        assert!(menu.current.contains("vendor/custom"));
    }

    #[test]
    fn no_probe_an_ambiguous_category_or_an_unsaved_harness_keeps_the_text_field() {
        let (state, feed) = probed(vec![
            option("a", "mode", &["x"]),
            option("b", "mode", &["y"]),
        ]);
        assert_eq!(state.acp_catalog(&feed, "agy", Setting::Mode), None);
        assert_eq!(state.acp_catalog(&feed, "agy", Setting::Model), None);
        let (mut state, mut feed) = probed(vec![option("m", "mode", &["x"])]);
        assert!(state.acp_catalog(&feed, "agy", Setting::Mode).is_some());
        let argv = Path::entry("harnesses", "agy", "acp_argv");
        state.edit_config(Edit::List(argv, ListEdit::Set(0, "other".into())));
        assert_eq!(state.acp_catalog(&feed, "agy", Setting::Mode), None);
        state.discard_config();
        if let Some(settings) = feed.settings.as_mut() {
            settings.acp_probes.clear();
        }
        assert_eq!(state.acp_catalog(&feed, "agy", Setting::Mode), None);
    }
}
