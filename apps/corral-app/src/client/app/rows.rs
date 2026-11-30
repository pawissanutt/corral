use super::*;
use corral_protocol::rows::*;

/// A topic row's identity, as `RowsDelta.left` names it.
trait Keyed {
    fn key(&self) -> String;
}
impl Keyed for PlanRow {
    fn key(&self) -> String {
        self.parent.id.clone()
    }
}
impl Keyed for ProjectRow {
    fn key(&self) -> String {
        self.id.clone()
    }
}
impl Keyed for corral_types::SystemRow {
    fn key(&self) -> String {
        self.project.clone()
    }
}
impl Keyed for AgentRow {
    fn key(&self) -> String {
        format!("{}_{}", self.run.task, self.run.id)
    }
}
impl Keyed for AssistantRow {
    fn key(&self) -> String {
        self.id.clone()
    }
}
fn apply<T: Keyed + PartialEq>(
    map: &mut BTreeMap<Id, T>,
    rows: Vec<T>,
    left: Vec<String>,
    replacement: bool,
) -> BTreeSet<String> {
    let mut changed = BTreeSet::new();
    let keyed: Vec<(String, T)> = rows.into_iter().map(|row| (row.key(), row)).collect();
    if replacement {
        let next: BTreeSet<_> = keyed.iter().map(|(key, _)| key.as_str()).collect();
        changed.extend(
            map.keys()
                .filter(|key| !next.contains(key.as_str()))
                .map(ToString::to_string),
        );
        map.clear();
    }
    for (key, row) in keyed {
        if map.get(key.as_str()) != Some(&row) {
            changed.insert(key.clone());
        }
        map.insert(Id::from(key), row);
    }
    for id in left {
        if map.remove(id.as_str()).is_some() {
            changed.insert(id);
        }
    }
    changed
}
impl AppState {
    #[cfg(test)]
    pub(super) fn rows(
        &mut self,
        feed: Signal<Feed>,
        delta: SubDelta,
        replacement: bool,
    ) -> Result<Vec<Outgoing>, String> {
        self.rows_from(feed, delta, replacement, None)
    }

