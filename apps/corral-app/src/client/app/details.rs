use super::*;

const MAX_PAGES: usize = 256;
pub(super) use crate::model::session::transcript::mirror::MAX_BYTES as MAX_DETAIL_BYTES;
/// Bytes of a text artifact's pages the preview reads before it stops at the head; the rest is
/// had through a download. Binary content reads up to the device's bound, so an image within it
/// still draws whole.
const ARTIFACT_TEXT_PREVIEW: usize = 64 * 1024;
/// How many times in a row a detail that changed between two of its pages is read again from
/// its first page before it is reported stale with the conflict.
const MAX_RESTARTS: u8 = 3;
const CHANGED: &str =
    "Detail changed while its pages were loading; refresh to fetch a current snapshot.";

mod parts;
pub(super) mod transcript;
mod walked;

pub(super) use parts::PART_NAMES;
use walked::{merge_pages, walked};

impl AppState {
    pub(super) fn detail_request(
        &mut self,
        feed: Signal<Feed>,
        id: String,
        request: DetailGet,
    ) -> Vec<Outgoing> {
        self.request_detail(feed, id, request, false)
    }

    pub(super) fn transcript_reading(&mut self, feed: Signal<Feed>, scope: String, active: bool) {
        if active {
            let count = self.transcript_readers.entry(scope).or_default();
            *count = count.saturating_add(1);
        } else if let Some(count) = self.transcript_readers.get_mut(&scope) {
            *count -= 1;
            if *count == 0 {
                self.transcript_readers.remove(&scope);
                self.release_shared_depth(feed, &scope);
                self.trim_retained(feed);
            }
        }
    }

    fn release_shared_depth(&mut self, feed: Signal<Feed>, scope: &str) {
        let target = DetailRef::Session {
            id: scope.to_owned(),
        };
        let key = detail_key(&target);
        let changed = feed.with_untracked(|f| {
            f.details.get(&key).is_some_and(|c| {
                !(f.capable(SESSION_TRANSCRIPT_V1) && c.transcript_seams.mirror.active)
                    && c.pages.len() > 1
                    && !c.loading
                    && c.error.is_none()
            })
        });
        if !changed {
            return;
        }
        feed.update(|f| {
            if let Some(cache) = f.details.get_mut(&key) {
                cache.pages.truncate(1);
                cache.merged = cache.pages.first().and_then(|p| p.body.clone());
                cache.transcript_seams = Default::default();
            }
        });
        self.transcript_auto_depth.remove(&key);
        self.touch_detail(feed, &target);
    }

    pub(super) fn transcript_tail(&mut self, feed: Signal<Feed>, scope: String) -> Vec<Outgoing> {
        if !self.ready || self.shared_transcript_reading(&scope) {
            return vec![];
        }
        self.release_shared_depth(feed, &scope);
        let target = DetailRef::Session { id: scope };
        let key = detail_key(&target);
        let blocked = feed.with_untracked(|feed| {
            feed.details.get(&key).is_some_and(|cache| {
                cache
                    .error
                    .as_ref()
                    .is_some_and(|error| error.code == transcript::HISTORY_CHANGED)
            })
        });
        if !blocked {
            return vec![];
        }
        // Use the normal refresh path, not the explicit latest override: a view could
        // start reading again between now and its reply.
        self.detail_request(feed, requests::new_id(), self.retained.selected(target))
    }

    pub(super) fn latest_transcript(
        &mut self,
        feed: Signal<Feed>,
        session: String,
    ) -> Vec<Outgoing> {
        self.request_detail(
            feed,
            requests::new_id(),
            DetailGet {
                target: DetailRef::Session { id: session },
                etag: None,
                page: None,
            },
            true,
        )
    }

