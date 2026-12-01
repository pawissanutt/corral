//! The input an operation asks for before it runs, prefilled from the task as served, and the
//! composer that collects it. A refusal's or Blocked card's next step that still needs words
//! (a reply, a summary) opens the same composer with its own values in place.
use corral_types::{Next, Op, Status, TASK_SIZES, Task, TaskDifficulty};

use super::verb_context::FormContext;
use super::{Choice, Record, State, Verb, VerbField};
use crate::model::Id;
use crate::model::act::Act;
use crate::model::daemon::Feed;
use crate::model::effect::Effect;
use crate::model::tasks::meta;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerbComposer {
    pub title: String,
    pub fields: Vec<VerbField>,
    pub notice: Option<String>,
    pub error: Option<String>,
    pub submit_label: String,
    pub record: Record,
    pub verb: Verb,
    /// The values the composer opened with; an edit sends only what changed.
    pub initial: Vec<String>,
    pub force: bool,
    /// The press that opened it already was the one local confirmation.
    pub confirmed: bool,
}

/// Every status, as the Move picker lists them.
pub const STATUSES: [&str; 8] = [
    "idea", "backlog", "ready", "running", "blocked", "review", "done", "dropped",
];
const PRIORITIES: [&str; 4] = ["P0", "P1", "P2", "P3"];
const VERDICTS: [&str; 2] = ["approve", "changes"];
const YES_NO: [&str; 2] = ["no", "yes"];
/// Where the Dispatch form's Past capacity choice sits among its fields.
const PAST_CAPACITY: usize = 3;
/// Where a new task starts: an Idea to think about, the Backlog, or Ready to dispatch.
const NEW_STATUSES: [&str; 3] = ["idea", "backlog", "ready"];

/// A free-text field.
fn text(label: &'static str, placeholder: &'static str, value: impl Into<String>) -> VerbField {
    VerbField {
        label,
        placeholder,
        required: false,
        value: value.into(),
        multiline: false,
        choices: Vec::new(),
        follows: None,
        base_task: None,
        suggestions: Vec::new(),
        tags: false,
    }
}

/// A field that must not be left empty.
fn required(label: &'static str, placeholder: &'static str, value: impl Into<String>) -> VerbField {
    VerbField {
        required: true,
        ..text(label, placeholder, value)
    }
}

/// A field of several lines: Markdown or prose, kept with its line breaks.
fn prose(label: &'static str, placeholder: &'static str, value: impl Into<String>) -> VerbField {
    VerbField {
        multiline: true,
        ..text(label, placeholder, value)
    }
}

/// A field of several lines that must not be left empty.
fn required_prose(
    label: &'static str,
    placeholder: &'static str,
    value: impl Into<String>,
) -> VerbField {
    VerbField {
        required: true,
        ..prose(label, placeholder, value)
    }
}

/// A closed set of values, one button each, `value` chosen; an empty value is a real choice
/// ("none", "Routing decides"), so a choice field is never missing.
fn pick(label: &'static str, values: &[&str], value: impl Into<String>) -> VerbField {
    VerbField {
        choices: values
            .iter()
            .map(|value| Choice {
                value: (*value).to_owned(),
                label: if value.is_empty() { "none" } else { value }.to_owned(),
            })
            .collect(),
        ..text(label, "", value)
    }
}

/// A planning scale (size, difficulty): unset first, then the scale. A value off the scale that
/// an older task carries is offered as itself, so an edit that leaves it alone keeps it.
fn scale(label: &'static str, values: &[&str], value: String) -> VerbField {
    let mut choices = vec![Choice {
        value: String::new(),
        label: meta::UNSET.into(),
    }];
    choices.extend(values.iter().map(|value| Choice {
        value: (*value).to_owned(),
        label: (*value).to_owned(),
    }));
    if !value.is_empty() && !values.contains(&value.as_str()) {
        choices.push(Choice {
            value: value.clone(),
            label: format!("{value} (kept)"),
        });
    }
    VerbField {
        choices,
        ..text(label, "", value)
    }
}

fn size(task: Option<&Task>) -> VerbField {
    let value = task.and_then(|task| task.size.clone()).unwrap_or_default();
    scale("Size", &TASK_SIZES, value)
}

