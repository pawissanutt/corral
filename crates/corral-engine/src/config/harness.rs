use corral_types::ConfigProblem;
use serde::{Deserialize, Serialize};

use super::{HarnessKind, problem};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Harness {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
    pub model_flag: Option<String>,
    pub effort_flag: Option<String>,
    /// Literal executable and arguments for an ACP host, never a shell template.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acp_argv: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<HarnessKind>,
}

impl Harness {
    pub fn kind(&self, name: &str) -> HarnessKind {
        self.kind.unwrap_or_else(|| {
            if self.acp_argv.is_some() {
                HarnessKind::Acp
            } else if name == "pi" {
                HarnessKind::Pi
            } else {
                HarnessKind::Command
            }
        })
    }

    pub(super) fn validate_on_load(&self, name: &str, problems: &mut Vec<ConfigProblem>) {
        // Check ACP-only settings even if an explicit kind contradicts the argv.
        if self.kind(name) == HarnessKind::Acp || self.acp_argv.is_some() {
            self.validate(name, problems);
        }
    }

    pub(super) fn validate(&self, name: &str, problems: &mut Vec<ConfigProblem>) {
        let key = |field: &str| format!("harnesses.{name}.{field}");
        match (self.kind(name), self.acp_argv.is_some()) {
            (HarnessKind::Acp, false) => {
                problems.push(problem(key("kind"), "kind \"acp\" requires acp_argv"));
            }
            (HarnessKind::Pi | HarnessKind::Command, true) => {
                problems.push(problem(
                    key("kind"),
                    "a harness with acp_argv must use kind \"acp\"",
                ));
            }
            _ => {}
        }
        if let Some(argv) = &self.acp_argv {
            if !self.command.trim().is_empty() {
                problems.push(problem(
                    key("acp_argv"),
                    "set exactly one of command or acp_argv",
                ));
            }
            if !(1..=32).contains(&argv.len()) {
                problems.push(problem(key("acp_argv"), "must contain 1–32 entries"));
            }
            for (index, arg) in argv.iter().enumerate() {
                let error = if arg.contains('\0') {
                    Some("contains NUL")
                } else if arg.len() > 4096 {
                    Some("must not exceed 4096 bytes")
                } else if index == 0 && arg.trim().is_empty() {
                    Some("executable must not be blank")
                } else {
                    None
                };
                if let Some(error) = error {
                    problems.push(problem(key(&format!("acp_argv[{index}]")), error));
                }
            }
        } else if self.command.trim().is_empty() {
            problems.push(problem(key("command"), "must not be empty"));
        } else if self.command.contains('\0') {
            problems.push(problem(key("command"), "contains NUL"));
        }
        for (field, flag) in [
            ("model_flag", &self.model_flag),
            ("effort_flag", &self.effort_flag),
        ] {
            if let Some(flag) = flag {
                if self.acp_argv.is_some() {
                    problems.push(problem(key(field), "not supported by ACP harnesses"));
                } else if flag.trim().is_empty() || flag.contains('\0') {
                    problems.push(problem(key(field), "must be a nonempty argument"));
                }
            }
        }
    }
}
