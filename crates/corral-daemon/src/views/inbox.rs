//! The owner's Inbox detail (`inbox.v1`), read from the engine's durable index.
use anyhow::Result;
use corral_engine::{Store, inbox::INBOX_LIST_MAX, model::inbox::InboxView};
use corral_protocol::detail::{DetailBody, DetailGet, DetailRef, DetailReply, InboxPage};

pub(super) fn excluded_card_prefix(acp_workbench: bool) -> Option<&'static str> {
    (!acp_workbench).then_some(crate::sessions::acp::QUESTION_PREFIX)
}

pub(super) fn read(
    store: &Store,
    query: &DetailGet,
    acp_workbench: bool,
) -> Result<Option<DetailReply>> {
    let DetailRef::Inbox {
        history,
        project,
        filter,
    } = &query.target
    else {
        return Ok(None);
    };
    let view = if *history {
        InboxView::History
    } else {
        InboxView::ToReview
    };
    store.read_snapshot(|| {
        let seq = store.latest_seq()?;
        let rows = store.inbox_items_excluding_card_prefix(
            view,
            project.as_deref(),
            filter.as_deref(),
            INBOX_LIST_MAX,
            excluded_card_prefix(acp_workbench),
        )?;
        super::details::paged_reply(query, seq, DetailBody::Inbox(InboxPage { rows })).map(Some)
    })
}
