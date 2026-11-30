//! The session page's one side panel, Details: what the host serves besides the conversation,
//! each part a section that folds on its own. Changes (the files the session changed), Agents
//! (its child agents and background jobs), Plan (the plan ledger's steps), Usage (cost and
//! tokens), Context (what the session works with), and for a build its Board, for a task run its
//! Task and Proof. Each section is the part's body (`PartBody`: its summary, why the host cannot
//! serve it now, where its read stands) with its rows, and opens the part's full view (the
//! Changes list beside its diff, the Agents fleet, the board) in the conversation's place. On a
//! wide page Details is open beside the conversation until the owner closes it; elsewhere it is
//! closed until opened (Alt+B or the head's Details). The choice and the folds are this device's,
//! for every session. This module also routes the Plan ledger and Host events sheets, which a
//! section and the actions menu open.

mod context;
mod files;

use std::collections::BTreeSet;

use corral_protocol::detail::DetailRef;

use crate::model::Id;
use crate::model::daemon::Feed;
use crate::model::effect::Effect;
use crate::model::hue::Hue;
use crate::model::nav::Form;

use super::actions::{ActionGroup, row};
use super::events::{EventsAction, EventsUi};
use super::keys::{KeyAction, KeyBinding, bind};
use super::plan::{PlanAction, PlanTab, PlanUi};
use super::tabs::{PartBody, load, part};
use super::{
    Action, Can, Cx, SessionRole, State, SubView, Tab, board, changes, events, plan, proof, task,
    usage,
};

pub(crate) use context::short_path;
pub use context::{ContextFact, ContextList, ContextTab, McpRow, SideAgent, SideJob};
pub use files::{FilesTab, SideFile};

/// A section of Details, in the panel's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Section {
    Acp,
    Task,
    Changes,
    Agents,
    Plan,
    Usage,
    Context,
    Board,
    Proof,
}

impl Section {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Acp => "acp",
            Self::Task => "task",
            Self::Changes => "changes",
            Self::Agents => "agents",
            Self::Plan => "plan",
            Self::Usage => "usage",
            Self::Context => "context",
            Self::Board => "board",
            Self::Proof => "proof",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Acp => "ACP",
            Self::Task => "Task",
            Self::Changes => "Changes",
            Self::Agents => "Agents",
            Self::Plan => "Plan",
            Self::Usage => "Usage",
            Self::Context => "Context",
            Self::Board => "Board",
            Self::Proof => "Proof",
        }
    }

    /// Whether the section has an expandable inline body (sections whose summary says everything
    /// open their full view directly instead of drawing a dead fold caret).
    pub const fn foldable(self) -> bool {
        !matches!(self, Self::Usage | Self::Board | Self::Proof)
    }

    /// The host part the section is served from; none for what the engine's records or the
    /// host's state brief say.
    const fn capability(self) -> Option<&'static str> {
        match self {
            Self::Changes => Some("changes"),
            Self::Agents => Some("children"),
            Self::Plan => Some("plan"),
            Self::Context => Some("context"),
            Self::Board => Some("board"),
            Self::Acp | Self::Task | Self::Usage | Self::Proof => None,
        }
    }
}

/// Details on this device, for every session page: whether the owner opened or closed it, and
/// which sections they unfolded. Every foldable section starts folded to avoid overload.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Panel {
    /// The owner's choice; none follows the page's width.
    pub open: Option<bool>,
    /// The page is wide enough for Details beside the conversation, as the page last measured.
    pub wide: bool,
    /// Foldable sections the owner explicitly unfolded.
    pub expanded: BTreeSet<Section>,
    /// Changes lists its first files (`files::PREVIEW_ROWS`) under its summary.
    pub preview: bool,
}

impl Panel {
    /// Whether Details shows: the owner's choice, else open on a wide page.
    pub fn shown(&self) -> bool {
        self.open.unwrap_or(self.wide)
    }

    /// Whether `section` is folded (true by default until unfolded).
    pub fn is_folded(&self, section: Section) -> bool {
        !self.expanded.contains(&section)
    }

    /// Fold or unfold `section`.
    pub fn toggle_fold(&mut self, section: Section) {
        if !self.expanded.remove(&section) {
            self.expanded.insert(section);
        }
    }

