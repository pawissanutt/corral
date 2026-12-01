//! The sheet against a daemon that takes any workspace profile (`build.profile.v1`): the profile
//! comes first, Pi or ACP alike, and the rest of the sheet overrides it. A Pi profile offers a
//! model and an effort, an ACP profile its probed mode, model and effort. Without a profile the
//! daemon starts on the `[startup]` default, which the Default choice names.

use corral_protocol::build::BUILD_PROFILE_V1;

use crate::model::settings::acp_choices::inert;
use crate::model::settings::kinds::{Catalog, Job, Kind};

use super::acp::{self, ProfileField, workspace_profiles};
use super::{
    Choice, EffortField, Feed, ModelField, ModelPick, Start, StartAction, Value, choice, config,
    effort_field, models, text,
};

/// Every effort level a Pi start may override.
const LEVELS: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

pub(super) fn capable(feed: &Feed) -> bool {
    feed.capable(BUILD_PROFILE_V1)
}

/// The profile a start that names none runs on: `[startup].profile` for Code; for a build
/// `build_profile`, where `""` means none, else `profile`.
fn default_name(feed: &Feed, code: bool) -> Option<String> {
    let startup = config(feed)?.get("startup")?;
    let profile = text(startup, "profile").filter(|name| !name.is_empty());
    let chosen = match text(startup, "build_profile") {
        Some(build) if !code => Some(build).filter(|name| !name.is_empty()),
        _ => profile,
    };
    chosen.map(str::to_owned)
}

/// The profile the sheet starts on: the chosen one, else the default.
fn effective(state: &Start, feed: &Feed) -> Option<String> {
    state
        .profile
        .clone()
        .or_else(|| default_name(feed, state.code))
}

fn row<'a>(feed: &'a Feed, name: &str) -> Option<&'a Value> {
    workspace_profiles(feed).find_map(|(key, row)| (key == name).then_some(row))
}

/// `Pi · openai/gpt-6`, or the profile's description when it has one.
fn pi_detail(feed: &Feed, name: &str) -> String {
    let profile = row(feed, name);
    let said = profile
        .and_then(|row| text(row, "description"))
        .or_else(|| profile.and_then(|row| text(row, "model")));
    match said {
        Some(said) => format!("Pi · {}", inert(said)),
        None => "Pi".into(),
    }
}

/// Default, then every workspace profile that can run a Build or Code session.
pub(super) fn field(state: &Start, feed: &Feed) -> ProfileField {
    let kinds = Catalog::served(feed);
    let pick = state.acp.as_ref();
    let mut default = choice(
        "seg-build-profile-default".into(),
        "Default",
        pick.is_none() && state.profile.is_none(),
        StartAction::Profile(None),
    );
    default.detail = Some(match default_name(feed, state.code) {
        Some(name) => inert(&name),
        None => "corral-pi".into(),
    });
    let mut choices = vec![default];
    let names: Vec<String> = workspace_profiles(feed)
        .map(|(name, _)| name.clone())
        .filter(|name| kinds.profile(name).is_some_and(|kind| kind.runs(Job::Session)))
        .collect();
    for (index, name) in names.iter().enumerate() {
        let id = format!("seg-build-profile-{index}");
        if kinds.profile(name) == Some(Kind::Acp) {
            choices.extend(acp::acp_choice(id, name, pick, feed));
            continue;
        }
        let mut row = choice(
            id,
            inert(name),
            pick.is_none() && state.profile.as_deref() == Some(name.as_str()),
            StartAction::Profile(Some(name.clone())),
        );
        row.detail = Some(pi_detail(feed, name));
        choices.push(row);
    }
    choices.extend(acp::stale_choice(pick, &choices));
    let note = if names.is_empty() {
        Some("Add a profile in Settings › Configuration › Profiles to start on it.".into())
    } else if pick.is_some() {
        acp::gate(feed).map(str::to_owned)
    } else {
        None
    };
    ProfileField {
        label: "Profile",
        choices,
        note,
    }
}

/// A Pi start's overrides: the profile's model unless one is chosen, and any effort level.
pub(super) fn pi_fields(state: &Start, feed: &Feed) -> (ModelField, Option<EffortField>) {
    let mut first = choice(
        "seg-build-model-default".into(),
        "From the profile",
        !matches!(state.model, ModelPick::Model(_)),
        StartAction::Model(ModelPick::Route),
    );
    first.detail = effective(state, feed)
        .and_then(|name| row(feed, &name).and_then(|row| text(row, "model")).map(inert));
    let mut model_choices: Vec<Choice> = vec![first];
    model_choices.extend(models(feed).into_iter().map(|model| {
        choice(
            format!("seg-build-model-{model}"),
            model.clone(),
            state.model == ModelPick::Model(model.clone()),
            StartAction::Model(ModelPick::Model(model)),
        )
    }));
    let levels = LEVELS.map(str::to_owned).to_vec();
    (
        ModelField {
            label: "Model",
            id: "field-build-model",
            typed: match &state.model {
                ModelPick::Model(model) => model.clone(),
                _ => String::new(),
            },
            choices: model_choices,
        },
        effort_field(state, levels),
    )
}
