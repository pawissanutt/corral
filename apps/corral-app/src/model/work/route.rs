//! The workspace's routing-label menu and the engine's predicted worker route, worded for a New
//! or Edit form's draft and for a proposed board task. The app only says what corrald returns:
//! it never matches tags to labels nor evaluates a routing rule, and a prediction is never a
//! record of a launch.
use corral_protocol::app::RoutePreview;
use corral_types::{RouteDraft, RoutingMenuEntry, WorkerRoutePreview};

use crate::model::daemon::Operation;
use crate::model::{Hue, Id};

/// How a filer chooses from the menu.
pub const MENU_HINT: &str = "Tag exactly one, chosen by the primary acceptance criterion";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteLine {
    pub words: String,
    pub hue: Hue,
}

/// `Predicted worker: omp (routing label: docs) — <reason>` or `Routing blocked: <reason>`,
/// every name and reason as the engine returned it.
pub fn route_line(route: &WorkerRoutePreview) -> RouteLine {
    match route {
        WorkerRoutePreview::Resolved {
            profile,
            label,
            reason,
        } => {
            let label = label
                .as_ref()
                .map(|label| format!(" (routing label: {label})"))
                .unwrap_or_default();
            RouteLine {
                words: format!("Predicted worker: {profile}{label} — {reason}"),
                hue: Hue::Neutral,
            }
        }
        WorkerRoutePreview::Blocked { reason } => RouteLine {
            words: format!("Routing blocked: {reason}"),
            hue: Hue::Held,
        },
    }
}

/// `docs — When the deliverable is prose (also: documentation, guide)`.
pub fn menu_entry(entry: &RoutingMenuEntry) -> String {
    let mut line = format!("{} — {}", entry.label, entry.description);
    if !entry.aliases.is_empty() {
        line.push_str(&format!(" (also: {})", entry.aliases.join(", ")));
    }
    line
}

/// What a form shows under its tags: the menu while the workspace has one, then the route.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RouteNote {
    pub menu: Option<Vec<String>>,
    pub line: Option<RouteLine>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Reading {
    /// Nothing asked, or a connection that does not predict routes: nothing to say.
    #[default]
    Idle,
    /// The menu last returned stays while the next prediction is asked for. `partial` is the
    /// answer so far while a later page of the menu is read.
    Pending {
        key: Id,
        menu: Option<Vec<RoutingMenuEntry>>,
        partial: Option<RoutePreview>,
    },
    /// The menu continues past the pages read; its next page is to be asked for.
    Paging(RoutePreview),
    Answered(RoutePreview),
    /// Why the draft cannot be asked about, or why the engine did not answer.
    Failed(String),
}

/// One form's prediction: the draft last asked about and where its answer stands. Only the
/// reply to the newest request lands; an earlier one arrives late and is dropped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RouteWatch {
    asked: Option<RouteDraft>,
    reading: Reading,
    /// Menu pages read for the draft asked; bounds a menu that never ends.
    pages: usize,
}

/// The most menu pages one prediction reads.
const MAX_PAGES: usize = 64;

impl RouteWatch {
    /// Follows the form's draft; the draft to ask about when it changed. A draft the form's
    /// values cannot make (a tag the engine would refuse) says why and asks nothing.
    pub fn want(&mut self, draft: Result<RouteDraft, String>) -> Option<RouteDraft> {
        match draft {
            Ok(draft) if self.asked.as_ref() == Some(&draft) => None,
            Ok(draft) => {
                self.asked = Some(draft.clone());
                Some(draft)
            }
            Err(why) => {
                self.asked = None;
                self.reading = Reading::Failed(format!("Cannot predict the worker: {why}"));
                None
            }
        }
    }

    /// Records the request for the draft asked: `None` when this connection does not predict.
    pub fn sent(&mut self, key: Option<Id>) {
        self.pages = 0;
        self.reading = match key {
            None => Reading::Idle,
            Some(key) => Reading::Pending {
                key,
                menu: self.menu().cloned(),
                partial: None,
            },
        };
    }

    /// The draft and menu entry to ask about next while a menu reads across pages.
    pub fn more(&self) -> Option<(RouteDraft, u32)> {
        match &self.reading {
            Reading::Paging(partial) => Some((self.asked.clone()?, partial.labels_next?)),
            _ => None,
        }
    }