    /// A view opens (`opens`) in the conversation's place: where Details stands in that place
    /// (a narrow page, the phone's sheet), it closes so the view shows.
    pub(super) fn give_way(&mut self, opens: bool) {
        if opens && !self.wide && self.shown() {
            self.open = Some(false);
        }
    }
}

/// The per-session state of the sheets Details and the actions menu open.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SidebarUi {
    pub plan: PlanUi,
    pub events: EventsUi,
}

impl SidebarUi {
    pub const EMPTY: Self = Self {
        plan: PlanUi::EMPTY,
        events: EventsUi::EMPTY,
    };
}

/// What Details and its sheets do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarAction {
    /// Open or close Details.
    Toggle,
    /// Fold or unfold a section.
    Fold(Section),
    /// Unfold or fold the preview of the changed files.
    Preview,
    /// The page measured whether Details fits beside the conversation.
    Wide(bool),
    /// Open a child agent in the Agents view.
    Agent {
        session: Id,
        child: String,
    },
    /// Open a background job in the Agents view.
    Job {
        session: Id,
        job: String,
    },
    Plan(PlanAction),
    Events(EventsAction),
}

/// One section of Details.
#[derive(Debug, Clone, PartialEq)]
pub struct DetailSection {
    pub section: Section,
    /// `details-<slug>`: the section's header, which folds it.
    pub id: String,
    pub label: &'static str,
    /// Its summary, why the host cannot serve it now and where its read stands.
    pub body: PartBody,
    /// Whether this section has an expandable body (false for direct-link rows like Usage).
    pub foldable: bool,
    pub folded: bool,
    pub fold: Action,
    /// `Open` (`btn-details-<slug>`): the part's full view in the conversation's place.
    pub view: Option<Action>,
    /// The section's rows; none while folded and for a section its summary says in full.
    pub content: Option<SectionContent>,
}

/// The rows of an unfolded section.
#[derive(Debug, Clone, PartialEq)]
pub enum SectionContent {
    Acp(Box<super::AcpOptions>),
    Files(Box<FilesTab>),
    /// The agents and jobs of the context read.
    Agents(ContextTab),
    Plan(PlanTab),
    /// The facts, lists and servers of the context read.
    Context(ContextTab),
    /// The run's task: `T-12 · Running`, opening the task's page.
    Task(String, Action),
}

/// The Details panel of a session page.
#[derive(Debug, Clone, PartialEq)]
pub struct Details {
    /// Shown now: the owner's choice, else the page's width.
    pub shown: bool,
    pub sections: Vec<DetailSection>,
    pub acp: Option<super::AcpOptions>,
    /// Compact one-line summary for the folded docked Details bar.
    pub brief: String,
    /// Alt+B, the head's Details and the panel's close.
    pub toggle: Action,
}

/// The sections the session has: ACP first when applicable, a task run's Task and Proof, a build's
/// Board; a section whose part the host declared it does not serve is left out, as is one it
/// declared nothing about (child agents excepted, which corrald's fleet reports for every host).
fn offered(cx: &Cx<'_>) -> Vec<Section> {
    if *cx.role == SessionRole::Child || cx.log_only() {
        return Vec::new();
    }
    let task_bound = cx.role.task_bound() && cx.task.is_some();
    let mut sections = Vec::new();
    if super::acp_options::options(cx).is_some() {
        sections.push(Section::Acp);
    }
    if task_bound {
        sections.push(Section::Task);
    }
    sections.extend([
        Section::Changes,
        Section::Agents,
        Section::Plan,
        Section::Usage,
        Section::Context,
    ]);
    if *cx.role == SessionRole::Build {
        sections.push(Section::Board);
    }
    if task_bound {
        sections.push(Section::Proof);
    }
    let hidden = super::facts::acp_without_workbench(cx);
    sections
        .into_iter()
        .filter(|section| !(hidden && matches!(section, Section::Changes | Section::Plan)))
        .filter(|section| match section.capability().map(|id| cx.can(id)) {
            None | Some(Can::Yes | Can::Unavailable(_)) => true,
            Some(Can::Unknown) => *section == Section::Agents,
            Some(Can::Absent) => false,
        })
        .collect()
}

fn context_target(cx: &Cx<'_>) -> DetailRef {
    DetailRef::SessionContext {
        id: cx.id.to_string(),
    }
}

