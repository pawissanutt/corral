//! Agents › Task routing's tester: a sample task routed against the **draft** by corrald itself
//! (`config.route_preview`, under `config.route_preview.v1`), so the app keeps no second copy
//! of the engine's order. A request carries the draft as `config.put` would send it:
//! the saved set's revision, corral.toml's draft and the changed fragments (`Editor::changed_files`).
//! A new request replaces the one in flight, whose reply is then dropped. The last answer stays
//! shown until the next lands. It is stale when the saved revision, draft or inputs differ, or a
//! retest fails; a stale answer's rule indices do not mark the current rules. The sample preview
//! answers from its mirror (`preview::config_route_preview`).

use corral_protocol::config::{
    CONFIG_ROUTE_PREVIEW_V1, ConfigRouteOutcome, ConfigRoutePreview, ConfigRoutePreviewRequest,
    ConfigRouteStepKind, ConfigRouteTask,
};
use corral_types::{TASK_SIZES, TaskDifficulty};
use serde_json::{Map, Value as Json};

use super::document;
use super::editor::Editor;
use super::routing::Routing;
use crate::model::{
    Id,
    daemon::{Feed, Operation},
};

/// How long typing or editing rests before the tester asks again.
pub const PAUSE_MS: u64 = 400;

/// Said in the tester's place by a daemon without `config.route_preview.v1`.
pub const TOO_OLD: &str = "This corrald is too old to test a task against the draft (it lacks config.route_preview.v1). The rules below still show the order.";

/// Said in the tester's place while no daemon is connected.
pub const NOT_CONNECTED: &str = "Connect to corrald to test a task against the draft.";

/// Said over an answer computed for an earlier revision, draft or task, or whose retest failed.
pub const STALE: &str =
    "Out of date: a new test must answer for the current configuration and task.";

/// What the tester's head says it does.
pub const NOTE: &str = "Every step of the engine's order for this task, against your draft (unsaved changes included).";

/// Why the tester cannot ask: no connection, or a daemon too old to answer.
pub fn unavailable(feed: &Feed) -> Option<&'static str> {
    if !feed.ready() {
        Some(NOT_CONNECTED)
    } else if !feed.capable(CONFIG_ROUTE_PREVIEW_V1) {
        Some(TOO_OLD)
    } else {
        None
    }
}

/// One of the tester's inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Title,
    Kind,
    Size,
    Difficulty,
    Project,
    Tags,
    /// The profile saved on the task.
    Saved,
    /// The profile chosen for this dispatch.
    Dispatch,
}

impl Input {
    pub const ALL: [Self; 8] = [
        Self::Title,
        Self::Kind,
        Self::Size,
        Self::Difficulty,
        Self::Project,
        Self::Tags,
        Self::Saved,
        Self::Dispatch,
    ];

    /// Its test id's last word: `field-route-<slug>`.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Kind => "kind",
            Self::Size => "size",
            Self::Difficulty => "difficulty",
            Self::Project => "project",
            Self::Tags => "tags",
            Self::Saved => "saved",
            Self::Dispatch => "dispatch",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Title => "Title",
            Self::Kind => "Kind",
            Self::Size => "Size",
            Self::Difficulty => "Difficulty",
            Self::Project => "Project",
            Self::Tags => "Tags (comma separated)",
            Self::Saved => "Task's saved profile",
            Self::Dispatch => "Dispatch choice",
        }
    }

    /// The fixed words a choice input offers after "unset"; none for a typed or named one.
    pub fn offered(self) -> &'static [&'static str] {
        const DIFFICULTIES: [&str; 3] = [
            TaskDifficulty::Routine.as_str(),
            TaskDifficulty::Standard.as_str(),
            TaskDifficulty::Hard.as_str(),
        ];
        match self {
            Self::Size => &TASK_SIZES,
            Self::Difficulty => &DIFFICULTIES,
            _ => &[],
        }
    }
}

/// What the owner typed or picked, one text per input; empty is unset.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inputs([String; 8]);

impl Inputs {
    pub fn get(&self, input: Input) -> &str {
        &self.0[input as usize]
    }

    pub fn set(&mut self, input: Input, value: String) {
        self.0[input as usize] = value;
    }

