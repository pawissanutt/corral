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
        let commit = option_env!("CORRAL_SOURCE_COMMIT");
        Self {
            version: match commit {
                Some(sha) => format!("{}+{}", version, &sha[..12]),
                None => version.to_owned(),
            },
            commit: commit.map(str::to_owned),
            commit_date: option_env!("CORRAL_SOURCE_COMMIT_DATE").map(str::to_owned),
        }
    }
}
