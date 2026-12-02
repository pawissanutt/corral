use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Diagnostic identity of the source used to build a component, not a compatibility key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BuildIdentity {
    pub version: String,
    pub commit: Option<String>,
    pub commit_date: Option<String>,
}

impl BuildIdentity {
    /// Use the caller's Cargo package version and the protocol crate's build-time source stamp.
    pub fn current(version: &str) -> Self {
        let commit = env!("CORRAL_SOURCE_COMMIT");
        let date = env!("CORRAL_SOURCE_COMMIT_DATE");
        Self {
            version: commit
                .get(..12)
                .map_or_else(|| version.to_owned(), |sha| format!("{version}+{sha}")),
            commit: (!commit.is_empty()).then(|| commit.to_owned()),
            commit_date: (!date.is_empty()).then(|| date.to_owned()),
        }
    }
}
