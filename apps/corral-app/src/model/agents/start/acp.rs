//! The saved workspace profile chooses the executable; a probe offers exact option IDs,
//! never effective values for a session not yet open.

use corral_protocol::acp::{AcpConfigOption, AcpProbe, AcpProbeOutcome, AcpStartupOptions};
use corral_protocol::app::SESSION_ACP_V1;

use crate::model::settings::live::{Standing, standing};

use super::{Choice, Feed, Start, StartAction, Value, choice, config, text};

/// Don't silently start a replacement executable under the same name, or carry a selection
/// across stores. An unrelated change to workspace settings need not invalidate the pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub(super) name: String,
    store: Option<String>,
    profile: Value,
    harness: Value,
    pub(super) options: AcpStartupOptions,
}

#[derive(Clone, Copy)]
struct Profile<'a> {
    row: &'a Value,
    harness_name: &'a str,
    harness: &'a Value,
    argv: &'a Value,
}

impl Profile<'_> {
    fn matches(self, pick: &Pick, feed: &Feed) -> bool {
        pick.store == feed.store && &pick.profile == self.row && &pick.harness == self.harness
    }
}

pub(super) fn workspace_profiles(feed: &Feed) -> impl Iterator<Item = (&String, &Value)> {
    config(feed)
        .and_then(|cfg| cfg.get("profiles"))
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|rows| rows.iter())
}

fn harness<'a>(row: &'a Value, feed: &'a Feed) -> Option<(&'a str, &'a Value)> {
    let name = text(row, "harness")?;
    Some((name, config(feed)?.get("harnesses")?.get(name)?))
}

pub(super) fn is_acp(row: &Value, feed: &Feed) -> bool {
    text(row, "acp_mode").is_some()
        || harness(row, feed)
            .is_some_and(|(_, row)| row.get("acp_argv").is_some_and(|v| !v.is_null()))
}

fn profile<'a>(row: &'a Value, feed: &'a Feed) -> Option<Profile<'a>> {
    let (harness_name, harness) = harness(row, feed)?;
    let argv = harness.get("acp_argv")?;
    let args = argv.as_array()?;
    let valid = args
        .first()
        .and_then(Value::as_str)
        .is_some_and(|arg| !arg.trim().is_empty())
        && args.iter().all(Value::is_string);
    valid.then_some(Profile {
        row,
        harness_name,
        harness,
        argv,
    })
}

fn profiles(feed: &Feed) -> impl Iterator<Item = (&str, Profile<'_>)> {
    workspace_profiles(feed)
        .filter_map(|(name, row)| profile(row, feed).map(|profile| (name.as_str(), profile)))
}

fn find<'a>(feed: &'a Feed, name: &str) -> Option<Profile<'a>> {
    profiles(feed).find_map(|(key, profile)| (key == name).then_some(profile))
}

fn gate(feed: &Feed) -> Option<&'static str> {
    if !feed.ready() {
        Some("ACP requires a live, enrolled connection to the daemon.")
    } else if !feed.capable(SESSION_ACP_V1) {
        Some("This daemon does not advertise ACP sessions (session.acp.v1).")
    } else if standing(feed) != Standing::Ready
        || feed
            .topics
            .get("settings")
            .is_some_and(|topic| topic.loading)
    {
        Some("Wait for current workspace settings before starting ACP.")
    } else if feed
        .settings
        .as_ref()
        .is_some_and(|row| row.problem.is_some())
    {
        Some("Fix the workspace configuration in Settings before starting ACP.")
    } else {
        None
    }
}

pub(super) fn select(state: &mut Start, feed: &Feed, name: Option<String>) {
    let Some(name) = name else {
        state.acp = None;
        return;
    };
    let current = find(feed, &name);
    if state.acp.as_ref().is_some_and(|pick| {
        pick.name == name
            && (current.is_none() || current.is_some_and(|row| row.matches(pick, feed)))
    }) {
        return;
    }
    // A profile can disappear between painting and the press. Preserve the explicit ACP
    // intent so the next Submit cannot silently start Pi instead.
    state.acp = Some(Pick {
        name,
        store: feed.store.clone(),
        profile: current.map(|row| row.row.clone()).unwrap_or(Value::Null),
        harness: current
            .map(|row| row.harness.clone())
            .unwrap_or(Value::Null),
        options: AcpStartupOptions::default(),
    });
}

