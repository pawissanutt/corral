//! Owner-facing names for settings keys, shared by forms, links and search.

use super::document::{Path, Seg};
use super::editor::Part;
use crate::model::SettingsSection;

/// The words above a field and what changing it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Label {
    pub title: &'static str,
    pub note: Option<&'static str>,
}

/// The section or sub-section that can open a setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Home {
    Overview,
    Who,
    Profiles,
    CapabilitySets,
    Runtimes,
    TaskRouting,
    Projects,
    Automations,
    Extensions,
    Limits,
    Artifacts,
    File,
    General,
    Appearance,
    Notifications,
    Connection,
    Devices,
    Daemon,
}

impl Home {
    /// The section breadcrumb, with a sub-section where there is one.
    pub const fn section(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Who => "Agents › Who runs what",
            Self::Profiles => "Agents › Profiles",
            Self::CapabilitySets => "Agents › Capability sets",
            Self::Runtimes => "Agents › Runtimes",
            Self::TaskRouting => "Agents › Task routing",
            Self::Projects => "Projects",
            Self::Automations => "Automations",
            Self::Extensions => "Extensions",
            Self::Limits => "Advanced › Limits and board defaults",
            Self::Artifacts => "Advanced › Artifacts",
            Self::File => "Advanced › File",
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Notifications => "Notifications",
            Self::Connection => "Connection",
            Self::Devices => "Devices",
            Self::Daemon => "This daemon",
        }
    }

    /// The section that opens it, at its part where the section has several.
    pub const fn place(self) -> (SettingsSection, Option<Part>) {
        use SettingsSection as S;
        match self {
            Self::Overview => (S::Overview, None),
            Self::Who => (S::Agents, Some(Part::Who)),
            Self::Profiles => (S::Agents, Some(Part::Profiles)),
            Self::CapabilitySets => (S::Agents, Some(Part::Configs)),
            Self::Runtimes => (S::Agents, Some(Part::Harnesses)),
            Self::TaskRouting => (S::Agents, Some(Part::Routing)),
            Self::Projects => (S::Projects, Some(Part::Projects)),
            Self::Automations => (S::Automations, Some(Part::Automations)),
            Self::Extensions => (S::Extensions, Some(Part::Extensions)),
            Self::Limits => (S::Advanced, Some(Part::Workspace)),
            Self::Artifacts => (S::Advanced, Some(Part::Artifacts)),
            Self::File => (S::Advanced, Some(Part::File)),
            Self::General => (S::General, None),
            Self::Appearance => (S::Appearance, None),
            Self::Notifications => (S::Notifications, None),
            Self::Connection => (S::Connection, None),
            Self::Devices => (S::Devices, None),
            Self::Daemon => (S::Daemon, None),
        }
    }

    /// Whether the section edits the configuration file, which waits for a connection.
    pub fn in_file(self) -> bool {
        self.place().0.is_workspace() && !matches!(self, Self::Overview)
    }
}

/// Where to show a key, including keys outside the form (File).
pub fn home(key: &Path) -> Home {
    use Home::*;
    match key.0.as_slice() {
        [] => Overview,
        [Seg::Key(root), tail @ ..] => match root.as_str() {
            "startup" => Who,
            "defaults" if matches!(tail, [Seg::Key(key), ..] if key == "profile") => Who,
            "defaults" | "limits" => Limits,
            "profiles" => Profiles,
            "configs" | "mcp" => CapabilitySets,
            "harnesses" => Runtimes,
            "routing" | "routing_labels" => TaskRouting,
            "projects" => Projects,
            "automation" => Automations,
            "extensions" => Extensions,
            "artifacts" => Artifacts,
            _ => File,
        },
        _ => File,
    }
}

// An index is not a key, even if a table name looks like "[0]".
fn keys(path: &Path) -> Vec<Option<&str>> {
    path.0
        .iter()
        .map(|seg| match seg {
            Seg::Key(key) => Some(key.as_str()),
            Seg::Index(_) => None,
        })
        .collect()
}