fn difficulty(task: Option<&Task>) -> VerbField {
    let names = TaskDifficulty::ALL.map(TaskDifficulty::as_str);
    let value = task
        .and_then(|task| task.difficulty)
        .map(|difficulty| difficulty.as_str().to_owned())
        .unwrap_or_default();
    scale("Difficulty", &names, value)
}

/// The task's tags, each removable, with the built-in and the board's other tags offered and
/// any other label typed in.
fn tags(task: Option<&Task>, ctx: &FormContext) -> VerbField {
    VerbField {
        suggestions: ctx.tags.clone(),
        tags: true,
        ..text(
            "Tags",
            "Add a tag",
            task.map(|task| meta::join_tags(&task.tags))
                .unwrap_or_default(),
        )
    }
}

/// The project: configured ids and None, retaining an unavailable saved id.
fn project(ctx: &FormContext, value: Option<&String>) -> VerbField {
    let value = value.cloned().unwrap_or_default();
    let mut ids = vec![String::new()];
    ids.extend(ctx.projects.iter().cloned());
    if !ids.contains(&value) {
        ids.push(value.clone());
    }
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    pick("Project", &ids, value.clone())
}

/// A task's optional profile or base, including a saved value no longer served.
fn optional_choice(label: &'static str, options: &[String], value: String) -> VerbField {
    let mut choices = vec![Choice {
        value: String::new(),
        label: "none".into(),
    }];
    choices.extend(
        options
            .iter()
            .filter(|option| !option.is_empty())
            .map(|option| Choice {
                value: option.clone(),
                label: option.clone(),
            }),
    );
    if !value.is_empty() && !options.contains(&value) {
        choices.push(Choice {
            value: value.clone(),
            label: format!("{value} (kept)"),
        });
    }
    VerbField {
        choices,
        ..text(label, "", value)
    }
}

/// Local branches for the selected project, with saved or selected values retained.
pub fn base_choices(feed: &Feed, project: &str, task: Option<&str>, kept: &[&str]) -> Vec<Choice> {
    let own_branch = task.and_then(|id| {
        let effective = feed.projects.get(project)?.effective.as_ref()?;
        Some(format!("{}{id}", effective.branch_prefix))
    });
    let mut choices = vec![Choice {
        value: String::new(),
        label: "Project's base".into(),
    }];
    let target = corral_protocol::detail::DetailRef::ProjectBranches {
        project: project.into(),
    };
    let listed = feed
        .detail(&target)
        .and_then(|cache| match cache.body() {
            Some(corral_protocol::detail::DetailBody::ProjectBranches(page)) => {
                Some(page.branches.clone())
            }
            _ => None,
        })
        .unwrap_or_else(|| {
            crate::model::projects::branches(feed, (!project.is_empty()).then_some(project))
        });
    for value in listed {
        if !value.is_empty()
            && own_branch.as_ref() != Some(&value)
            && !choices.iter().any(|choice| choice.value == value)
        {
            choices.push(Choice {
                label: value.clone(),
                value,
            });
        }
    }
    for value in kept.iter().copied().filter(|value| !value.is_empty()) {
        if !choices.iter().any(|choice| choice.value == value) {
            choices.push(Choice {
                value: value.into(),
                label: format!("{value} (kept)"),
            });
        }
    }
    choices
}

fn task_base(
    ctx: &FormContext,
    value: String,
    project_index: usize,
    task: Option<&Task>,
) -> VerbField {
    let mut field = optional_choice("Base", &ctx.branches, value);
    field.choices[0].label = "Project's base".into();
    field.follows = Some(project_index);
    field.base_task = task.map(|task| task.id.clone());
    field
}

