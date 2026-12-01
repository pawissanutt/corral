//! One config's hosted tools (`[configs.<name>.hosted_tools]`): each route is a key of the
//! configuration draft (`configs.<name>.hosted_tools.<web_search|image_gen>`), changed by a
//! draft edit (`Editor::edit`, `editor/caps.rs`) and sent with Save, so it works for a set not
//! saved yet. The panel's editor follows the draft (`Editor::follow_draft`) and keeps a route
//! or model being typed until it is a valid selector; a route's models are listed under a
//! saved config (`configs::models_listing`), typed when there is none. Reading and saving the
//! routes through `config.pi_hosted_tools` (`sent`, `settle`, `change`) remains for the
//! daemon's own answer.
use corral_protocol::config::{
    CONFIG_CONFIGS_V1, PI_HOSTED_TOOLS_V1, PiHostedToolsChange, PiHostedToolsConfig,
};

use crate::model::{
    Id,
    daemon::{Feed, Operation},
};

pub const NOTE: &str = "For sessions of the profiles that use this config. Takes effect when a host starts or resumes. Changes join the draft and go out with Save.";

/// Where the routes are saved, beside the panel's heading.
pub fn table(config: &str) -> String {
    format!("configs.{config}.hosted_tools")
}

pub fn unavailable(feed: &Feed) -> Option<&'static str> {
    if !feed.ready() {
        Some("Connect to a supported daemon to edit this setting.")
    } else if !feed.capable(CONFIG_CONFIGS_V1) {
        Some("This daemon is too old for per-config hosted tools. Update corrald.")
    } else if !feed.capable(PI_HOSTED_TOOLS_V1) {
        Some("This daemon does not expose the Pi hosted tools settings.")
    } else {
        None
    }
}

#[derive(Clone, PartialEq)]
struct Waiting {
    key: Id,
    saving: bool,
    draft_at_send: [Selector; 2],
}

#[derive(Clone, Default, PartialEq)]
pub struct Editor {
    pub saved: Option<PiHostedToolsConfig>,
    pub draft: [Selector; 2],
    waiting: Option<Waiting>,
    problem: Option<String>,
    just_saved: bool,
    /// Each tool's model list, by `Tool` index; kept across Save and Reload.
    pub models: [super::pi_hosted_tool_models::Discovery; 2],
    /// The saved `[configs.<name>]` models are listed under; empty when there is none, which
    /// corrald refuses.
    pub config: String,
    /// The routes the configuration draft holds, by `Tool` index, as last followed.
    drafted: [Option<String>; 2],
}

impl Editor {
    /// Follows the configuration draft's routes for the set, `listing` the saved config to list
    /// models under (none: models are typed). A tool whose shown route and model still mean
    /// the drafted value, or are being typed while the drafted value stands, keeps them; else
    /// it shows the drafted value (a discard, a reload, an edit in File).
    pub fn follow_draft(
        &mut self,
        listing: Option<String>,
        web_search: Option<String>,
        image_gen: Option<String>,
    ) {
        self.config = listing.clone().unwrap_or_default();
        self.saved = listing.map(|_| PiHostedToolsConfig {
            revision: String::new(),
            web_search: web_search.clone(),
            image_gen: image_gen.clone(),
        });
        for (tool, value) in [(Tool::Search, web_search), (Tool::Image, image_gen)] {
            let index = tool as usize;
            let means = self.draft[index].value(tool).ok();
            let moved = self.drafted[index] != value;
            if means.as_ref() != Some(&value) && (moved || means.is_some()) {
                self.draft[index] = Selector::read(tool, value.as_deref());
            }
            self.drafted[index] = value;
        }
    }

