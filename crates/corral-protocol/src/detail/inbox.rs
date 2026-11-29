//! The owner's Inbox (`inbox.v1`): explicit handoffs and required actions with their
//! outcomes. Questions are answered through their task's existing operations.
use corral_types::inbox::InboxItem;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InboxPage {
    /// To review newest first, or History most recently resolved first; at most 200
    /// items across pages.
    #[schemars(with = "Vec<crate::schema_types::InboxItem>")]
    pub rows: Vec<InboxItem>,
}
