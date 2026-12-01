//! The workspace's starting profile for each job, and where to change it.

use toml_edit::{DocumentMut, Item};

use super::document::{self, Path};
use super::kinds::{self, Catalog, Kind};
use super::resolved::{Profile, config_item};
use super::{configs, routing};
use crate::model::daemon::Feed;

/// A row of Who runs what, not a request to launch a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    AskChat,
    BuildApp,
    Terminal,
    TaskWorkers,
    BuildReview,
}

impl Job {
    /// The jobs as the owner sees them, in table order.
    pub const fn label(self) -> &'static str {
        match self {
            Self::AskChat => "Ask and Chat",
            Self::BuildApp => "Build (app)",
            Self::Terminal => "Terminal chat, Build, Code",
            Self::TaskWorkers => "Task workers",
            Self::BuildReview => "Build review",
        }
    }

    fn eligibility(self) -> kinds::Job {
        match self {
            Self::AskChat | Self::Terminal => kinds::Job::Chat,
            Self::BuildApp => kinds::Job::Session,
            Self::TaskWorkers => kinds::Job::Worker,
            Self::BuildReview => kinds::Job::Child,
        }
    }
}

/// Where a row's choice came from. This is distinct from where its profile's model is defined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Set(Path),
    InheritedStartup,
    Daemon,
    BuiltIn,
    ExplicitNone,
    Unset,
}

impl Source {
    /// The source chip's short caption.
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Set(_) => "set here",
            Self::InheritedStartup => "inherited from startup.profile",
            Self::Daemon => "served by corrald",
            Self::BuiltIn => "built-in",
            Self::ExplicitNone => "explicitly none",
            Self::Unset => "unset",
        }
    }
}

/// One job's profile and runtime facts. Task workers shows only its workspace fallback here;
/// the earlier choices are in `order` and depend on the task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub job: Job,
    pub profile: Option<String>,
    pub harness: Option<String>,
    pub kind: Option<Kind>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub source: Source,
    /// The row's editable key, if it has one. An inherited delegation table must be copied
    /// whole before editing a child set's review profile; `source` names the original key.
    pub key: Option<Path>,
    pub order: Vec<routing::Step>,
}

impl Row {
    /// What happens when this job has no named profile.
    pub const fn empty_label(&self) -> &'static str {
        match self.job {
            Job::AskChat => "No Ask and Chat profile reported",
            Job::BuildApp => "None; choose at launch",
            Job::Terminal => "Corral Pi defaults",
            Job::TaskWorkers => "No workspace profile reported",
            Job::BuildReview if matches!(self.source, Source::BuiltIn) => {
                "Default · parent's launch model"
            }
            Job::BuildReview => "No default Build review profile",
        }
    }
}

/// The effective startup choices in job order, using draft edits over served defaults.
pub fn table(view: &DocumentMut, feed: &Feed) -> Vec<Row> {
    table_with_routing(view, feed, &draft_routing(view, feed))
}

pub(super) fn draft_routing(view: &DocumentMut, feed: &Feed) -> routing::Routing {
    let built_in = feed
        .settings
        .as_ref()
        .and_then(|settings| settings.built_in_defaults.as_ref());
    routing::read(&view.to_string(), built_in)
}