/// Offer configured profiles as explicit overrides. Preselect the predicted profile only when
/// known; otherwise a blank selection leaves dispatch to the engine.
fn profile(ctx: &FormContext) -> VerbField {
    if ctx.profiles.is_empty() {
        return text(
            "Profile",
            if ctx.profile_blockage.is_some() {
                "Explicit worker profile override"
            } else {
                "Worker profile; empty uses the resolved default"
            },
            ctx.profile.clone().unwrap_or_default(),
        );
    }
    let mut names = ctx.profiles.clone();
    if let Some(chosen) = &ctx.profile
        && !names.contains(chosen)
    {
        names.push(chosen.clone());
    }
    let mut choices: Vec<Choice> = names
        .into_iter()
        .map(|name| Choice {
            label: if ctx.profile.as_ref() == Some(&name) {
                format!("{name} · default")
            } else {
                name.clone()
            },
            value: name,
        })
        .collect();
    if ctx.profile.is_none() {
        choices.insert(
            0,
            Choice {
                value: String::new(),
                label: if ctx.profile_blockage.is_some() {
                    "No automatic profile"
                } else {
                    "Routing decides"
                }
                .into(),
            },
        );
    }
    VerbField {
        choices,
        ..text("Profile", "", ctx.profile.clone().unwrap_or_default())
    }
}

/// The verb's fields, prefilled from the task as the feed serves it and offering the choices
/// the served configuration names.
pub(super) fn fields(verb: Verb, task: Option<&Task>, ctx: &FormContext) -> Vec<VerbField> {
    let of = |value: Option<&String>| value.cloned().unwrap_or_default();
    match verb {
        Verb::Edit => vec![
            required(
                "Title",
                "Task title",
                task.map(|task| task.title.clone()).unwrap_or_default(),
            ),
            prose(
                "Body",
                "Markdown: Goal, Acceptance, Notes",
                task.map(|task| task.body.clone()).unwrap_or_default(),
            ),
            project(ctx, task.and_then(|task| task.project.as_ref())),
            pick(
                "Priority",
                &PRIORITIES,
                task.map_or("P2", |task| task.priority.as_str()),
            ),
            text(
                "Kind",
                "ui, bug, docs…; empty clears it",
                of(task.and_then(|task| task.kind.as_ref())),
            ),
            size(task),
            difficulty(task),
            tags(task, ctx),
            optional_choice(
                "Profile",
                &ctx.profiles,
                of(task.and_then(|task| task.profile.as_ref())),
            ),
            task_base(ctx, of(task.and_then(|task| task.base.as_ref())), 2, task),
            text(
                "Parent",
                "Parent task id",
                of(task.and_then(|task| task.parent.as_ref())),
            ),
            text(
                "Depends on",
                "Task ids, comma separated",
                task.map(|task| task.depends_on.join(", "))
                    .unwrap_or_default(),
            ),
        ],
        Verb::Comment => vec![required_prose("Comment", "Your comment", "")],
        Verb::Move => vec![pick(
            "Status",
            &STATUSES,
            task.map_or("backlog", |task| task.status.as_str()),
        )],
        Verb::Dispatch => vec![
            profile(ctx),
            text(
                "Base",
                "Repository default branch",
                ctx.base.clone().unwrap_or_default(),
            ),
            text(
                "ACP mode",
                "Mode ID; blank inherits profile or agent default",
                "",
            ),
            pick("Past capacity", &YES_NO, "no"),
        ],
        Verb::Reply => vec![required_prose("Reply", "What the worker should hear", "")],
        Verb::Done => vec![required_prose("Summary", "What changed", "")],
        Verb::Review => vec![text(
            "Reviewer profile",
            "Empty uses the project's reviewer",
            "",
        )],
        Verb::Verdict => vec![
            pick("Verdict", &VERDICTS, "approve"),
            prose("Notes", "Reviewer notes", ""),
        ],
        Verb::Changes => vec![required_prose("Notes", "What to change", "")],
        // The run's base, which the engine lands onto unless another existing branch is named;
        // the project's local branches are offered beside it.
        Verb::Approve => vec![VerbField {
            suggestions: ctx.branches.clone(),
            ..text(
                "Onto",
                "Branch to land onto; empty lands onto the run's base",
                ctx.landing.clone().unwrap_or_default(),
            )
        }],
        Verb::Retry => vec![
            text("Profile", "Worker profile; empty keeps the default", ""),
            pick("From base", &YES_NO, "no"),
            prose("Note", "Sent to the new run", ""),
        ],
        Verb::NewTask => vec![
            required("Title", "Task title", ""),
            prose("Body", "Markdown: Goal, Acceptance, Notes", ""),
            pick("Status", &NEW_STATUSES, "backlog"),
            project(ctx, None),
            pick("Priority", &PRIORITIES, "P2"),
            text("Kind", "ui, bug, docs…", ""),
            size(None),
            difficulty(None),
            tags(None, ctx),
            text("Parent", "Parent task id, for a plan's child", ""),
            text("Depends on", "Task ids, comma separated", ""),
            task_base(ctx, String::new(), 3, None),
        ],
        Verb::Gate | Verb::Stop | Verb::Drop | Verb::Reopen => Vec::new(),
    }
}