/// Match the host's explicit startup categories; never infer a category from an option ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Mode,
    Model,
    Effort,
}

impl Field {
    const ALL: [Self; 3] = [Self::Mode, Self::Model, Self::Effort];

    fn label(self) -> &'static str {
        match self {
            Self::Mode => "Mode",
            Self::Model => "Model",
            Self::Effort => "Effort",
        }
    }

    fn key(self) -> &'static str {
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

    fn value(self, options: &AcpStartupOptions) -> Option<&str> {
        match self {
            Self::Mode => options.mode.as_deref(),
            Self::Model => options.model.as_deref(),
            Self::Effort => options.effort.as_deref(),
        }
    }

    pub(super) fn set(self, options: &mut AcpStartupOptions, value: Option<String>) {
        *match self {
            Self::Mode => &mut options.mode,
            Self::Model => &mut options.model,
            Self::Effort => &mut options.effort,
        } = value;
    }

    fn catalog(self, probe: Option<&AcpProbe>) -> Option<&AcpConfigOption> {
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

fn offered(option: Option<&AcpConfigOption>, value: &str) -> bool {
    option.is_some_and(|option| {
        !value.is_empty() && option.values.iter().filter(|item| item.id == value).count() == 1
    })
}

fn observation<'a>(pick: &Pick, feed: &'a Feed) -> Option<&'a AcpProbe> {
    // The daemon only projects probes whose saved profile and harness still match.
    feed.settings
        .as_ref()?
        .acp_probes
        .iter()
        .find(|probe| probe.profile == pick.name)
}