pub(super) fn table_with_routing(
    view: &DocumentMut,
    feed: &Feed,
    routing: &routing::Routing,
) -> Vec<Row> {
    let catalog = Catalog::drafted(Some(view), feed);
    let row = |job, name: Option<&str>, source, key| {
        let profile = name.and_then(|name| Profile::find(view, Some(feed), name));
        let field = |key| {
            profile
                .as_ref()?
                .text(key)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        Row {
            job,
            profile: name.map(str::to_owned),
            harness: field("harness"),
            kind: name.and_then(|name| catalog.profile(name)),
            model: field("model"),
            effort: field("effort"),
            source,
            key,
            order: Vec::new(),
        }
    };
    let ask_key = Path::of(&["startup", "ask_profile"]);
    let terminal_key = Path::of(&["startup", "profile"]);
    let build_key = Path::of(&["startup", "build_profile"]);
    let worker_key = Path::of(&["defaults", "profile"]);
    let get = |key: &Path| document::get(view, key);
    let (ask, ask_source) = match get(&ask_key) {
        Some(item) => (nonempty_name(item), Source::Set(ask_key.clone())),
        None => feed
            .settings
            .as_ref()
            .and_then(|settings| settings.ask_chat_profile.as_deref())
            .filter(|name| !name.is_empty())
            .map_or((None, Source::Unset), |name| (Some(name), Source::Daemon)),
    };
    let terminal = get(&terminal_key).and_then(nonempty_name);
    let terminal_source = if get(&terminal_key).is_some() {
        Source::Set(terminal_key.clone())
    } else {
        Source::BuiltIn
    };
    let (build, build_source) = match get(&build_key) {
        Some(item) if item.as_str() == Some("") => (None, Source::ExplicitNone),
        Some(item) => (nonempty_name(item), Source::Set(build_key.clone())),
        None if terminal.is_some() => (terminal, Source::InheritedStartup),
        None => (None, Source::Unset),
    };
    let worker = routing
        .fallback
        .target()
        .and_then(routing::Target::name)
        .filter(|name| !name.is_empty());
    let worker_source = match &routing.fallback {
        routing::Fallback::Set(_) => Source::Set(worker_key.clone()),
        routing::Fallback::BuiltIn(_) => Source::BuiltIn,
        routing::Fallback::Refused | routing::Fallback::Unreported => Source::Unset,
    };
    let mut workers = row(Job::TaskWorkers, worker, worker_source, Some(worker_key));
    workers.order = routing::steps(routing);

    let pi_build = build.filter(|name| {
        catalog
            .profile(name)
            .is_some_and(|kind| kind.runs(kinds::Job::Child))
    });
    let set = pi_build
        .and_then(|name| Profile::find(view, Some(feed), name)?.text("config"))
        .filter(|name| get(&configs::path(name, &[])).is_some_and(Item::is_table_like));
    let review_key = set.map(|name| configs::path(name, &["delegation", "review_child"]));
    let review = set.and_then(|name| {
        let (origin, delegation) = config_item(view, name, "delegation")?;
        let name = delegation
            .as_table_like()?
            .get("review_child")
            .and_then(nonempty_name)?;
        Some((
            name,
            Source::Set(configs::path(origin, &["delegation", "review_child"])),
        ))
    });
    let (review, review_source) = match review {
        Some((name, source)) => (Some(name), source),
        None if pi_build.is_some() => (None, Source::BuiltIn),
        None => (None, Source::Unset),
    };
    vec![
        row(Job::AskChat, ask, ask_source, Some(ask_key)),
        row(Job::BuildApp, build, build_source, Some(build_key)),
        row(Job::Terminal, terminal, terminal_source, Some(terminal_key)),
        workers,
        row(Job::BuildReview, review, review_source, review_key),
    ]
}

fn nonempty_name(item: &Item) -> Option<&str> {
    item.as_str().filter(|name| !name.is_empty())
}

/// One named profile in a job's picker, kept visible when its runtime cannot run the job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub name: String,
    pub enabled: bool,
    pub reason: Option<String>,
}

/// The named candidates, including built-ins. This checks job eligibility, not launch
/// readiness. A Build review child also has to be in the chosen set's allowed children.
pub fn choices(view: &DocumentMut, feed: &Feed, job: Job) -> Vec<Choice> {
    let catalog = Catalog::drafted(Some(view), feed);
    let eligible = job.eligibility();
    catalog
        .profiles()
        .map(|name| {
            let reason = match catalog.profile(name) {
                Some(kind) if kind.runs(eligible) => None,
                None => Some("unknown runtime"),
                Some(_) if !Kind::Acp.runs(eligible) && !Kind::Command.runs(eligible) => {
                    Some("needs Pi")
                }
                Some(_) => Some("needs Pi or ACP"),
            };
            Choice {
                name: name.into(),
                enabled: reason.is_none(),
                reason: reason.map(str::to_owned),
            }
        })
        .collect()
}

#[cfg(test)]
#[path = "who_runs_tests.rs"]
mod tests;