/// The read a section's body follows, `Err` when it reads none.
fn target(cx: &Cx<'_>, section: Section) -> Result<DetailRef, String> {
    match section {
        Section::Task => task::target(cx),
        Section::Changes => Ok(changes::target(cx)),
        Section::Agents if cx.state.is_some_and(|state| state.jobs.total > 0) => {
            Ok(context::jobs_target(cx))
        }
        Section::Plan => Ok(plan::target(cx)),
        Section::Context => Ok(context_target(cx)),
        Section::Board => Ok(board::target(cx)),
        Section::Proof => proof::target(cx),
        Section::Acp | Section::Agents | Section::Usage => Err(String::new()),
    }
}

/// `2 running · 1 waiting`, `1 command · idle`, or `none`.
fn at_work(cx: &Cx<'_>) -> (String, Hue) {
    let Some(state) = cx.state else {
        return ("not reported".into(), Hue::Neutral);
    };
    let running = state.children.live.saturating_add(state.jobs.live);
    let mut parts = Vec::new();
    if running > 0 {
        parts.push(format!("{running} running"));
    }
    if state.children.waiting > 0 {
        parts.push(format!("{} waiting", state.children.waiting));
    }
    if !parts.is_empty() {
        let hue = if state.children.waiting > 0 {
            Hue::You
        } else {
            Hue::Worker
        };
        return (parts.join(" · "), hue);
    }
    let mut past = Vec::new();
    if state.children.total > 0 {
        past.push(if state.children.total == 1 {
            "1 agent".into()
        } else {
            format!("{} agents", state.children.total)
        });
    }
    if state.jobs.total > 0 {
        past.push(if state.jobs.total == 1 {
            "1 command".into()
        } else {
            format!("{} commands", state.jobs.total)
        });
    }
    if past.is_empty() {
        ("none".into(), Hue::Neutral)
    } else {
        (format!("{} · idle", past.join(" · ")), Hue::Neutral)
    }
}

/// `P1 · r6 · 1/5`, `3/7 · stale`, or `no plan yet`.
fn plan_summary(cx: &Cx<'_>) -> (String, Hue) {
    if let Some(corral_protocol::detail::DetailBody::SessionPlan(served)) =
        cx.feed.detail(&plan::target(cx)).and_then(|c| c.body())
        && let Some(plan) = &served.plan
    {
        let done = plan
            .steps
            .iter()
            .filter(|step| step.state == "done")
            .count();
        let total = plan.steps.len();
        let stale = served.stale
            || cx
                .state
                .and_then(|state| state.plan.as_ref())
                .is_some_and(|brief| brief.stale);
        // A workbench harness plan's revision is Corral's internal update counter, which the
        // harness ledger deliberately hides; only Pi's own revision is shown.
        let label = if super::facts::workbench(cx.feed, cx.id.as_str()) {
            format!("{} · {done}/{total}", plan.title)
        } else {
            format!("{} · r{} · {done}/{total}", plan.title, plan.revision)
        };
        return if stale {
            (format!("{label} · stale"), Hue::Held)
        } else {
            (label, Hue::Neutral)
        };
    }
    match cx.state.and_then(|state| state.plan.as_ref()) {
        Some(plan) if plan.stale => (format!("{}/{} · stale", plan.done, plan.total), Hue::Held),
        Some(plan) if plan.total > 0 => {
            (format!("{}/{} done", plan.done, plan.total), Hue::Neutral)
        }
        Some(_) => ("no plan yet".into(), Hue::Neutral),
        None => ("not reported".into(), Hue::Neutral),
    }
}

/// `19% · 188k / 1.0M` when the host reports window size, else `19% of window` or `not reported`.
fn context_summary(cx: &Cx<'_>) -> (String, Hue) {
    let meter = super::status::meter(cx.id, cx.state.map(|state| &state.usage));
    let Some(percent) = meter.percent else {
        return ("not reported".into(), Hue::Neutral);
    };
    if let Some(usage) = cx
        .state
        .map(|state| &state.usage)
        .filter(|usage| usage.is_reported() && usage.context_window > 0)
    {
        return (
            format!(
                "{percent}% · {} / {}",
                super::status::tokens(usage.context_tokens),
                super::status::tokens(usage.context_window)
            ),
            meter.hue,
        );
    }
    (format!("{percent}% of window"), meter.hue)
}