    fn request_detail(
        &mut self,
        feed: Signal<Feed>,
        id: String,
        request: DetailGet,
        latest_only: bool,
    ) -> Vec<Outgoing> {
        let mut request = match request {
            DetailGet {
                target: DetailRef::SessionFileChunk { .. },
                ..
            } => return vec![],
            DetailGet {
                target: DetailRef::SessionItem { id, token },
                ..
            } => {
                return self.session_item(feed, id, token);
            }
            request => request,
        };
        let key = detail_key(&request.target);
        // The finder's list is walked: each page is asked for as the owner reaches it and adds
        // to those before, rather than all of them being fetched and merged up front.
        let walked = walked(&request.target);
        let session = matches!(request.target, DetailRef::Session { .. });
        if matches!(request.target, DetailRef::SessionFileSearch { .. })
            && feed.with_untracked(|feed| {
                feed.file_search_loading() || feed.detail(&request.target).is_some()
            })
        {
            // The popup asks for an absent result once the current scan settles. A
            // duplicate request queued before the result arrived must not scan again.
            return vec![];
        }
        if session
            && (self.detail_latest.contains(&key)
                || (!latest_only && self.detail_inflight.contains_key(&key)))
        {
            // Background rereads must not race each other or the owner's explicit return.
            return vec![];
        }
        if session && let Some(cursor) = request.page.as_deref() {
            let current = feed.with_untracked(|feed| {
                feed.details.get(&key).is_some_and(|cache| {
                    !cache.loading
                        && !cache.error.as_ref().is_some_and(|error| error.code == transcript::HISTORY_CHANGED)
                        && matches!(cache.body(), Some(DetailBody::Session(page)) if page.older.as_deref() == Some(cursor))
                })
            });
            if !current {
                return vec![];
            }
        }
        // A further page is asked for only from the end of the held window, once.
        if walked::windowed(&request.target)
            && let Some(cursor) = request.page.as_deref()
        {
            let current = feed.with_untracked(|feed| {
                feed.details.get(&key).is_some_and(|cache| {
                    !cache.loading
                        && cache.error.is_none()
                        && cache.pages.last().and_then(|page| page.next.as_deref()) == Some(cursor)
                })
            });
            if !current {
                return vec![];
            }
        }
        if !latest_only && (walked || session) && request.page.is_none() && request.etag.is_none() {
            // Validate the newest held page, not the cursor of a previously read page.
            request.etag = feed.with_untracked(|feed| {
                feed.details
                    .get(&key)
                    .filter(|cache| cache.merged.is_some() && (session || cache.error.is_none()))
                    .and_then(|cache| cache.pages.first())
                    .map(|page| page.etag.clone())
            });
        }
        // A new page retires its list's siblings. A new mention query retires older
        // searches in this composer, without disturbing another session's composer.
        let paged = walked || matches!(&request.target, DetailRef::Closed { .. });
        let search = match &request.target {
            DetailRef::SessionFileSearch { id, .. } => Some(id),
            _ => None,
        };
        let mut retired = if paged || search.is_some() {
            let list = std::mem::discriminant(&request.target);
            feed.with_untracked(|feed| {
                feed.details
                    .iter()
                    .filter(|(cached_key, cache)| {
                        cached_key.as_str() != key.as_str()
                            && match &cache.target {
                                DetailRef::SessionFileSearch { id, .. } => search == Some(id),
                                other => paged && std::mem::discriminant(other) == list,
                            }
                    })
                    .map(|(cached_key, _)| (cached_key.clone(), None))
                    .collect::<Vec<_>>()
            })
        } else {
            Vec::new()
        };
        for (retired_key, retired_id) in &mut retired {
            *retired_id = self.detail_inflight.remove(retired_key);
            self.evict_detail(feed, retired_key);
        }
        feed.update(|feed| {
            for (_, retired_id) in &retired {
                if let Some(operation) = retired_id
                    .as_ref()
                    .and_then(|id| feed.operations.get_mut(id.as_str()))
                {
                    operation.loading = false;
                    operation.value = None;
                    operation.error = Some(ClientError {
                        code: "superseded".into(),
                        message: "A newer page or search replaced this detail request.".into(),
                    });
                }
            }
            let cache = feed
                .details
                .entry(key.clone())
                .or_insert_with(|| DetailCache {
                    transcript_seams: Default::default(),
                    target: request.target.clone(),
                    pages: vec![],
                    loading: false,
                    stale: true,
                    error: None,
                    merged: None,
                });
            cache.loading = self.ready;
            cache.stale = true;
            let keep_recovery = cache.error.as_ref().is_some_and(|error| {
                error.code == transcript::HISTORY_CHANGED
                    || (latest_only && error.code == "conflict")
                    || matches!(request.target, DetailRef::GateAttempt { .. })
            });
            if !keep_recovery {
                cache.error = (!self.ready).then(offline);
            }
        });
        // Refresh from the newest page, not from the page the owner last walked to.
        let remembered = DetailGet {
            page: request.page.clone().filter(|_| !walked && !session),
            ..request.clone()
        };
        self.retained.select(&remembered, &id);
        if !self.ready {
            self.touch_detail(feed, &request.target);
            self.trim_retained(feed);
            return vec![];
        }
        if let DetailRef::Session { id } = &request.target {
            if request.page.is_none()
                && let Some(reread) =
                    feed.with_untracked(|feed| feed.live.get(id.as_str()).map(|live| live.reread))
            {
                self.detail_reread.insert(key.clone(), reread);
            } else {
                self.detail_reread.remove(&key);
            }
        }
        // Only the latest request for a stable selector can publish its pages.
        if let Some(previous) = self.detail_inflight.insert(key.clone(), id.clone()) {
            feed.update(|feed| {
                if let Some(operation) = feed.operations.get_mut(previous.as_str()) {
                    operation.loading = false;
                    operation.error = Some(ClientError {
                        code: "superseded".into(),
                        message: "A newer fetch replaced this detail request.".into(),
                    });
                }
            });
        }
        if latest_only {
            self.detail_latest.insert(key.clone());
        }
        self.detail_pages.insert(key.clone(), vec![]);
        self.detail_restarts.remove(&key);
        self.detail_bytes.insert(key.clone(), 0);
        let target = request.target.clone();
        let outgoing = self.operation(feed, id.clone(), DETAIL_GET, value(request));
        self.touch_detail(feed, &target);
        self.trim_retained(feed);
        if self.detail_inflight.get(&key) == Some(&id) {
            outgoing
        } else {
            vec![]
        }
    }
    pub(super) fn detail_reply(
        &mut self,
        feed: Signal<Feed>,
        tag: Option<String>,
        params: Value,
        outcome: Result<Value, (corral_protocol::rpc::ErrorCode, String)>,
    ) -> Result<Vec<Outgoing>, String> {
        let request: DetailGet = decode(params)?;
        if matches!(&request.target, DetailRef::SessionFileChunk { .. }) {
            return Ok(vec![]);
        }
        if let DetailRef::SessionItem { id, token } = &request.target {
            return self.session_item_reply(feed, tag, id, token, outcome);
        }
        let key = detail_key(&request.target);
        let Some(id) = tag else {
            return Err("detail reply has no correlation identity".into());
        };
        if id.starts_with(transcript_window::PREFIX) {
            return Ok(self.reader_reply(feed, &id, request, outcome));
        }
        if self.detail_inflight.get(&key) != Some(&id)
            || self.discard_released_search_reply(feed, &key)
        {
            return Ok(vec![]);
        }
        if let DetailRef::Session { id: scope } = &request.target {
            let quick_history = scope == QUICK_THREAD && request.page.is_some();
            let target = request.target.clone();
            let mut outgoing = self.transcript_reply(feed, &key, id, request, outcome);
            if !self.detail_inflight.contains_key(&key) {
                let deferred = self.transcript_deferred.remove(&key);
                // A running Assistant row can arrive while Older owns the request slot.
                // Recheck after publishing the history page so the refresh does not race it.
                let quick_metadata = quick_history
                    && feed.with_untracked(|f| {
                        f.detail(&target)
                            .is_some_and(|cache| rows::quick_metadata_due(f, cache))
                    });
                if deferred || quick_metadata {
                    outgoing.extend(self.refresh_transcript_part(feed, target));
                }
            }
            return Ok(outgoing);
        }
        let page: DetailReply = match outcome {
            Ok(value) => decode(value)?,
            Err((code, message)) => {
                // A continuation of a detail that changed since its first page starts again.
                if code == corral_protocol::rpc::ErrorCode::Conflict
                    && request.page.is_some()
                    && !walked(&request.target)
                {
                    return Ok(self.restart_detail(feed, &key, id, request.target, message));
                }
                let error = ClientError {
                    code: value(code).as_str().unwrap_or("unknown").into(),
                    message,
                };
                self.detail_failed(feed, &key, &id, error);
                return Ok(vec![]);
            }
        };
        if matches!(&page.body, Some(DetailBody::SessionFileChunk(_))) {
            self.detail_failed(
                feed,
                &key,
                &id,
                ClientError {
                    code: "invalid_reply".into(),
                    message: "Unexpected HTML snapshot chunk in a detail read.".into(),
                },
            );
            return Ok(vec![]);
        }
        if walked(&request.target) {
            return Ok(self.walked_reply(feed, id, key, request, page));
        }
        let changed = self
            .detail_pages
            .get(&key)
            .and_then(|pages| pages.first())
            .is_some_and(|first| first.etag != page.etag);
        if changed {
            return Ok(self.restart_detail(feed, &key, id, request.target, CHANGED.into()));
        }
        let pages = self.detail_pages.entry(key.clone()).or_default();
        if page.body.is_none() {
            if !pages.is_empty() || request.page.is_some() {
                return Err("daemon returned not-modified inside a detail continuation".into());
            }
            self.detail_unchanged(feed, &key, &id, &request.target, page)?;
            return Ok(vec![]);
        }
        let next = page.next.clone();
        let held = self.detail_pages.get(&key).map_or(0, Vec::len);
        // An artifact past the device's bound shows the pages held so far, still marked
        // truncated, rather than nothing; the finder's stops sooner, at the preview's head.
        let artifact = matches!(
            request.target,
            DetailRef::Artifact { .. } | DetailRef::DocumentSource { .. }
        );
        if !self.count_detail_page(&key, &page, held) {
            if artifact && held > 0 {
                let pages = self.detail_pages.remove(&key).unwrap_or_default();
                self.detail_restarts.remove(&key);
                self.publish(feed, &key, &id, &request.target, pages);
            } else {
                self.too_large(feed, &key, &id);
            }
            return Ok(vec![]);
        }
        let text = matches!(&page.body, Some(DetailBody::Artifact(part)) if part.encoding == ArtifactEncoding::Text);
        let pages = self.detail_pages.entry(key.clone()).or_default();
        pages.push(page);
        let previewed = self.artifact_heads.contains(&key)
            && text
            && self.detail_bytes.get(&key).copied().unwrap_or_default() >= ARTIFACT_TEXT_PREVIEW;
        if let Some(next) = next.filter(|_| !previewed) {
            self.touch_detail(feed, &request.target);
            self.trim_retained(feed);
            if self.detail_inflight.get(&key) != Some(&id) {
                return Ok(vec![]);
            }
            return Ok(vec![out(
                DETAIL_GET,
                value(DetailGet {
                    target: request.target,
                    etag: None,
                    page: Some(next),
                }),
                Some(id),
            )]);
        }
        let pages = self.detail_pages.remove(&key).unwrap_or_default();
        self.detail_restarts.remove(&key);
        self.publish(feed, &key, &id, &request.target, pages);
        Ok(vec![])
    }