    /// The sample task as corrald reads it: blank words unset, tags split at commas.
    pub fn task(&self) -> ConfigRouteTask {
        let word = |input| Some(self.get(input).trim().to_owned()).filter(|word| !word.is_empty());
        ConfigRouteTask {
            title: self.get(Input::Title).to_owned(),
            kind: word(Input::Kind),
            size: word(Input::Size),
            difficulty: word(Input::Difficulty).and_then(|word| word.parse().ok()),
            project: word(Input::Project),
            tags: self
                .get(Input::Tags)
                .split(',')
                .map(str::trim)
                .filter(|tag| !tag.is_empty())
                .map(str::to_owned)
                .collect(),
            profile: word(Input::Saved),
            dispatch_profile: word(Input::Dispatch),
        }
    }
}

/// The request testing `inputs` against `editor`'s draft, in the shape a save sends the set.
pub fn request(editor: &Editor, inputs: &Inputs) -> ConfigRoutePreviewRequest {
    ConfigRoutePreviewRequest {
        revision: editor.revision.clone(),
        toml: editor.draft.clone(),
        files: editor.changed_files(),
        task: inputs.task(),
    }
}

/// What the tester's pickers offer from the draft.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Names {
    pub projects: Vec<String>,
    /// The profiles a task or dispatch may name: the draft's, then corral's built-in ones.
    pub profiles: Vec<String>,
    /// How many of `profiles` the draft lists (and Profiles can open).
    pub drafted: usize,
}

impl Names {
    /// Whether Profiles can open `name`.
    pub fn drafted(&self, name: &str) -> bool {
        self.profiles[..self.drafted]
            .iter()
            .any(|known| known == name)
    }
}

/// The draft's projects and profiles, with corral's built-in profiles (from the settings
/// snapshot) the draft does not list.
pub fn names(view: &str, built_in: Option<&Map<String, Json>>) -> Names {
    let Ok(doc) = document::parse(view) else {
        return Names::default();
    };
    let mut profiles = document::names(&doc, "profiles");
    let drafted = profiles.len();
    let built_in = built_in
        .and_then(|built_in| built_in.get("profiles"))
        .and_then(Json::as_object);
    for name in built_in.into_iter().flat_map(|profiles| profiles.keys()) {
        if !profiles.contains(name) {
            profiles.push(name.clone());
        }
    }
    Names {
        projects: document::names(&doc, "projects"),
        profiles,
        drafted,
    }
}

/// The rule the last answer matched, for its row's mark: none while that answer is stale for
/// `editor`'s draft and `inputs` (its indices name the rules of the draft it was computed for).
pub fn matched_rule(tester: &Tester, editor: &Editor, inputs: &Inputs) -> Option<usize> {
    if tester.stale(&request(editor, inputs)) {
        return None;
    }
    match verdict(tester.answer()?) {
        Verdict::Picks { rule, .. } => rule,
        Verdict::Refused { .. } => None,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Reply {
    #[default]
    Idle,
    /// The request could not leave this device.
    Unsent,
    Pending(Id),
    /// corrald answered with an error rather than a preview.
    Failed(String),
}

/// The tester's inputs, its request in flight and the last answer with the request it answers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tester {
    pub inputs: Inputs,
    asked: Option<ConfigRoutePreviewRequest>,
    reply: Reply,
    answer: Option<(ConfigRoutePreviewRequest, ConfigRoutePreview)>,
}

/// Where the tester's asking stands, in the owner's words, and whether it is a problem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Idle,
    Testing,
    Problem(String),
}

impl Tester {
    /// Whether `request` needs asking: it differs from the last one asked, or `again` (Test).
    /// It becomes the one asked, so a reply to an earlier one is dropped.
    pub fn want(
        &mut self,
        request: ConfigRoutePreviewRequest,
        again: bool,
    ) -> Option<ConfigRoutePreviewRequest> {
        if !again && self.asked.as_ref() == Some(&request) {
            return None;
        }
        self.asked = Some(request.clone());
        self.reply = Reply::Idle;
        Some(request)
    }

    /// Records the request asked under `key`, and whether it left.
    pub fn sent(&mut self, key: Id, left: bool) {
        self.reply = if left {
            Reply::Pending(key)
        } else {
            Reply::Unsent
        };
    }

    pub fn pending(&self) -> Option<&Id> {
        match &self.reply {
            Reply::Pending(key) => Some(key),
            _ => None,
        }
    }

    /// Takes the reply to the request in flight; any other reply is late and dropped.
    pub fn settle(&mut self, key: &Id, reply: &Operation) {
        if self.pending() != Some(key) {
            return;
        }
        match (reply.decode::<ConfigRoutePreview>(), self.asked.clone()) {
            (Some(answer), Some(asked)) => {
                self.answer = Some((asked, answer));
                self.reply = Reply::Idle;
            }
            (Some(_), None) => self.reply = Reply::Idle,
            (None, _) => {
                let why = reply
                    .error
                    .as_ref()
                    .map(|error| error.message.clone())
                    .unwrap_or_else(|| "corrald did not answer with a route.".into());
                self.reply = Reply::Failed(why);
            }
        }
    }