    /// `rows` with the Tasks subscription the core tagged the batch with (`client::walks`).
    pub(super) fn rows_from(
        &mut self,
        feed: Signal<Feed>,
        delta: SubDelta,
        replacement: bool,
        subscription: Option<u64>,
    ) -> Result<Vec<Outgoing>, String> {
        let mut changed = BTreeSet::new();
        let mut scope_key = None;
        let mut parts = BTreeSet::new();
        let topic = match delta {
            SubDelta::Tasks { delta } => {
                let batch = (delta.epoch, subscription);
                return Ok(self.tasks(feed, batch, delta.rows, delta.left, replacement));
            }
            SubDelta::Plans { delta } => {
                feed.update(|feed| {
                    changed = apply(&mut feed.plans, delta.rows, delta.left, replacement)
                });
                Topic::Plans
            }
            SubDelta::Projects { delta } => {
                feed.update(|feed| {
                    changed = apply(&mut feed.projects, delta.rows, delta.left, replacement)
                });
                Topic::Projects
            }
            SubDelta::System { delta } => {
                feed.update(|feed| {
                    changed = apply(&mut feed.systems, delta.rows, delta.left, replacement)
                });
                Topic::System
            }
            SubDelta::Agents { delta } => {
                feed.update(|feed| {
                    changed = apply(&mut feed.agents, delta.rows, delta.left, replacement)
                });
                Topic::Agents
            }
            SubDelta::Assistant { mut delta } => {
                feed.update(|feed| {
                    // A snapshot prepared before the End receipt cannot reopen that thread.
                    for row in &mut delta.rows {
                        if row.state != AssistantState::Ended
                            && let Some(ended) =
                                feed.assistants.get(row.id.as_str()).filter(|old| {
                                    old.kind != AssistantKind::Build
                                        && old.state == AssistantState::Ended
                                })
                        {
                            *row = ended.clone();
                        }
                    }
                    changed = apply(&mut feed.assistants, delta.rows, delta.left, replacement);
                    feed.forget_ended_quick();
                });
                self.retire_quick_readers(feed);
                Topic::Assistant
            }
            // Single-row topics: the last row of a complete page is the current snapshot.
            SubDelta::Usage { delta } => {
                feed.update(|feed| {
                    if let Some(row) = delta.rows.into_iter().last() {
                        feed.usage = Some(row);
                    }
                });
                Topic::Usage
            }
            SubDelta::Settings { delta } => {
                feed.update(|feed| {
                    if let Some(row) = delta.rows.into_iter().last() {
                        feed.settings = Some(row);
                    }
                });
                Topic::Settings
            }
            SubDelta::Host { delta } => {
                feed.update(|feed| {
                    if let Some(row) = delta.rows.into_iter().last() {
                        crate::model::host::receive(feed, row);
                    }
                });
                Topic::Host
            }
            SubDelta::Session {
                scope,
                generation,
                events,
                gap,
                fleet,
                state,
                transcript,
                more,
                ..
            } => {
                if !self.session_scopes.contains_key(&scope) {
                    return Ok(vec![]);
                }
                scope_key = Some(scope.clone());
                // Without the capability nothing is said about children or the host's state,
                // whatever the page holds.
                let fleet =
                    fleet.filter(|_| feed.with_untracked(|feed| feed.capable(SESSION_FLEET_V1)));
                let state =
                    state.filter(|_| feed.with_untracked(|feed| feed.capable(SESSION_STATE_V1)));
                let reset = gap.is_some();
                // A page of transcript operations alone may have had no room for the fleet:
                // it says nothing about it. A change to the fleet comes with its event.
                let keeps_fleet =
                    fleet.is_none() && !reset && events.is_empty() && !transcript.is_empty();
                let target = DetailRef::Session { id: scope.clone() };
                let mut transcript_changed = false;
                feed.update(|feed| {
                    if feed.capable(SESSION_TRANSCRIPT_V1) {
                        let key = detail_key(&target);
                        let has_ops = transcript
                            .iter()
                            .any(|op| !matches!(op, TranscriptOp::Other));
                        if has_ops || feed.details.contains_key(&key) {
                            transcript_changed = transcript.iter().any(|op| {
                                matches!(
                                    op,
                                    TranscriptOp::Reset { .. }
                                        | TranscriptOp::Put { .. }
                                        | TranscriptOp::Drop { .. }
                                )
                            });
                            let cache = feed.details.entry(key).or_insert_with(|| DetailCache {
                                target: target.clone(),
                                pages: Vec::new(),
                                loading: false,
                                stale: false,
                                error: None,
                                merged: None,
                                transcript_seams: Default::default(),
                            });
                            crate::model::session::transcript::mirror::apply(
                                cache, transcript, more,
                            );
                        }
                    }
                    let live = feed.live.entry(Id::from(&scope)).or_default();
                    let before = live.parts.clone();
                    let generation_changed = live.generation != generation;
                    if scope == QUICK_THREAD && generation.is_none() && !reset {
                        // Empty quick scope, not an unchanged state on an existing host.
                        live.clear_host();
                    } else {
                        live.apply_page(generation, events, reset);
                        if !keeps_fleet {
                            live.replace_fleet(fleet);
                        }
                        live.replace_state(state);
                    }
                    // After a gap or a new generation no part event can be trusted to have
                    // arrived, so every part is read again.
                    parts = if reset || generation_changed {
                        super::details::PART_NAMES
                            .iter()
                            .map(|part| (*part).to_owned())
                            .collect()
                    } else {
                        live.parts
                            .iter()
                            .filter(|(part, count)| before.get(*part) != Some(*count))
                            .map(|(part, _)| part.clone())
                            .collect()
                    };
                });
                if transcript_changed {
                    self.touch_detail(feed, &target);
                }
                self.touch_session(feed, &scope);
                Topic::Session
            }
            SubDelta::Terminal {
                scope,
                snapshot,
                error,
                ..
            } => {
                if self.terminal_scopes.contains_key(&scope) {
                    self.terminal_capture(feed, scope, snapshot, error);
                }
                return Ok(vec![]);
            }
            _ => return Ok(vec![]),
        };
        feed.update(|feed| {
            feed.topics.insert(
                topic_key(topic, scope_key.as_deref()),
                TopicState {
                    loading: false,
                    stale: false,
                    error: None,
                },
            );
            feed.synced = Some(feed.clock.clone());
        });
        let mut outgoing = self.invalidate(feed, topic, &changed);
        if let Some(scope) = scope_key.as_deref().filter(|_| !parts.is_empty()) {
            outgoing.extend(self.session_parts(feed, scope, &parts));
        }
        self.trim_retained(feed);
        Ok(outgoing)
    }
    pub(super) fn tasks(
        &mut self,
        feed: Signal<Feed>,
        (epoch, subscription): (u64, Option<u64>),
        rows: Vec<TaskRow>,
        left: Vec<String>,
        replacement: bool,
    ) -> Vec<Outgoing> {
        let mut changed: BTreeSet<String> = left.iter().cloned().collect();
        feed.with_untracked(|feed| {
            for row in &rows {
                if feed
                    .board
                    .task(&row.task.id)
                    .is_none_or(|old| old.row != *row)
                {
                    changed.insert(row.task.id.clone());
                }
            }
            if replacement {
                let next: BTreeSet<_> = rows.iter().map(|row| row.task.id.as_str()).collect();
                changed.extend(
                    feed.board
                        .tasks()
                        .iter()
                        .filter(|task| !next.contains(task.id.as_str()))
                        .map(|task| task.id.to_string()),
                );
            }
        });
        feed.update(|feed| {
            feed.board_received(
                epoch,
                rows.into_iter()
                    .map(crate::model::daemon::Task::new)
                    .collect(),
                &left,
                replacement,
            );
            if let Some(subscription) = subscription {
                feed.board.subscription = subscription;
            }
            feed.board.batches = feed.board.batches.wrapping_add(1);
            feed.topics
                .insert(topic_key(Topic::Tasks, None), TopicState::default());
        });
        self.invalidate(feed, Topic::Tasks, &changed)
    }
    fn invalidate(
        &mut self,
        feed: Signal<Feed>,
        topic: Topic,
        changed: &BTreeSet<String>,
    ) -> Vec<Outgoing> {
        let targets = feed.with_untracked(|feed| {
            feed.details
                .values()
                .filter(|cache| {
                    if topic == Topic::Assistant && quick_metadata_due(feed, cache) {
                        return true;
                    }
                    !matches!(&cache.target, DetailRef::Session { id }
                        if feed.capable(SESSION_TRANSCRIPT_V1)
                            && self.session_scopes.contains_key(id)
                            && cache.transcript_seams.mirror.active
                            && !cache.stale)
                        && !matches!(&cache.target, DetailRef::Terminal { id }
                        if self.terminal_scopes.contains_key(id)
                            && feed.capable(STREAM_TERMINAL_V1))
                        && (affected(&cache.target, topic, changed)
                            || (cache.stale
                                && !cache.loading
                                && topic_affects(&cache.target, topic)))
                })
                .map(|cache| cache.target.clone())
                .collect::<Vec<_>>()
        });
        let mut outgoing = vec![];
        for target in targets {
            outgoing.extend(self.detail_request(
                feed,
                requests::new_id(),
                self.retained.selected(target),
            ));
        }
        outgoing
    }
}