/// A section's summary line.
fn summary(cx: &Cx<'_>, section: Section, acp: Option<&super::AcpOptions>) -> (String, Hue) {
    match section {
        Section::Acp => acp.map_or_else(
            || ("not reported".into(), Hue::Neutral),
            |settings| {
                let hue = if settings.locked {
                    Hue::Held
                } else {
                    Hue::Neutral
                };
                (settings.summary.clone(), hue)
            },
        ),
        Section::Task => (task::summary(cx), Hue::Neutral),
        Section::Changes => (files::summary(cx, &changes::target(cx)), Hue::Neutral),
        Section::Agents => at_work(cx),
        Section::Plan => plan_summary(cx),
        // The harness's own figures sit beside the unreported usage, never in its place.
        Section::Usage => match super::facts::observed(cx).and_then(|seen| seen.usage_words()) {
            Some(harness) => (
                format!("{} · {harness}", usage::details_summary(cx)),
                Hue::Neutral,
            ),
            None => (usage::details_summary(cx), Hue::Neutral),
        },
        Section::Context => context_summary(cx),
        Section::Board => board::summary(cx),
        Section::Proof => (proof::summary(cx), Hue::Neutral),
    }
}

/// The full view a section opens in the conversation's place.
fn view(cx: &Cx<'_>, section: Section) -> Option<Action> {
    let session = cx.id.clone();
    let tab = |tab| Action::Tab {
        session: session.clone(),
        tab,
    };
    Some(match section {
        Section::Task => tab(Tab::Task),
        Section::Changes => tab(Tab::Changes),
        Section::Agents => tab(Tab::Agents),
        Section::Plan => Action::Sidebar(SidebarAction::Plan(PlanAction::Open {
            session,
            step: None,
        })),
        Section::Board => tab(Tab::Board),
        Section::Proof => tab(Tab::Proof),
        Section::Usage => Action::Sub {
            session,
            sub: Some(SubView::Usage),
        },
        Section::Acp | Section::Context => return None,
    })
}

fn content(
    cx: &Cx<'_>,
    panel: &Panel,
    section: Section,
    acp: Option<&super::AcpOptions>,
) -> Option<SectionContent> {
    Some(match section {
        Section::Acp => SectionContent::Acp(Box::new(acp?.clone())),
        Section::Changes => SectionContent::Files(Box::new(files::files_tab(
            cx,
            &changes::target(cx),
            panel.preview,
        ))),
        Section::Agents => SectionContent::Agents(context::context_tab(cx, &context_target(cx))),
        Section::Plan => SectionContent::Plan(plan::plan_tab(cx)),
        Section::Context => SectionContent::Context(context::context_tab(cx, &context_target(cx))),
        Section::Task => {
            let task = cx.task?;
            let status = cx
                .feed
                .board
                .task(task)
                .map(|row| crate::model::status::status_word(row.status()));
            let words = match status {
                Some(status) => format!("{task} · {status}"),
                None => task.to_string(),
            };
            SectionContent::Task(
                words,
                Action::OpenLive(crate::model::Live::Task(task.clone())),
            )
        }
        Section::Usage | Section::Board | Section::Proof => return None,
    })
}

/// Compact one-line summary of the most informative Details facts for the folded dock bar.
fn dock_brief(sections: &[DetailSection]) -> String {
    sections
        .iter()
        .filter_map(|section| {
            let text = section.body.summary.trim();
            if text.is_empty()
                || matches!(
                    text,
                    "none" | "not reported" | "no changes yet" | "no plan yet" | "no usage yet"
                )
            {
                return None;
            }
            match section.section {
                Section::Acp
                | Section::Changes
                | Section::Plan
                | Section::Usage
                | Section::Context => Some(text.to_owned()),
                _ => None,
            }
        })
        .take(4)
        .collect::<Vec<_>>()
        .join(" · ")
}