    /// Records the request for the menu's next page: `None` keeps the pages read.
    pub fn paged(&mut self, key: Option<Id>) {
        let Reading::Paging(partial) = std::mem::take(&mut self.reading) else {
            return;
        };
        self.reading = match key {
            None => Reading::Answered(partial),
            Some(key) => Reading::Pending {
                key,
                menu: partial.labels.clone(),
                partial: Some(partial),
            },
        };
    }

    pub fn pending(&self) -> Option<&Id> {
        match &self.reading {
            Reading::Pending { key, .. } => Some(key),
            _ => None,
        }
    }

    /// Takes the reply to the request in flight; any other reply is late and ignored. After a
    /// failure the same draft may be asked about again.
    pub fn settle(&mut self, key: &Id, reply: &Operation) {
        if self.pending() != Some(key) {
            return;
        }
        let partial = match &mut self.reading {
            Reading::Pending { partial, .. } => partial.take(),
            _ => None,
        };
        self.reading = match (&reply.error, reply.decode::<RoutePreview>()) {
            (Some(error), _) => Reading::Failed(format!(
                "Cannot predict the worker: {}. Change a field to ask again.",
                error.message
            )),
            (None, Some(page)) => {
                self.pages += 1;
                // Each page carries the whole route; the menu joins in order, only within one
                // menu revision. A menu edited between pages is read again from its start.
                let preview = match partial {
                    Some(read)
                        if read.menu_revision.is_some()
                            && read.menu_revision != page.menu_revision =>
                    {
                        RoutePreview {
                            labels: Some(Vec::new()),
                            route: page.route,
                            labels_next: Some(0),
                            menu_revision: None,
                        }
                    }
                    Some(mut read) => {
                        read.labels
                            .get_or_insert_with(Vec::new)
                            .extend(page.labels.unwrap_or_default());
                        read.route = page.route;
                        read.labels_next = page.labels_next;
                        read.menu_revision = page.menu_revision;
                        read
                    }
                    None => page,
                };
                if preview.labels_next.is_some() && self.pages < MAX_PAGES {
                    Reading::Paging(preview)
                } else {
                    Reading::Answered(preview)
                }
            }
            (None, None) => Reading::Failed(
                "Cannot predict the worker: corrald's reply could not be read. Change a field to ask again."
                    .into(),
            ),
        };
        if matches!(self.reading, Reading::Failed(_)) {
            self.asked = None;
        }
    }

    fn menu(&self) -> Option<&Vec<RoutingMenuEntry>> {
        match &self.reading {
            Reading::Pending { menu, .. } => menu.as_ref(),
            Reading::Answered(preview) | Reading::Paging(preview) => preview.labels.as_ref(),
            Reading::Idle | Reading::Failed(_) => None,
        }
    }

    pub fn note(&self) -> RouteNote {
        let line = match &self.reading {
            Reading::Idle => None,
            Reading::Pending {
                partial: Some(preview),
                ..
            }
            | Reading::Paging(preview)
            | Reading::Answered(preview) => Some(route_line(&preview.route)),
            Reading::Pending { .. } => Some(RouteLine {
                words: "Predicting the worker…".into(),
                hue: Hue::Neutral,
            }),
            Reading::Failed(why) => Some(RouteLine {
                words: why.clone(),
                hue: Hue::Fail,
            }),
        };
        let unread =
            matches!(&self.reading, Reading::Answered(preview) if preview.labels_next.is_some());
        RouteNote {
            menu: self.menu().map(|entries| {
                let mut menu: Vec<String> = entries.iter().map(menu_entry).collect();
                if unread {
                    menu.push(
                        "… the menu continues past what was read here; `corral-next routing` lists it whole"
                            .into(),
                    );
                }
                menu
            }),
            line,
        }
    }
}

#[cfg(test)]
mod tests {
    use corral_types::{Task, TaskDifficulty};
    use serde_json::json;

    use super::super::verb_forms::fields;
    use super::super::{FormContext, Verb, route_draft, saved_route};
    use super::*;