/// The label for a form field; entry names and array indices do not change its wording.
pub fn label(key: &Path) -> Option<Label> {
    let keys = keys(key);
    let (title, note) = match keys.as_slice() {
        [Some("startup"), Some(field)] => match *field {
            "ask_profile" => (
                "Ask and Chat profile",
                Some("Used for new app Ask and Chat sessions."),
            ),
            "build_profile" => (
                "App Build profile",
                Some("Follows the terminal profile unless you choose a profile or no default."),
            ),
            "profile" => (
                "Terminal chat, Build and Code profile",
                Some(
                    "Used for new terminal sessions; launch flags can override the model and effort.",
                ),
            ),
            _ => return None,
        },
        [Some("limits"), Some("running")] => (
            "Running tasks at once",
            Some("Tasks in Running, Blocked or Review each hold one slot until Done or Dropped."),
        ),
        [Some("defaults"), Some(field)] | [Some("projects"), Some(_), Some(field)] => {
            match *field {
                "profile" => (
                    "Worker profile",
                    Some("Used after the dispatch choice, the task's profile and routing rules."),
                ),
                "base" => (
                    "Base branch",
                    Some("The branch task work starts from and lands on."),
                ),
                "max_rounds" => (
                    "Review rounds before asking you",
                    Some("How many rounds a task can go through before it comes to you."),
                ),
                "branch_prefix" => (
                    "Branch name prefix",
                    Some("Task branch names start with this prefix, followed by the task ID."),
                ),
                "auto_dispatch" => (
                    "Start Ready tasks automatically",
                    Some("Starts a Ready task when a slot is free."),
                ),
                "auto_land" => (
                    "Land without you after gate and review",
                    Some("Off: a task that passes waits in Review for you."),
                ),
                "path" => (
                    "Checkout",
                    Some("The repository path relative to the workspace root."),
                ),
                "gate" => (
                    "Gate commands",
                    Some("Run in order in the task worktree; exit status 0 passes."),
                ),
                "reviewer" => (
                    "Reviewer profile",
                    Some("Used for the project's task reviews, not Build reviews."),
                ),
                "running" => (
                    "Project running limit",
                    Some("Caps this project's tasks in Running, Blocked or Review."),
                ),
                "env" => (
                    "Environment variables",
                    Some("Passed to gate commands and task sessions."),
                ),
                _ => return None,
            }
        }
        [Some("artifacts"), Some(field)] => match *field {
            "globs" => (
                "Files kept as artifacts",
                Some("Patterns matched against paths in the task worktree."),
            ),
            "max_bytes" => (
                "Largest artifact (bytes)",
                Some("Larger files are listed but cannot be opened here."),
            ),
            _ => return None,
        },
        [Some("profiles"), Some(_), Some(field)] => match *field {
            "harness" => (
                "Runtime",
                Some("Which harness starts the agent and which jobs it can run."),
            ),
            "extends" => (
                "Extends",
                Some("Inherits settings from one profile that does not itself extend another."),
            ),
            "description" => (
                "Description",
                Some("What the profile is for. Shown in pickers; never inherited."),
            ),
            "mode" => (
                "ACP mode",
                Some("An exact session mode ID advertised by the agent."),
            ),
            "model" => (
                "Model",
                Some("The model selector as the runtime accepts it."),
            ),
            "effort" => (
                "Effort",
                Some("How much thinking to request, as the runtime accepts it."),
            ),
            "service_tier" => (
                "Service tier",
                Some("Priority requires an openai-codex/ model. Pi only."),
            ),
            "config" => (
                "Capability set",
                Some("Which MCP servers, skills, hosted tools and children this Pi profile gets."),
            ),
            "args" => (
                "Extra arguments",
                Some("Added after the model and effort flags."),
            ),
            "fallback" => (
                "Fallback models",
                Some(
                    "Models to try in order when the first is unavailable. An empty list turns fallback off.",
                ),
            ),
            _ => return None,
        },
        [Some("harnesses"), Some(_), Some(field)] => match *field {
            "kind" => (
                "Runtime kind",
                Some("Pi, ACP or command; this decides what jobs the runtime can run."),
            ),
            "command" => (
                "Launch command",
                Some("A shell command template that starts this runtime."),
            ),
            "model_flag" => (
                "Model flag",
                Some("The command-line flag used to pass a model selector."),
            ),
            "effort_flag" => (
                "Effort flag",
                Some("The command-line flag used to pass a thinking level."),
            ),
            "acp_argv" => (
                "ACP command and arguments",
                Some("Executable first, then literal arguments. No shell expansion."),
            ),
            _ => return None,
        },
        [Some("routing"), None, Some(field)] => match *field {
            "kind" => (
                "Task kinds",
                Some("Match any of these kinds; empty matches all."),
            ),
            "size" => (
                "Task sizes",
                Some("Match any of these sizes; empty matches all."),
            ),
            "difficulty" => (
                "Task difficulties",
                Some("Match any of these difficulties; empty matches all."),
            ),
            "title_regex" => (
                "Title pattern",
                Some("A regular expression matched against the task title."),
            ),
            "project" => (
                "Project",
                Some("Only tasks in this project; leave unset for any project."),
            ),
            "profile" => (
                "Worker profile",
                Some("Used when this is the first matching rule."),
            ),
            _ => return None,
        },
        [Some("configs"), Some(_), rest @ ..] => config_label(rest)?,
        [Some("extensions"), Some(_), rest @ ..] => extension_label(rest)?,
        [Some("automation"), Some(section), Some(_), Some(field)] => match (*section, *field) {
            ("agents", "profile") => (
                "Automation profile",
                Some("The Pi profile that runs this automation agent."),
            ),
            ("agents", "instructions") => (
                "Instructions",
                Some("What the agent should do when a rule runs it."),
            ),
            ("rules", "agent") => ("Automation agent", None),
            ("rules", "event") => (
                "Task event",
                Some("The board event that triggers the rule."),
            ),
            ("rules", "cron") => (
                "Schedule",
                Some("A five-field cron expression matched against the UTC clock."),
            ),
            ("rules", "interval") => (
                "Fixed interval",
                Some("Every N hours from a UTC anchor time, e.g. every_hours = 48."),
            ),
            ("rules", "enabled") => ("Enabled", Some("Off pauses the rule without removing it.")),
            _ => return None,
        },
        _ => return None,
    };
    Some(Label { title, note })
}