/// A section's name: a workbench ACP session's changes are its checkout's, not attributed to
/// the agent, and its plan is the harness's.
fn label(cx: &Cx<'_>, section: Section) -> &'static str {
    match section {
        Section::Changes if super::facts::workbench(cx.feed, cx.id.as_str()) => "Checkout changes",
        Section::Plan if super::facts::workbench(cx.feed, cx.id.as_str()) => "Harness plan",
        section => section.label(),
    }
}

/// The Details panel of the session `cx` reads, as `panel` stands; none for a child's
/// conversation and a log, which have no parts.
pub fn details(cx: &Cx<'_>, panel: &Panel) -> Option<Details> {
    let offered = offered(cx);
    let acp = super::acp_options::options(cx);
    if offered.is_empty() && acp.is_none() {
        return None;
    }
    let sections: Vec<DetailSection> = offered
        .into_iter()
        .map(|section| {
            let (words, hue) = summary(cx, section, acp.as_ref());
            let foldable = section.foldable();
            let folded = !foldable || panel.is_folded(section);
            DetailSection {
                section,
                id: format!("details-{}", section.slug()),
                label: label(cx, section),
                body: part(cx, target(cx, section), section.capability(), words, hue),
                foldable,
                folded,
                fold: Action::Sidebar(SidebarAction::Fold(section)),
                view: view(cx, section),
                content: (!folded)
                    .then(|| content(cx, panel, section, acp.as_ref()))
                    .flatten(),
            }
        })
        .collect();
    let brief = dock_brief(&sections);
    Some(Details {
        shown: panel.shown(),
        sections,
        acp,
        brief,
        toggle: Action::Sidebar(SidebarAction::Toggle),
    })
}

/// Each section's name and summary, for the Sessions inspector: what the host's state says,
/// without reading a part.
pub fn brief(cx: &Cx<'_>) -> Vec<(String, String)> {
    let acp = super::acp_options::options(cx);
    offered(cx)
        .into_iter()
        .map(|section| {
            (
                label(cx, section).to_owned(),
                summary(cx, section, acp.as_ref()).0,
            )
        })
        .collect()
}

/// What the shown sections read: each unfolded section's part, while Details shows.
pub fn fetches(cx: &Cx<'_>, panel: &Panel) -> Vec<Action> {
    if !panel.shown() {
        return Vec::new();
    }
    offered(cx)
        .into_iter()
        .filter(|section| !panel.is_folded(*section))
        .filter(|section| {
            !matches!(
                section,
                Section::Acp | Section::Task | Section::Board | Section::Proof | Section::Usage
            )
        })
        .filter_map(|section| {
            let capability = match section {
                Section::Agents => Some("jobs"),
                other => other.capability(),
            };
            load(cx, target(cx, section), capability)
        })
        .collect()
}

pub(super) fn act(state: &mut State, action: SidebarAction, feed: &Feed) -> Vec<Effect> {
    let opened = match action {
        SidebarAction::Toggle => {
            state.panel.open = Some(!state.panel.shown());
            return Vec::new();
        }
        SidebarAction::Fold(section) => {
            state.panel.toggle_fold(section);
            return Vec::new();
        }
        SidebarAction::Preview => {
            state.panel.preview = !state.panel.preview;
            return Vec::new();
        }
        SidebarAction::Wide(wide) => {
            state.panel.wide = wide;
            return Vec::new();
        }
        SidebarAction::Plan(action) => return plan::act(state, action, feed),
        SidebarAction::Events(action) => return events::act(state, action, feed),
        SidebarAction::Agent { session, child } => context::open_agent(&session, child),
        SidebarAction::Job { session, job } => context::open_job(&session, job),
    };
    opened
        .into_iter()
        .flat_map(|action| state.act(action, feed))
        .collect()
}

/// `Details` among the display rows.
pub fn actions(cx: &Cx<'_>) -> Option<ActionGroup> {
    if offered(cx).is_empty() || cx.env.form == Form::Phone {
        return None;
    }
    Some(ActionGroup {
        title: "Display",
        rows: vec![row(
            "details",
            "Open or close Details",
            Some("Alt+B"),
            Action::Sidebar(SidebarAction::Toggle),
        )],
    })
}

pub fn keys() -> Vec<KeyBinding> {
    vec![bind("alt+b", "Alt+B", "Details", KeyAction::Part)]
}

pub fn press(key: &str, cx: &Cx<'_>) -> Option<Action> {
    (key == "alt+b" && !offered(cx).is_empty()).then_some(Action::Sidebar(SidebarAction::Toggle))
}
