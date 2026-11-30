use corral_protocol::app::ACP_WORKBENCH_V1;
use corral_protocol::detail::{DetailRef, SessionPage as Served};
use corral_protocol::rows::{AssistantKind, AssistantRow};
use corral_protocol::session_state::AcpObservation;
use corral_types::Run;

use crate::model::Id;
use crate::model::daemon::Feed;
use crate::model::work::session_task;

use super::{Cx, SessionRole, log::ended_run, transcript};

/// An ACP-hosted session on a connection that opted into `acp.workbench.v1`: only then are its
/// harness questions, plan, checkout changes and observations shown. Any other ACP session keeps
/// the surfaces it had before.
pub fn workbench(feed: &Feed, session: &str) -> bool {
    feed.capable(ACP_WORKBENCH_V1) && crate::model::agents::is_acp(feed, session)
}

/// An ACP session on a connection without `acp.workbench.v1`: the workbench parts stay hidden
/// even if a host declares them.
pub(super) fn acp_without_workbench(cx: &Cx<'_>) -> bool {
    crate::model::agents::is_acp(cx.feed, cx.id.as_str()) && !cx.feed.capable(ACP_WORKBENCH_V1)
}

/// What the harness last reported about itself, each field kept only when it is valid on its
/// own; never a Corral measurement and never billable usage.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Observed {
    pub title: Option<String>,
    /// Tokens in use and the window's size.
    pub context: Option<(u64, u64)>,
    pub cost: Option<(f64, String)>,
}

impl Observed {
    /// `context 80 / 100 · cost 0.12 USD`, every phrase marked as the harness's; none when the
    /// harness reported neither.
    pub fn usage_words(&self) -> Option<String> {
        let mut said = Vec::new();
        if let Some((used, size)) = self.context {
            said.push(format!("context {used} / {size}"));
        }
        if let Some((amount, currency)) = &self.cost {
            let amount = if *amount > 0.0 && *amount < 0.005 {
                "<0.01".to_owned()
            } else {
                format!("{amount:.2}")
            };
            said.push(format!("cost {amount} {currency}"));
        }
        (!said.is_empty()).then(|| format!("harness-reported {}", said.join(" · ")))
    }
}

/// The harness's observation of a workbench ACP session; none elsewhere or when nothing valid
/// was reported.
pub fn observed(cx: &Cx<'_>) -> Option<Observed> {
    if !workbench(cx.feed, cx.id.as_str()) {
        return None;
    }
    let seen = cx.state?.acp_observation.as_ref()?;
    let valid = |part: AcpObservation| part.is_valid();
    let title = seen
        .title
        .clone()
        .filter(|title| !title.trim().is_empty())
        .filter(|title| {
            valid(AcpObservation {
                title: Some(title.clone()),
                ..AcpObservation::default()
            })
        });
    let context = seen
        .context_used
        .zip(seen.context_size)
        .filter(|(used, size)| {
            valid(AcpObservation {
                context_used: Some(*used),
                context_size: Some(*size),
                ..AcpObservation::default()
            })
        });
    let cost = seen
        .cost_amount
        .zip(seen.cost_currency.clone())
        .filter(|(amount, currency)| {
            valid(AcpObservation {
                cost_amount: Some(*amount),
                cost_currency: Some(currency.clone()),
                ..AcpObservation::default()
            })
        });
    let observed = Observed {
        title,
        context,
        cost,
    };
    (observed != Observed::default()).then_some(observed)
}

/// The facts a page context is made from, owned so the context can borrow them.
pub struct Facts {
    pub role: SessionRole,
    pub task: Option<Id>,
}

impl Facts {
    pub fn of(feed: &Feed, id: &Id) -> Self {
        let cache = feed.detail(&DetailRef::Session { id: id.to_string() });
        let page = transcript::page(cache);
        let row = crate::model::assistant::row(feed, id.as_str());
        let run = feed.agents.get(id.as_str());
        let ended = run
            .is_none()
            .then(|| ended_run(feed, id.as_str()))
            .flatten();
        let task = run
            .map(|row| row.run.task.clone())
            .or_else(|| ended.map(|run| run.task.clone()))
            .or_else(|| page.and_then(|page| page.task.clone()))
            .or_else(|| session_task(id).map(str::to_owned))
            .map(|task| Id::from(task.as_str()));
        Self {
            role: role_of(id.as_str(), page, row, run.map(|row| &row.run).or(ended)),
            task,
        }
    }
}

fn role_of(
    id: &str,
    page: Option<&Served>,
    row: Option<&AssistantRow>,
    run: Option<&Run>,
) -> SessionRole {
    if row.is_some_and(crate::model::agents::is_code) {
        return SessionRole::Code;
    }
    if let Some(page) = page {
        return SessionRole::of(&page.role);
    }
    if id.contains("/child/") {
        return SessionRole::Child;
    }
    if let Some(row) = row {
        return match row.kind {
            AssistantKind::Build => SessionRole::Build,
            _ => SessionRole::Assistant,
        };
    }
    if id.starts_with("B-") {
        return SessionRole::Build;
    }
    if id == crate::model::assistant::QUICK || id.starts_with("A-") {
        return SessionRole::Assistant;
    }
    if let Some(run) = run {
        return SessionRole::of(run.role.as_str());
    }
    if id.ends_with("/reviewer") {
        return SessionRole::Reviewer;
    }
    if session_task(id).is_some() {
        return SessionRole::Worker;
    }
    SessionRole::Other("agent".into())
}