/// The verb and values of an operation with input, so a next step can open its composer.
fn next_values(op: &Op) -> Option<(Verb, Vec<String>)> {
    let text = |value: &Option<String>| value.clone().unwrap_or_default();
    Some(match op {
        Op::Comment { text: words, .. } => (Verb::Comment, vec![words.clone()]),
        Op::Reply { text: words, .. } => (Verb::Reply, vec![words.clone()]),
        Op::Done { summary, .. } => (Verb::Done, vec![summary.clone()]),
        Op::Changes { text: words, .. } => (Verb::Changes, vec![words.clone()]),
        Op::Dispatch {
            profile,
            base,
            acp_mode,
            ..
        } => (
            Verb::Dispatch,
            vec![text(profile), text(base), text(acp_mode)],
        ),
        Op::Review { profile, .. } => (Verb::Review, vec![text(profile)]),
        Op::Verdict { approve, notes, .. } => (
            Verb::Verdict,
            vec![VERDICTS[usize::from(!approve)].into(), text(notes)],
        ),
        Op::Retry {
            profile,
            fresh,
            note,
            ..
        } => (
            Verb::Retry,
            vec![
                text(profile),
                YES_NO[usize::from(*fresh)].into(),
                text(note),
            ],
        ),
        _ => return None,
    })
}

impl State {
    pub(super) fn start_verb(&mut self, record: Record, verb: Verb, feed: &Feed) -> Vec<Effect> {
        self.menu = None;
        let row = match &record {
            Record::Task(id) => crate::model::tasks::task_at(feed, id),
            Record::Workspace | Record::Session(_) => None,
        };
        let task = row.as_ref().map(|row| row.task());
        let ctx = FormContext::new(feed, task);
        let fields = fields(verb, task, &ctx);
        let notice = ctx
            .profile_blockage
            .filter(|_| verb == Verb::Dispatch)
            .map(|reason| format!("Default routing blocked: {reason}"));
        if fields.is_empty() {
            return match super::verb_build::op(&record, verb, &[], &[]) {
                Ok(op) => self.send(op, false, false),
                Err(reason) => vec![Effect::Toast(reason)],
            };
        }
        self.composer = Some(VerbComposer {
            title: verb.title(&record),
            initial: fields.iter().map(|field| field.value.clone()).collect(),
            fields,
            notice,
            error: None,
            submit_label: verb.submit_label().into(),
            record,
            verb,
            force: false,
            confirmed: false,
        });
        Vec::new()
    }

    /// Runs a refusal's or Blocked card's next step: at once when it carries all it needs,
    /// else in its composer with its values in place. `confirmed` when the press itself was the
    /// one local confirmation (a refusal sheet's forced entry, which lists what it skips).
    pub fn next(&mut self, next: &Next, confirmed: bool) -> Vec<Effect> {
        self.menu = None;
        let record = crate::model::act::target(&next.op)
            .map_or(Record::Workspace, |id| Record::Task(Id::new(id)));
        if let Some((verb, values)) = next_values(&next.op) {
            let mut fields = fields(verb, None, &FormContext::default());
            for (field, value) in fields.iter_mut().zip(&values) {
                field.value = value.clone();
            }
            if fields
                .iter()
                .any(|field| field.required && field.value.trim().is_empty())
            {
                self.composer = Some(VerbComposer {
                    title: verb.title(&record),
                    initial: values,
                    fields,
                    notice: None,
                    error: None,
                    submit_label: crate::model::act::label(&next.op, next.force),
                    record,
                    verb,
                    force: next.force,
                    confirmed,
                });
                return Vec::new();
            }
        }
        self.send(next.op.clone(), next.force, confirmed)
    }

