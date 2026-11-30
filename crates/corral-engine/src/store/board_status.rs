use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::Store;
use crate::{Status, TaskDifficulty};

/// Filed-board display fields only. Decoding this from a task document skips
/// allocations for body text and other fields the panel does not read.
#[derive(Deserialize, Serialize)]
pub struct BoardTaskSummary {
    pub id: String,
    pub status: Status,
    pub title: String,
    pub project: Option<String>,
    pub size: Option<String>,
    pub difficulty: Option<TaskDifficulty>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub depends_on: Vec<String>,
    pub blocked: Option<BoardTaskBlock>,
}

#[derive(Deserialize, Serialize)]
pub struct BoardTaskBlock {
    pub reason: String,
}

impl Store {
    /// Same indexed read as `tasks_by_ids`, restricted to the fields needed by
    /// the filed board. Missing IDs are omitted; the caller owns page limits.
    pub fn board_tasks_by_ids(&self, ids: &[&str]) -> Result<Vec<BoardTaskSummary>> {
        self.task_documents_by_ids(ids)
    }
}