    /// The route `tool` shows, as its selector's provider word (`""` clears it).
    pub fn tool_route(&self, tool: Tool) -> &'static str {
        tool.routes()
            .get(self.draft[tool as usize].route)
            .map_or("", |route| route.0)
    }

    /// The draft edit for `tool` in `set` once the shown route and model are a valid selector
    /// other than the drafted one; none while it is incomplete or unchanged.
    pub fn edit(&self, set: &str, tool: Tool) -> Option<super::editor::Edit> {
        let index = tool as usize;
        let value = self.draft[index].value(tool).ok()?;
        (value != self.drafted[index]).then(|| {
            super::editor::Edit::Caps(super::editor::caps::Change::Hosted {
                set: set.to_owned(),
                tool: tool.key(),
                selector: value,
            })
        })
    }

    pub fn for_config(config: String) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    pub fn pending(&self) -> Option<&Id> {
        self.waiting.as_ref().map(|waiting| &waiting.key)
    }

    /// The last reply accepted a save, which changed the configuration set.
    pub fn just_saved(&self) -> bool {
        self.just_saved
    }

    pub fn change(&self) -> Option<PiHostedToolsChange> {
        let saved = self.saved.as_ref()?;
        let web_search = self.draft[0].value(Tool::Search).ok()?;
        let image_gen = self.draft[1].value(Tool::Image).ok()?;
        (self.waiting.is_none() && (web_search != saved.web_search || image_gen != saved.image_gen))
            .then(|| PiHostedToolsChange {
                revision: saved.revision.clone(),
                web_search,
                image_gen,
            })
    }

    pub fn sent(&mut self, key: Id, saving: bool, sent: bool) {
        self.just_saved = false;
        self.waiting = sent.then(|| Waiting {
            key,
            saving,
            draft_at_send: self.draft.clone(),
        });
        self.problem = (!sent).then(|| "Could not send the request to the daemon.".into());
    }

    pub fn settle(&mut self, reply: Operation) {
        let Some(waiting) = self.waiting.take() else {
            return;
        };
        if let Some(value) = reply.decode::<PiHostedToolsConfig>() {
            for (tool, selector) in [
                (Tool::Search, value.web_search.as_deref()),
                (Tool::Image, value.image_gen.as_deref()),
            ] {
                let index = tool as usize;
                if self.draft[index] == waiting.draft_at_send[index] {
                    self.draft[index] = Selector::read(tool, selector);
                }
            }
            self.saved = Some(value);
            self.just_saved = waiting.saving;
        } else {
            let message = match reply.error.as_ref().map(|error| error.message.as_str()) {
                Some("Saved configuration changed. Reload it before saving.") => {
                    "The configuration changed. Reload before saving."
                }
                Some("Choose a config") => "Choose a saved config.",
                Some("Check Settings → Configuration") => {
                    "The configuration does not pass its check. Fix it in Configuration, then reload."
                }
                Some(
                    "hosted_tools must be a table"
                    | "hosted_tools contains an unknown field"
                    | "hosted_tools.web_search must be off or a search provider/model selector"
                    | "hosted_tools.image_gen must be off or an image provider/model selector",
                ) => {
                    "Invalid hosted tools in this config. Fix its hosted_tools in File and reload."
                }
                _ if waiting.saving => "Could not save hosted tools. Reload and try again.",
                _ => "Could not read hosted tools. Check the daemon connection and reload.",
            };
            self.problem = Some(message.into());
        }
    }

    pub fn status(&self) -> (String, bool) {
        if let Some(waiting) = &self.waiting {
            (
                (if waiting.saving {
                    "Saving…"
                } else {
                    "Reading…"
                })
                .into(),
                false,
            )
        } else if let Some(problem) = &self.problem {
            (problem.clone(), true)
        } else if self.just_saved {
            ("Hosted tools saved.".into(), false)
        } else if self.saved.is_some() {
            ("Loaded from this config.".into(), false)
        } else {
            (String::new(), false)
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tool {
    Search,
    Image,
}

const OFF: Route = Route("off", "Off");
const API: Route = Route("openai", "OpenAI API (metered key)");

impl Tool {
    pub fn routes(self) -> &'static [Route] {
        match self {
            Self::Search => &[
                Route("", "Existing web setting (clear override)"),
                OFF,
                Route("openai-codex", "OpenAI subscription (recommended)"),
                API,
                Route("anthropic", "Claude subscription"),
                Route("anthropic-api", "Claude API (metered key)"),
            ],
            Self::Image => &[
                Route("", "Default: disabled (clear override)"),
                OFF,
                API,
                Route("openai-codex", "OpenAI subscription (experimental)"),
            ],
        }
    }

    /// The key under `hosted_tools`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Search => "web_search",
            Self::Image => "image_gen",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Search => "web-search",
            Self::Image => "image-gen",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Search => "Web search",
            Self::Image => "Image generation",
        }
    }

    pub fn model_label(self, route: Route) -> &'static str {
        match (self, route.0) {
            (Self::Search, _) => "Search model",
            (Self::Image, "openai-codex") => "Carrier model",
            (Self::Image, _) => "Image model",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Route(pub &'static str, pub &'static str);

impl Route {
    pub fn needs_model(self) -> bool {
        !matches!(self.0, "" | "off")
    }
    pub fn guidance(self, tool: Tool) -> String {
        let carrier = if tool == Tool::Image && self.0 == "openai-codex" {
            " — the backend picks the image model; the carrier is a chat model."
        } else {
            ""
        };
        format!(
            "On the host: corral-pi login --provider {}{carrier}",
            self.0
        )
    }
}

#[derive(Clone, Default, PartialEq)]
pub struct Selector {
    pub route: usize,
    pub model: String,
}

impl Selector {
    fn read(tool: Tool, selector: Option<&str>) -> Self {
        let selector = selector.unwrap_or_default();
        let (route, model) = selector.split_once('/').unwrap_or((selector, ""));
        Self {
            route: tool
                .routes()
                .iter()
                .position(|r| r.0 == route)
                .unwrap_or_default(),
            model: model.into(),
        }
    }

    pub fn value(&self, tool: Tool) -> Result<Option<String>, &'static str> {
        let error = match tool {
            Tool::Search => "Enter a valid search model ID, not a URL or credential.",
            Tool::Image => "Enter a valid image or carrier model ID, not a URL or credential.",
        };
        let route = tool.routes().get(self.route).ok_or(error)?;
        if !route.needs_model() {
            return Ok((route.0 == "off").then(|| "off".into()));
        }
        // Keep in sync with the engine's selector grammar; syntax does not prove entitlement.
        let id = self.model.as_str();
        if route.0.len() + 1 + id.len() > 256
            || !id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
            || ["sk-", "sess-", "eyj"]
                .iter()
                .any(|p| id.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p)))
        {
            return Err(error);
        }
        Ok(Some(format!("{}/{id}", route.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::daemon::ClientError;
    use serde_json::json;

    #[test]
    fn selector_grammar_matches_engine_for_search_and_images() {
        for tool in [Tool::Search, Tool::Image] {
            let mut draft = Selector::read(tool, Some("openai/a_B-1.2"));
            assert_eq!(draft.value(tool), Ok(Some("openai/a_B-1.2".into())));
            for invalid in [
                "",
                " a",
                "a ",
                "a/b",
                "https://example",
                "é",
                "a\0",
                "-a",
                "SK-abc",
                "Sess-abc",
                "eYJabc",
            ] {
                draft.model = invalid.into();
                assert!(draft.value(tool).is_err());
            }
            draft.model = "x".repeat(249);
            assert!(draft.value(tool).is_ok());
            draft.model.push('x');
            assert!(draft.value(tool).is_err());
        }
        assert!(
            Tool::Image
                .routes()
                .iter()
                .all(|route| !route.0.starts_with("anthropic"))
        );
    }

    /// The panel edits the configuration draft: a route picked before its model is typed stays
    /// shown without writing a half selector, a complete one is one draft edit, and a discard
    /// (the drafted value moving back) shows the drafted route again.
    #[test]
    fn routes_join_the_draft_once_complete_and_follow_a_discard() {
        use super::super::editor::{Edit, caps::Change};
        let mut editor = Editor::default();
        editor.follow_draft(None, Some("off".into()), None);
        let search = Tool::Search as usize;
        assert_eq!(
            editor.draft[search].value(Tool::Search),
            Ok(Some("off".into()))
        );
        assert_eq!(editor.edit("fresh", Tool::Search), None);

        editor.draft[search] = Selector::read(Tool::Search, Some("openai"));
        editor.draft[search].model.clear();
        editor.follow_draft(None, Some("off".into()), None);
        assert_eq!(editor.tool_route(Tool::Search), "openai");
        assert_eq!(editor.edit("fresh", Tool::Search), None);

        editor.draft[search].model = "gpt-search".into();
        assert_eq!(
            editor.edit("fresh", Tool::Search),
            Some(Edit::Caps(Change::Hosted {
                set: "fresh".into(),
                tool: "web_search",
                selector: Some("openai/gpt-search".into()),
            }))
        );
        editor.follow_draft(None, Some("openai/gpt-search".into()), None);
        assert_eq!(editor.edit("fresh", Tool::Search), None);
        // Discard: the draft holds `off` again.
        editor.follow_draft(None, Some("off".into()), None);
        assert_eq!(editor.tool_route(Tool::Search), "off");
    }

    #[test]
    fn revisioned_save_distinguishes_clear_and_off_and_stale_keeps_draft() {
        let reply = |value, error| Operation {
            method: "config.pi_hosted_tools".into(),
            loading: false,
            value,
            error,
            refusal: None,
        };
        let mut editor = Editor::default();
        editor.sent(Id::from("read".to_owned()), false, true);
        editor.settle(reply(
            Some(json!({"revision":"r1", "web_search":"openai/m", "image_gen":null})),
            None,
        ));
        assert!(editor.change().is_none());
        editor.draft = [
            Selector::default(),
            Selector::read(Tool::Image, Some("off")),
        ];
        let change = editor.change().unwrap();
        assert_eq!(change.revision, "r1");
        assert_eq!(change.web_search, None);
        assert_eq!(change.image_gen.as_deref(), Some("off"));
        editor.sent(Id::from("save".to_owned()), true, true);
        assert!(editor.change().is_none());
        editor.settle(reply(
            None,
            Some(ClientError {
                code: "invalid_params".into(),
                message: "Saved configuration changed. Reload it before saving.".into(),
            }),
        ));
        assert!(editor.status().1);
        assert_eq!(editor.change(), Some(change));
    }
}