    pub(super) fn submit_verb(&mut self, values: Vec<String>) -> Vec<Effect> {
        let Some(mut composer) = self.composer.take() else {
            return Vec::new();
        };
        let problem = if values.len() != composer.fields.len() {
            Some("The action's input fields changed; reopen the action.".to_owned())
        } else {
            composer
                .fields
                .iter()
                .zip(&values)
                .find(|(field, value)| field.required && value.trim().is_empty())
                .map(|(field, _)| format!("{} is required.", field.label))
        };
        for (field, value) in composer.fields.iter_mut().zip(&values) {
            field.value = value.clone();
        }
        let op = match problem {
            Some(problem) => Err(problem),
            None => {
                super::verb_build::op(&composer.record, composer.verb, &values, &composer.initial)
            }
        };
        match op {
            Ok(op) => {
                // Dispatch's last field is the owner's explicit choice to ignore the slot limits
                // (and unfinished dependencies); the confirm sheet then asks once.
                let past_capacity = composer.verb == Verb::Dispatch
                    && values
                        .get(PAST_CAPACITY)
                        .is_some_and(|value| value == "yes");
                self.send(op, composer.force || past_capacity, composer.confirmed)
            }
            Err(error) => {
                composer.error = Some(error);
                self.composer = Some(composer);
                Vec::new()
            }
        }
    }