    fn detail_unchanged(
        &mut self,
        feed: Signal<Feed>,
        key: &str,
        id: &str,
        target: &DetailRef,
        page: DetailReply,
    ) -> Result<(), String> {
        let valid = feed.with_untracked(|feed| {
            feed.details.get(key).is_some_and(|cache| {
                cache.merged.is_some()
                    && cache.pages.first().is_some_and(|old| old.etag == page.etag)
            })
        });
        if !valid {
            return Err("daemon returned not-modified without a matching cached detail".into());
        }
        let reread = self.detail_reread.remove(key);
        feed.update(|feed| {
            feed.settle_session(target, reread);
            if let Some(cache) = feed.details.get_mut(key) {
                cache.loading = false;
                cache.stale = false;
                cache.error = None;
                if let Some(first) = cache.pages.first_mut() {
                    first.as_of = page.as_of.clone();
                    first.seq = page.seq;
                }
            }
            if let Some(operation) = feed.operations.get_mut(id) {
                operation.loading = false;
                operation.value = Some(value(page));
                operation.error = None;
            }
        });
        self.detail_pages.remove(key);
        self.detail_restarts.remove(key);
        self.detail_inflight.remove(key);
        self.detail_latest.remove(key);
        self.detail_bytes.remove(key);
        self.touch_detail(feed, target);
        self.trim_retained(feed);
        Ok(())
    }

