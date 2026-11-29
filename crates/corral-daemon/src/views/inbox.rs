//! The owner's Inbox detail (`inbox.v1`), read from the engine's durable index.
use anyhow::Result;
use corral_engine::{Store, inbox::INBOX_LIST_MAX, model::inbox::InboxView};
use corral_protocol::detail::{DetailBody, InboxPage};

pub(super) fn page(
    store: &Store,
    history: bool,
    project: Option<&str>,
    filter: Option<&str>,
) -> Result<DetailBody> {
    let view = if history {
        InboxView::History
    } else {
        InboxView::ToReview
    };
    Ok(DetailBody::Inbox(InboxPage {
        rows: store.inbox_items(view, project, filter, INBOX_LIST_MAX)?,
    }))
}