pub(super) fn unavailable(pick: &Pick, feed: &Feed) -> Option<String> {
    if let Some(reason) = gate(feed) {
        return Some(reason.into());
    }
    match find(feed, &pick.name) {
        None => {
            return Some(
                "The selected ACP profile is no longer configured. Choose another profile.".into(),
            );
        }
        Some(profile) if !profile.matches(pick, feed) => {
            return Some("The selected ACP profile or workspace changed. Select the profile again to use the current settings.".into());
        }
        _ => {}
    }
    let probe = observation(pick, feed);
    Field::ALL.into_iter().find_map(|field| {
        let label = field.label().to_lowercase();
        let catalog = field.catalog(probe);
        if let Some(value) = field.value(&pick.options) {
            (!offered(catalog, value)).then(|| format!("The selected {label} override is not available in the last probe. Choose an offered value or Inherit."))
        } else {
            let inherited = text(&pick.profile, field.key())?;
            (catalog.is_some() && !offered(catalog, inherited)).then(|| format!("The profile's {label} is not available in the last probe. Choose an offered override or update the profile in Settings."))
        }
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileField {
    pub choices: Vec<Choice>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub argv: Option<String>,
    pub trust: &'static str,
    pub probe: String,
    pub fields: [OptionField; 3],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionField {
    pub label: &'static str,
    pub choices: Vec<Choice>,
    pub note: String,
}

/// Render argv literally and keep terminal and bidi controls out of all ACP labels.
fn inert(value: &str) -> String {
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

pub(super) fn profile_field(pick: Option<&Pick>, feed: &Feed) -> ProfileField {
    let reason = gate(feed);
    let mut choices = vec![choice(
        "seg-build-harness-pi".into(),
        "Pi (default)",
        pick.is_none(),
        StartAction::Harness(None),
    )];
    let mut selected = false;
    for (index, (name, profile)) in profiles(feed).enumerate() {
        let this = pick.filter(|pick| pick.name == name);
        selected |= this.is_some();
        let mut row = choice(
            format!("seg-build-harness-acp-{index}"),
            format!("{} (ACP)", inert(name)),
            this.is_some(),
            StartAction::Harness(Some(name.into())),
        );
        row.unavailable = reason.map(|_| "Unavailable".into());
        if this.is_some_and(|pick| !profile.matches(pick, feed)) {
            row.detail = Some("Changed; select again".into());
        }
        choices.push(row);
    }
    if let Some(pick) = pick.filter(|_| !selected) {
        let mut row = choice(
            "seg-build-harness-stale".into(),
            format!("{} (ACP)", inert(&pick.name)),
            true,
            StartAction::Harness(Some(pick.name.clone())),
        );
        row.unavailable = Some("No longer configured".into());
        choices.push(row);
    }
    let note = if choices.len() > 1 {
        reason.map(str::to_owned)
    } else {
        Some("Add an ACP profile in Settings › Configuration to opt in.".into())
    };
    ProfileField { choices, note }
}

pub(super) fn options(pick: &Pick, feed: &Feed) -> Options {
    let current = find(feed, &pick.name).filter(|profile| profile.matches(pick, feed));
    let argv = current.map(|profile| {
        format!(
            "{} argv: {}",
            inert(profile.harness_name),
            inert(&profile.argv.to_string())
        )
    });
    let probe = current.and_then(|_| observation(pick, feed));
    let status = match probe.map(|probe| (&probe.outcome, probe.probed_at.as_str())) {
        Some((AcpProbeOutcome::Ok { .. }, stamp)) => format!(
            "Last probe ({}), not this session. Effective settings are confirmed after launch.",
            inert(stamp)
        ),
        Some((AcpProbeOutcome::Error { reason }, _)) => {
            format!("Last probe failed: {}", reason.description())
        }
        _ => {
            "No matching probe. To see override choices, run an explicit probe in Settings.".into()
        }
    };
    let fields = Field::ALL.map(|field| option_field(field, pick, probe));
    Options {
        argv,
        trust: "The agent may act without asking Corral. An ACP session is not an isolation boundary.",
        probe: status,
        fields,
    }
}

fn option_field(field: Field, pick: &Pick, probe: Option<&AcpProbe>) -> OptionField {
    let selected = field.value(&pick.options);
    let configured = text(&pick.profile, field.key());
    let asked = match (selected, configured) {
        (Some(value), _) => format!("Chosen for this session: {}", inert(value)),
        (None, Some(value)) => format!("Inherited from profile: {}", inert(value)),
        (None, None) => "Inherit the agent default".into(),
    };
    let catalog = field.catalog(probe);
    let note = match catalog {
        Some(option) => format!(
            "{asked} · Last probe reported: {}",
            inert(&option.current_value)
        ),
        None => asked,
    };
    let inherited_unavailable = selected.is_none()
        && catalog.is_some()
        && configured.is_some_and(|value| !offered(catalog, value));
    let note = if inherited_unavailable {
        format!("{note} · Inherited value unavailable")
    } else {
        note
    };
    let key = field.key();
    let mut choices = vec![choice(
        format!("seg-build-acp-{key}-inherit"),
        "Inherit",
        selected.is_none(),
        StartAction::AcpOption(field, None),
    )];
    if let Some(option) = catalog {
        choices.extend(
            option
                .values
                .iter()
                .enumerate()
                .filter_map(|(index, value)| {
                    if !offered(catalog, &value.id) {
                        return None;
                    }
                    let label = if value.name == value.id {
                        inert(&value.id)
                    } else {
                        format!("{} ({})", inert(&value.name), inert(&value.id))
                    };
                    Some(choice(
                        format!("seg-build-acp-{key}-value-{index}"),
                        label,
                        selected == Some(value.id.as_str()),
                        StartAction::AcpOption(field, Some(value.id.clone())),
                    ))
                }),
        );
    }
    if let Some(value) = selected.filter(|value| !offered(catalog, value)) {
        let mut row = choice(
            format!("seg-build-acp-{key}-stale"),
            inert(value),
            true,
            StartAction::AcpOption(field, Some(value.into())),
        );
        row.unavailable = Some("Unavailable".into());
        choices.push(row);
    }
    OptionField {
        label: field.label(),
        choices,
        note,
    }
}