    /// A detail that changed between two of its pages is read again from its first page under
    /// the same request, at most `MAX_RESTARTS` times in a row; then it is stale with `message`.
    fn restart_detail(
        &mut self,
        feed: Signal<Feed>,
        key: &str,
        id: String,
        target: DetailRef,
        message: String,
    ) -> Vec<Outgoing> {
        let restarts = self.detail_restarts.entry(key.to_owned()).or_default();
        if *restarts >= MAX_RESTARTS {
            let error = ClientError {
                code: "conflict".into(),
                message,
            };
            self.detail_failed(feed, key, &id, error);
            return vec![];
        }
        *restarts += 1;
        self.detail_pages.insert(key.to_owned(), vec![]);
        self.detail_bytes.insert(key.to_owned(), 0);
        vec![out(
            DETAIL_GET,
            value(DetailGet {
                target,
                etag: None,
                page: None,
            }),
            Some(id),
        )]
    }

    /// Adds `page` to the bytes the request has fetched, after the `held` pages before it; once
    /// over this device's bound the request fails instead.
    fn over_budget(
        &mut self,
        feed: Signal<Feed>,
        key: &str,
        id: &str,
        page: &DetailReply,
        held: usize,
    ) -> bool {
        if self.count_detail_page(key, page, held) {
            return false;
        }
        self.too_large(feed, key, id);
        true
    }