    /// The connection closed with a request in flight: its reply will not come, so the next
    /// pause asks again.
    pub fn lost(&mut self) {
        if self.pending().is_some() {
            self.asked = None;
            self.reply = Reply::Unsent;
        }
    }

    pub fn answer(&self) -> Option<&ConfigRoutePreview> {
        self.answer.as_ref().map(|(_, answer)| answer)
    }

    /// Whether the last answer no longer speaks for `current` (the saved revision, overlay and
    /// inputs): it was computed for another request, or the latest asking failed. Its steps' rule
    /// indices may then name other rules, so no rule is shown as matched until a fresh one lands.
    pub fn stale(&self, current: &ConfigRoutePreviewRequest) -> bool {
        let failed = matches!(self.reply, Reply::Unsent | Reply::Failed(_));
        failed
            || self
                .answer
                .as_ref()
                .is_none_or(|(answered, _)| answered != current)
    }

    pub fn status(&self) -> Status {
        match &self.reply {
            Reply::Idle => Status::Idle,
            Reply::Pending(_) => Status::Testing,
            Reply::Unsent => Status::Problem(
                "Not answered: the request could not reach corrald. Press Test to try again."
                    .into(),
            ),
            Reply::Failed(why) => Status::Problem(format!("corrald could not test this: {why}")),
        }
    }
}

/// A step's mark and its outcome in words.
pub fn mark(outcome: ConfigRouteOutcome) -> (&'static str, &'static str) {
    match outcome {
        ConfigRouteOutcome::Matched => ("✓", "matched"),
        ConfigRouteOutcome::NotMatched => ("✗", "not matched"),
        ConfigRouteOutcome::Skipped => ("–", "skipped"),
        ConfigRouteOutcome::NeverReached => ("–", "never reached"),
    }
}

/// A step's name; a rule's with the profile it names in the draft, when the answer is for the
/// draft as it is (`routing`).
pub fn step_name(step: ConfigRouteStepKind, routing: Option<&Routing>) -> String {
    match step {
        ConfigRouteStepKind::Dispatch => "Dispatch choice".into(),
        ConfigRouteStepKind::Task => "Task's saved profile".into(),
        ConfigRouteStepKind::Label => "Routing label".into(),
        ConfigRouteStepKind::Rule { index } => match routing.and_then(|r| r.rules.get(index)) {
            Some(rule) => format!("Rule {} → {}", index + 1, rule.target.words()),
            None => format!("Rule {}", index + 1),
        },
        ConfigRouteStepKind::Project => "Project profile".into(),
        ConfigRouteStepKind::Default => "Workspace default".into(),
    }
}

/// What the test ends in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Picks {
        profile: String,
        /// Which step picked it, in words.
        why: String,
        /// The rule that matched, which its row shows.
        rule: Option<usize>,
        label: Option<String>,
    },
    Refused {
        why: String,
        label: Option<String>,
    },
}

pub fn verdict(answer: &ConfigRoutePreview) -> Verdict {
    let label = answer.label.clone();
    let matched = answer
        .steps
        .iter()
        .rev()
        .find(|step| {
            step.outcome == ConfigRouteOutcome::Matched && step.step != ConfigRouteStepKind::Label
        })
        .map(|step| step.step);
    match (&answer.profile, &answer.refusal) {
        (Some(profile), None) => Verdict::Picks {
            profile: profile.clone(),
            why: match matched {
                Some(ConfigRouteStepKind::Dispatch) => "the dispatch choice".into(),
                Some(ConfigRouteStepKind::Task) => "the task's saved profile".into(),
                Some(ConfigRouteStepKind::Rule { index }) => format!("rule {}", index + 1),
                Some(ConfigRouteStepKind::Project) => "the project's profile".into(),
                Some(ConfigRouteStepKind::Default) => "the workspace default".into(),
                Some(ConfigRouteStepKind::Label) | None => "routing".into(),
            },
            rule: match matched {
                Some(ConfigRouteStepKind::Rule { index }) => Some(index),
                _ => None,
            },
            label,
        },
        (_, Some(why)) => Verdict::Refused {
            why: format!("Dispatch would be refused: {why}"),
            label,
        },
        (None, None) => Verdict::Refused {
            why: "No profile resolves, so dispatch would be refused.".into(),
            label,
        },
    }
}

#[cfg(test)]
#[path = "route_preview_tests.rs"]
mod tests;