type Words = (&'static str, Option<&'static str>);

fn config_label(keys: &[Option<&str>]) -> Option<Words> {
    Some(match keys {
        [Some("extends")] => (
            "Extends",
            Some("A parent set supplies any table this set leaves unset."),
        ),
        [Some("mcp")] => (
            "MCP servers",
            Some("Names from [mcp.servers]. An empty list overrides inherited servers."),
        ),
        [Some("skills"), Some("enabled")] => (
            "Repository and user skills",
            Some("When off, only bundled skills load."),
        ),
        [Some("skills"), Some("user_dirs")] => ("User skill folders", None),
        [Some("skills"), Some("disabled")] => (
            "Switched-off skills",
            Some("Skills this set does not load; the Skills switches edit this list."),
        ),
        [Some("hosted_tools"), Some("web_search")] => (
            "Web search",
            Some("Choose a provider/model or turn the hosted tool off."),
        ),
        [Some("hosted_tools"), Some("image_gen")] => (
            "Image generation",
            Some("Choose a provider/model or turn the hosted tool off."),
        ),
        [Some("web")] => ("Web access", Some("Settings for the Pi web tool.")),
        [Some("delegation"), Some("children")] => (
            "Child profiles",
            Some("Pi profiles the session is allowed to start as child agents."),
        ),
        [Some("delegation"), Some("default_child")] => (
            "Default child",
            Some("Which allowed child to use when no other is chosen."),
        ),
        [Some("delegation"), Some("review_child")] => (
            "Reviewer child",
            Some("One of the allowed children; unset, uses the parent's launch model."),
        ),
        [Some("delegation"), Some("mode")] => (
            "Delegation style",
            Some("standard, or proactive to delegate bounded work earlier"),
        ),
        [Some("delegation"), Some("routes")] => (
            "Delegation hints",
            Some("The parent agent reads these in order; they are guidance, not rules."),
        ),
        [Some("delegation"), Some("routes"), None, Some(field)] => match *field {
            "match" => (
                "Hint: when",
                Some("Describe the work in words the parent agent can judge."),
            ),
            "kind" => (
                "Hint kind",
                Some("Explore for read-only research, or slice for implementation."),
            ),
            "profile" => ("Hint profile", Some("An allowed child or default.")),
            "strategy" => (
                "Hint strategy",
                Some("Prefer this child early or use it only once the parent decides to delegate."),
            ),
            _ => return None,
        },
        _ => return None,
    })
}

fn extension_label(keys: &[Option<&str>]) -> Option<Words> {
    Some(match keys {
        [Some("enabled")] => (
            "Enabled",
            Some("Off keeps the extension but runs none of its commands."),
        ),
        [Some("projects")] => (
            "Projects",
            Some("Only these projects; unset applies to every project."),
        ),
        [Some("run")] => (
            "Event command",
            Some("Runs once per matching event with its JSON on stdin."),
        ),
        [Some("on")] => (
            "Events",
            Some("Which event kinds trigger the extension's event command."),
        ),
        [Some("facts")] => (
            "System facts command",
            Some("Fills the system map's facts slot."),
        ),
        [Some("tools"), Some(_), Some("run")] => (
            "Tool command",
            Some("Runs with the caller's facts as JSON on stdin."),
        ),
        [Some("tools"), Some(_), Some("about")] => (
            "Tool description",
            Some("Shown beside the tool in the run prompt."),
        ),
        [Some("tools"), Some(_), Some("record")] => (
            "Keep tool output",
            Some("Keeps the tool's first output as an artifact."),
        ),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "labels_tests.rs"]
mod tests;