    fn send(&mut self, op: Op, force: bool, confirmed: bool) -> Vec<Effect> {
        let mut act = Act::new(&mut self.ids, op, force);
        act.confirmed = confirmed;
        vec![Effect::Act(act)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatch_form_does_not_offer_a_default_when_the_daemon_blocks_routing() {
        use corral_protocol::rows::SettingsSnapshot;
        use corral_types::WorkerRoutePreview;
        use serde_json::json;

        let config = json!({
            "defaults": {"profile": "ordinary"},
            "profiles": {"ordinary": {"acp_mode": "native"}}
        });
        let mut feed = Feed {
            settings: Some(SettingsSnapshot {
                config: config.as_object().unwrap().clone(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let task = Task {
            id: "T-1".into(),
            status: Status::Ready,
            ..Default::default()
        };
        let mut row = crate::model::daemon::task_row(task.clone());
        let reason = "Choose exactly one routing label: general, ui";
        row.worker_route = Some(WorkerRoutePreview::Blocked {
            reason: reason.into(),
        });
        feed.board_received(1, vec![crate::model::daemon::Task::new(row)], &[], true);

        assert_eq!(FormContext::new(&feed, Some(&task)).profile, None);
        assert!(!crate::model::work::dispatch_needs_acp(
            &feed,
            &json!({"dispatch": {"id": "T-1"}}),
        ));
        let mut state = State::default();
        state.start_verb(Record::Task(Id::new("T-1")), Verb::Dispatch, &feed);
        let composer = state.composer.as_ref().unwrap();
        let field = &composer.fields[0];
        assert!(field.value.is_empty());
        assert!(composer.notice.as_deref().unwrap().contains(reason));
        assert!(
            field
                .choices
                .iter()
                .any(|choice| choice.value == "ordinary")
        );
        assert!(
            field
                .choices
                .iter()
                .all(|choice| !choice.label.ends_with(" · default"))
        );

        let mut selected = composer.initial.clone();
        selected[0] = "ordinary".into();
        assert!(matches!(
            state.submit_verb(selected).as_slice(),
            [Effect::Act(Act { op: Op::Dispatch { profile: Some(profile), .. }, .. })]
                if profile == "ordinary"
        ));
    }

    #[test]
    fn dispatch_form_forces_only_when_past_capacity_is_chosen() {
        let feed = Feed::default();
        let mut state = State::default();
        state.start_verb(Record::Task(Id::new("T-1")), Verb::Dispatch, &feed);
        let composer = state.composer.as_ref().unwrap();
        assert_eq!(composer.fields[PAST_CAPACITY].label, "Past capacity");
        let mut values = composer.initial.clone();
        assert!(matches!(
            state.submit_verb(values.clone()).as_slice(),
            [Effect::Act(act)] if !act.force
        ));

        state.start_verb(Record::Task(Id::new("T-1")), Verb::Dispatch, &feed);
        values[PAST_CAPACITY] = "yes".into();
        assert!(matches!(
            state.submit_verb(values).as_slice(),
            [Effect::Act(act)] if act.force && matches!(act.op, Op::Dispatch { .. })
        ));
    }

    #[test]
    fn edit_closed_task_prefills_saved_optional_fields() {
        use crate::model::daemon::{DetailCache, detail_key};
        use corral_protocol::detail::{ClosedPage, DetailBody, DetailRef};
        let task = Task {
            id: "T-1".into(),
            profile: Some("retired".into()),
            base: Some("old".into()),
            project: Some("site".into()),
            ..Task::default()
        };
        let target = DetailRef::Closed { before: None };
        let mut feed = Feed::default();
        feed.details.insert(
            detail_key(&target),
            DetailCache {
                transcript_seams: Default::default(),
                target,
                pages: vec![],
                loading: false,
                stale: false,
                error: None,
                merged: Some(DetailBody::Closed(ClosedPage {
                    total: Some(1),
                    rows: vec![task],
                    older: None,
                })),
            },
        );
        let mut state = State::default();
        state.start_verb(Record::Task(Id::new("T-1")), Verb::Edit, &feed);
        let composer = state.composer.unwrap();
        assert_eq!(composer.fields[2].value, "site");
        assert_eq!(composer.fields[8].value, "retired");
        assert_eq!(composer.fields[9].value, "old");
    }

    #[test]
    fn base_choices_follow_project_and_keep_prior_selection() {
        let mut feed = Feed::default();
        feed.projects.insert(
            "site".into(),
            corral_protocol::rows::ProjectRow {
                id: "site".into(),
                local_branches: Some(vec!["main".into(), "release".into()]),
                ..Default::default()
            },
        );
        let choices = base_choices(&feed, "site", None, &["old", "old", "main"]);
        assert_eq!(
            choices
                .iter()
                .map(|choice| choice.value.as_str())
                .collect::<Vec<_>>(),
            ["", "main", "release", "old"]
        );
        assert_eq!(base_choices(&feed, "", None, &["old"]).len(), 2);
        let project = feed.projects.get_mut("site").unwrap();
        project.effective = Some(corral_protocol::rows::EffectiveProjectSettings {
            branch_prefix: "work/".into(),
            ..Default::default()
        });
        project
            .local_branches
            .as_mut()
            .unwrap()
            .push("work/T-1".into());
        assert!(
            !base_choices(&feed, "site", Some("T-1"), &[])
                .iter()
                .any(|c| c.value == "work/T-1")
        );
        assert!(
            base_choices(&feed, "site", Some("T-1"), &["work/T-1"])
                .iter()
                .any(|c| c.value == "work/T-1")
        );
    }

    #[test]
    fn task_choices_retain_unavailable_values_and_allow_clearing() {
        let task = Task {
            profile: Some("retired".into()),
            base: Some("old-branch".into()),
            project: Some("old-project".into()),
            ..Task::default()
        };
        let ctx = FormContext {
            profiles: vec!["worker".into()],
            branches: vec!["main".into()],
            projects: vec!["site".into()],
            ..FormContext::default()
        };
        let edit_fields = fields(Verb::Edit, Some(&task), &ctx);
        for (index, saved, available) in [
            (2, "old-project", "site"),
            (8, "retired", "worker"),
            (9, "old-branch", "main"),
        ] {
            let field = &edit_fields[index];
            assert_eq!(field.value, saved);
            for value in ["", saved, available] {
                assert!(field.choices.iter().any(|choice| choice.value == value));
            }
        }
        assert!(
            !fields(Verb::NewTask, None, &FormContext::default())[3]
                .choices
                .is_empty()
        );
    }
}

/// Parses a status the Move picker offered.
pub(super) fn status(value: &str) -> Result<Status, String> {
    Status::parse(value.trim()).map_err(|error| error.to_string())
}