    fn too_large(&mut self, feed: Signal<Feed>, key: &str, id: &str) {
        self.detail_failed(
            feed,
            key,
            id,
            ClientError {
                code: "too_large".into(),
                message: "Detail exceeds this device's bounded cache (8 MiB or 256 pages).".into(),
            },
        );
    }

    /// Accounts for one page of an operation, not the manually walked pages already held.
    fn count_detail_page(&mut self, key: &str, page: &DetailReply, held: usize) -> bool {
        let bytes = self.detail_bytes.entry(key.to_owned()).or_default();
        *bytes = bytes.saturating_add(cache::bytes(page));
        held < MAX_PAGES && *bytes <= MAX_DETAIL_BYTES
    }

    /// Publishes the request's pages, merged, as the detail's current snapshot.
    fn publish(
        &mut self,
        feed: Signal<Feed>,
        key: &str,
        id: &str,
        target: &DetailRef,
        mut pages: Vec<DetailReply>,
    ) {
        let seq = pages.iter().map(|page| page.seq).max().unwrap_or(0);
        let as_of = pages.last().map(|page| page.as_of.clone());
        if let Some(first) = pages.first_mut() {
            first.seq = seq;
            if let Some(as_of) = as_of {
                first.as_of = as_of;
            }
        }
        self.detail_bytes.remove(key);
        let merged = match merge_pages(&pages) {
            Ok(merged) => merged,
            Err(message) => {
                self.detail_failed(
                    feed,
                    key,
                    id,
                    ClientError {
                        code: "invalid_reply".into(),
                        message,
                    },
                );
                return;
            }
        };
        self.detail_inflight.remove(key);
        feed.update(|feed| {
            if let Some(cache) = feed.details.get_mut(key) {
                cache.pages = pages;
                cache.merged = merged;
                cache.loading = false;
                cache.stale = false;
                cache.error = None;
            }
            // The branch picker reads only its bounded detail window. Keeping a duplicate page
            // in each operation would grow with every More press, even after window eviction.
            let response = if walked::windowed(target) {
                None
            } else {
                feed.details
                    .get(key)
                    .and_then(|cache| cache.pages.first())
                    .map(value)
            };
            if let Some(operation) = feed.operations.get_mut(id) {
                operation.loading = false;
                operation.value = response;
                operation.error = None;
            }
        });
        self.touch_detail(feed, target);
        self.trim_retained(feed);
    }
    fn detail_failed(&mut self, feed: Signal<Feed>, key: &str, id: &str, error: ClientError) {
        self.detail_pages.remove(key);
        self.detail_restarts.remove(key);
        self.detail_inflight.remove(key);
        self.detail_bytes.remove(key);
        self.detail_reread.remove(key);
        let latest_failed = self.detail_latest.remove(key);
        feed.update(|feed| {
            if let Some(cache) = feed.details.get_mut(key) {
                cache.loading = false;
                cache.stale = true;
                let recovery = cache.error.as_ref().filter(|prior| {
                    error.code != transcript::HISTORY_CHANGED
                        && (prior.code == transcript::HISTORY_CHANGED
                            || (latest_failed && prior.code == "conflict"))
                });
                // A failed tail rejoin or explicit return must leave recovery available.
                cache.error = Some(recovery.map_or_else(|| error.clone(), |prior| ClientError {
                    code: prior.code.clone(),
                    message: format!("Could not load latest messages: {}. Still showing the previous transcript.", error.message),
                }));
            }
            if let Some(operation) = feed.operations.get_mut(id) {
                operation.loading = false;
                operation.error = Some(error);
            }
        });
        let target = self.retained_target(feed, key);
        if let Some(target) = target {
            self.touch_detail(feed, &target);
        }
        self.trim_retained(feed);
    }
    /// Marks `target` as one the finder shows from its head, or no longer; a head read for the
    /// finder alone is then dropped, so a view that needs all of the artifact reads it again.
    pub(super) fn artifact_head(&mut self, feed: Signal<Feed>, target: &DetailRef, on: bool) {
        let key = detail_key(target);
        if on {
            self.artifact_heads.insert(key);
            return;
        }
        if !self.artifact_heads.remove(&key) {
            return;
        }
        let head = feed.with_untracked(|feed| {
            feed.details.get(&key).is_some_and(|cache| {
                cache.loading || cache.pages.last().is_some_and(|page| page.next.is_some())
            })
        });
        if head {
            self.evict_detail(feed, &key);
        }
    }

    pub(super) fn forget_file_searches(&mut self, feed: Signal<Feed>) {
        let keys = feed.with_untracked(|feed| {
            feed.details
                .iter()
                .filter(|(_, cache)| matches!(cache.target, DetailRef::SessionFileSearch { .. }))
                .map(|(key, _)| key.clone())
                .collect::<Vec<_>>()
        });
        for key in keys {
            self.evict_detail(feed, &key);
        }
    }

    pub(super) fn refresh_details(&mut self, feed: Signal<Feed>) -> Vec<Outgoing> {
        let targets = feed.with_untracked(|feed| {
            feed.details
                .values()
                // The composer asks for searches; a reconnect or unrelated operation must
                // not rescan old queries, possibly for closed pickers.
                .filter(|cache| !matches!(cache.target, DetailRef::SessionFileSearch { .. }))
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
    fn retained_target(&self, feed: Signal<Feed>, key: &str) -> Option<DetailRef> {
        feed.with_untracked(|feed| feed.details.get(key).map(|cache| cache.target.clone()))
    }
}

#[cfg(test)]
#[path = "closed_tests.rs"]
mod closed_tests;