    /// The Edit form's route came from anywhere but corrald: the draft carries what the form
    /// holds, the same draft is not asked about twice, a late reply is dropped, and the note says
    /// the engine's label and reason even where no tag of the task names that label.
    #[test]
    fn an_edit_form_asks_for_its_draft_and_says_the_engines_route_as_returned() {
        let task = Task {
            title: "Guide the migration".into(),
            project: Some("site".into()),
            kind: Some("docs".into()),
            size: Some("m".into()),
            difficulty: Some(TaskDifficulty::Standard),
            tags: vec!["bug".into()],
            profile: Some("omp".into()),
            ..Task::default()
        };
        let values: Vec<String> = fields(Verb::Edit, Some(&task), &FormContext::default())
            .into_iter()
            .map(|field| field.value)
            .collect();
        let draft = route_draft(Verb::Edit, &values, &values, Some(&saved_route(&task)))
            .expect("an edit routes")
            .expect("a valid draft");
        assert_eq!(
            draft,
            RouteDraft {
                title: "Guide the migration".into(),
                project: Some("site".into()),
                kind: Some("docs".into()),
                size: Some("m".into()),
                difficulty: Some(TaskDifficulty::Standard),
                tags: vec!["bug".into()],
                profile: Some("omp".into()),
            }
        );

        let mut watch = RouteWatch::default();
        assert_eq!(watch.want(Ok(draft.clone())), Some(draft.clone()));
        watch.sent(Some(Id::from("first")));
        assert_eq!(watch.want(Ok(draft.clone())), None);
        let mut retitled = draft.clone();
        retitled.title.push_str(" guide");
        assert!(watch.want(Ok(retitled)).is_some());
        watch.sent(Some(Id::from("second")));
        let reply = |reason: &str| Operation {
            method: corral_protocol::app::ROUTE_PREVIEW.into(),
            loading: false,
            value: Some(json!({
                "labels": [{"label": "migration", "description": "Moves data", "aliases": ["move"]}],
                "route": {"state": "resolved", "profile": "deep", "label": "migration", "reason": reason},
            })),
            error: None,
            refusal: None,
        };
        watch.settle(&Id::from("first"), &reply("late"));
        assert_eq!(watch.pending(), Some(&Id::from("second")));
        watch.settle(&Id::from("second"), &reply("routing[1] label migration"));

        let note = watch.note();
        let line = note.line.expect("the predicted worker");
        assert!(line.words.contains("deep"));
        assert!(line.words.contains("migration"));
        assert!(line.words.contains("routing[1] label migration"));
        let menu = note.menu.expect("the menu");
        assert!(menu[0].contains("Moves data") && menu[0].contains("move"));
    }

    /// A menu larger than one reply lost the form's menu and prediction; the watch must read
    /// it page by page for the same draft, keeping the route shown throughout.
    #[test]
    fn a_menu_spanning_replies_reads_on_for_the_same_draft() {
        let draft = RouteDraft {
            title: "Wrap".into(),
            tags: vec!["ui".into()],
            ..RouteDraft::default()
        };
        let reply = |labels: serde_json::Value, next: Option<u32>| Operation {
            method: corral_protocol::app::ROUTE_PREVIEW.into(),
            loading: false,
            value: Some(json!({
                "labels": labels,
                "route": {"state": "resolved", "profile": "pi-opus", "label": "ui", "reason": "matched"},
                "labels_next": next,
                "menu_revision": "r1",
            })),
            error: None,
            refusal: None,
        };
        let mut watch = RouteWatch::default();
        watch.want(Ok(draft.clone()));
        watch.sent(Some(Id::from("first")));
        watch.settle(
            &Id::from("first"),
            &reply(
                json!([{"label": "general", "description": "Ordinary"}]),
                Some(1),
            ),
        );
        assert_eq!(watch.more(), Some((draft.clone(), 1)));
        assert!(watch.note().line.unwrap().words.contains("pi-opus"));
        watch.paged(Some(Id::from("second")));
        watch.settle(
            &Id::from("second"),
            &reply(
                json!([{"label": "ui", "description": "Interface work"}]),
                None,
            ),
        );
        assert_eq!(watch.more(), None);
        let note = watch.note();
        assert_eq!(note.menu.unwrap().len(), 2);
        assert!(note.line.unwrap().words.contains("pi-opus"));
        // A menu edited between pages is not joined across revisions: it is read again.
        watch.want(Ok(RouteDraft {
            title: "Wrap again".into(),
            ..draft.clone()
        }));
        watch.sent(Some(Id::from("third")));
        watch.settle(
            &Id::from("third"),
            &reply(
                json!([{"label": "general", "description": "Ordinary"}]),
                Some(1),
            ),
        );
        watch.paged(Some(Id::from("fourth")));
        let mut edited = reply(json!([{"label": "ui", "description": "Interface"}]), None);
        if let Some(value) = &mut edited.value {
            value["menu_revision"] = json!("r2");
        }
        watch.settle(&Id::from("fourth"), &edited);
        assert_eq!(watch.more().map(|(_, from)| from), Some(0));
    }
}