/// A new Quick chat needs its own metadata. Stream operations can already carry
/// its messages, but do not carry the resolved scope or detail host status.
pub(super) fn quick_metadata_due(feed: &Feed, cache: &DetailCache) -> bool {
    matches!(&cache.target, DetailRef::Session { id } if id == QUICK_THREAD)
        && crate::model::assistant::row(feed, QUICK_THREAD).is_some_and(|quick| {
            !matches!(cache.body(), Some(DetailBody::Session(page))
                if page.id == quick.id && !quick_host_started(quick, page))
        })
}

/// Quick can allocate an id before its host is started. A served cold page is not
/// the metadata of the live chat, even though the id already agrees.
pub(super) fn quick_host_started(row: &AssistantRow, page: &wire::detail::SessionPage) -> bool {
    use wire::{detail::HostPresence, rows::AssistantLocation};
    page.host == HostPresence::NotRunning
        && matches!(
            row.live_in,
            AssistantLocation::Daemon | AssistantLocation::Pane
        )
}

fn affected(target: &DetailRef, topic: Topic, changed: &BTreeSet<String>) -> bool {
    match target {
        DetailRef::Closed { .. } | DetailRef::Artifacts { .. } => topic == Topic::Tasks,
        // A task move can withdraw sources, and an Inbox placement makes both Documents and
        // the project's Inbox counter change in one transaction (including on another device).
        DetailRef::Documents { project } | DetailRef::Document { project, .. } => {
            topic == Topic::Tasks || (topic == Topic::Projects && changed.contains(project))
        }
        // Any change to a project's items moves its row (`InboxCount.changed`); a block or
        // its answer moves the task; a chat's or build's question card moves its row.
        DetailRef::Inbox { .. } => {
            matches!(topic, Topic::Tasks | Topic::Projects | Topic::Assistant)
        }
        DetailRef::Task { id } => topic == Topic::Tasks && changed.contains(id),
        DetailRef::Plan { id } => {
            matches!(topic, Topic::Plans | Topic::Tasks) && changed.contains(id)
        }
        DetailRef::Review { task } | DetailRef::ReviewFile { task, .. } => {
            topic == Topic::Tasks && changed.contains(task)
        }
        DetailRef::Session { id } | DetailRef::Terminal { id } => {
            matches!(topic, Topic::Agents | Topic::Assistant) && changed.contains(id)
        }
        DetailRef::Timeline { .. } | DetailRef::Burnup { .. } => {
            matches!(topic, Topic::Tasks | Topic::Plans | Topic::Agents)
        }
        DetailRef::UsageSeries { .. } => matches!(topic, Topic::Usage | Topic::Settings),
        // A project's row moves its revision whenever any of its map's details changes.
        DetailRef::SystemMap { project, .. }
        | DetailRef::SystemRuntime { project }
        | DetailRef::SystemData { project, .. }
        | DetailRef::SystemLenses { project }
        | DetailRef::SystemLens { project, .. } => {
            topic == Topic::System && changed.contains(project)
        }
        // The impact's facts land on the project's row, which this target does not name.
        DetailRef::SystemReview { task, .. } => {
            topic == Topic::System || (topic == Topic::Tasks && changed.contains(task))
        }
        _ => false,
    }
}

