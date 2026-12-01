use super::*;
use crate::model::settings::editor::SetFile;
use corral_protocol::rows::SettingsSnapshot;

#[test]
fn effective_fields_distinguish_parent_source_own_file_and_empty_override() {
    let editor = Editor {
        draft: "[profiles.child]\nextends = 'base'\nharness = ''\nargs = []\nfallback = []\n[profiles.base]\nharness = 'pi'\nargs = ['--quiet']\nfallback = ['openai-codex/sol']\ndescription = 'parent only'".into(),
        files: vec![SetFile {
            name: "config/agents.toml".into(),
            draft: "[profiles.child]\neffort = 'high'".into(),
            saved: String::new(),
        }],
        ..Editor::default()
    };
    let rows = resolve(&editor, &Feed::default(), "child");
    let field = |key| {
        rows.iter()
            .find(|row| row.key == Path::entry("profiles", "child", key))
            .unwrap()
    };
    assert_eq!(field("harness").value, Some(Value::Text("pi".into())));
    assert_eq!(field("harness").source, Source::Extends("base".into()));
    assert_eq!(
        field("args").value,
        Some(Value::Lines(vec!["--quiet".into()]))
    );
    assert_eq!(field("fallback").value, Some(Value::Lines(vec![])));
    assert_eq!(field("fallback").source, Source::Own { file: MAIN.into() });
    assert_eq!(
        field("effort").source,
        Source::Own {
            file: "config/agents.toml".into()
        }
    );
    assert_eq!(field("description").source, Source::Unset);
}

#[test]
fn a_draft_override_does_not_pick_up_fields_from_the_same_named_built_in() {
    let feed = Feed {
        settings: Some(SettingsSnapshot {
            built_in_defaults: Some(
                serde_json::from_str(
                    r#"{"profiles": {"fast": {"harness": "pi", "model": "luna"}}}"#,
                )
                .unwrap(),
            ),
            ..SettingsSnapshot::default()
        }),
        ..Feed::default()
    };
    let editor = Editor::default();
    assert!(
        resolve(&editor, &feed, "fast")
            .iter()
            .any(|field| field.source == Source::BuiltIn)
    );
    let editor = Editor {
        draft: "[profiles.fast]\nharness = 'pi'".into(),
        ..editor
    };
    assert!(
        resolve(&editor, &feed, "fast")
            .iter()
            .all(|field| field.source != Source::BuiltIn)
    );
}

#[test]
fn a_capability_set_replaces_lists_and_delegation_whole_but_keeps_other_parent_tables() {
    let view = r#"
[profiles.main]
harness = 'pi'
config = 'child'
[profiles.bare]
harness = 'pi'
[configs.child]
extends = 'base'
mcp = []
delegation = {}
[configs.base]
mcp = ['docs']
skills = { user_dirs = ['local'] }
hosted_tools = { web_search = 'openai-codex/sol', image_gen = 'off' }
web = { search_provider = 'subscription' }
delegation = { children = ['trace'] }
"#
    .parse()
    .unwrap();
    let caps = capabilities(&view, "main");
    assert_eq!(caps.config.as_deref(), Some("child"));
    assert!(caps.mcp.is_empty() && caps.children.is_empty());
    assert!(caps.skills && caps.web && caps.has_task_tool);
    assert_eq!(caps.hosted_tools, ["web_search"]);
    assert_eq!(capabilities(&view, "bare"), Capabilities::default());
}
