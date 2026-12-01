use serde::{Deserialize, Serialize};

use super::{Config, Harness, Profile};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HarnessKind {
    Pi,
    Acp,
    Command,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Worker,
    Reviewer,
    Chat,
    Automation,
    Session,
    Child,
}

impl HarnessKind {
    pub const fn runs(self, job: Job) -> bool {
        match self {
            Self::Pi => true,
            Self::Acp => matches!(job, Job::Worker | Job::Session),
            Self::Command => matches!(job, Job::Worker | Job::Reviewer),
        }
    }
}

pub struct Resolved<'a> {
    pub name: &'a str,
    pub profile: &'a Profile,
    pub harness_name: &'a str,
    pub harness: &'a Harness,
    pub kind: HarnessKind,
}

impl Config {
    pub fn resolved<'a>(&'a self, name: &'a str) -> Option<Resolved<'a>> {
        let profile = self.profiles.get(name)?;
        let harness_name = profile.harness.as_str();
        let harness = self.harnesses.get(harness_name)?;
        Some(Resolved {
            name,
            profile,
            harness_name,
            harness,
            kind: profile.kind(Some(harness)),
        })
    }
}