pub(super) fn topic_affects(target: &DetailRef, topic: Topic) -> bool {
    match target {
        DetailRef::Closed { .. } | DetailRef::Artifacts { .. } => topic == Topic::Tasks,
        DetailRef::Documents { .. } | DetailRef::Document { .. } => {
            matches!(topic, Topic::Tasks | Topic::Projects)
        }
        DetailRef::Inbox { .. } => {
            matches!(topic, Topic::Tasks | Topic::Projects | Topic::Assistant)
        }
        DetailRef::Task { .. } | DetailRef::Review { .. } | DetailRef::ReviewFile { .. } => {
            topic == Topic::Tasks
        }
        DetailRef::Plan { .. } => matches!(topic, Topic::Plans | Topic::Tasks),
        DetailRef::Session { .. } | DetailRef::Terminal { .. } => {
            matches!(topic, Topic::Agents | Topic::Assistant)
        }
        DetailRef::Timeline { .. } | DetailRef::Burnup { .. } => {
            matches!(topic, Topic::Tasks | Topic::Plans | Topic::Agents)
        }
        DetailRef::UsageSeries { .. } => matches!(topic, Topic::Usage | Topic::Settings),
        DetailRef::SystemMap { .. }
        | DetailRef::SystemRuntime { .. }
        | DetailRef::SystemData { .. }
        | DetailRef::SystemLenses { .. }
        | DetailRef::SystemLens { .. } => topic == Topic::System,
        DetailRef::SystemReview { .. } => matches!(topic, Topic::System | Topic::Tasks),
        _ => false,
    }
}

#[cfg(test)]
mod usage_invalidation_tests {
    use super::*;

    #[test]
    fn settings_changes_invalidate_grouped_usage_even_when_totals_match() {
        let target = DetailRef::UsageSeries {
            from: "2026-01-01".into(),
            to: "2026-01-02".into(),
            by: Some(corral_types::UsageBy::Model),
            utc_offset_minutes: 0,
            time_zone: None,
        };
        assert!(topic_affects(&target, Topic::Settings));
        assert!(affected(&target, Topic::Settings, &BTreeSet::new()));
    }

    /// A held Documents tree or document stayed current across task changes, so a source whose
    /// task moved to another project kept opening from it.
    #[test]
    fn a_task_change_rereads_held_documents() {
        let changed = BTreeSet::from(["T-1".to_owned()]);
        for target in [
            DetailRef::Documents {
                project: "corral".into(),
            },
            DetailRef::Document {
                project: "corral".into(),
                id: "D-1".into(),
            },
        ] {
            assert!(affected(&target, Topic::Tasks, &changed));
            assert!(topic_affects(&target, Topic::Tasks));
        }
    }

    #[test]
    fn a_project_inbox_change_rereads_only_its_held_documents() {
        let changed = BTreeSet::from(["corral".to_owned()]);
        for target in [
            DetailRef::Documents {
                project: "corral".into(),
            },
            DetailRef::Document {
                project: "corral".into(),
                id: "D-1".into(),
            },
        ] {
            assert!(topic_affects(&target, Topic::Projects));
            assert!(affected(&target, Topic::Projects, &changed));
            assert!(!affected(
                &target,
                Topic::Projects,
                &BTreeSet::from(["other".into()])
            ));
        }
    }

    /// A Runtime view first read while its project's facts were building kept that answer:
    /// the project's System row moving (building to ready, a new head) must read it again, and
    /// so must a stale copy after a reconnect.
    #[test]
    fn a_project_system_update_rereads_its_runtime() {
        let target = DetailRef::SystemRuntime {
            project: "corral".into(),
        };
        let changed = BTreeSet::from(["corral".to_owned()]);
        assert!(affected(&target, Topic::System, &changed));
        assert!(!affected(
            &target,
            Topic::System,
            &BTreeSet::from(["site".to_owned()])
        ));
        assert!(topic_affects(&target, Topic::System));
    }
}

#[cfg(test)]
#[path = "fleet_tests.rs"]
mod fleet_tests;
