use std::{fs, path::Path};

use super::Config;

#[test]
fn rejects_acp_children_unlisted_routes_and_unknown_mcp_servers() {
    let text = r#"
[harnesses.adapter]
kind = "acp"
acp_argv = ["example-acp"]

[profiles.adapter]
harness = "adapter"

[configs.coding]
mcp = ["missing"]

[configs.coding.delegation]
children = ["adapter"]

[[configs.coding.delegation.routes]]
match = "When exploring"
kind = "explore"
profile = "pi"
"#;
    let problems = Config::check(Path::new("."), text).unwrap_err();
    let expected = [
        ("configs.coding.mcp[0]", "unknown MCP server \"missing\""),
        (
            "configs.coding.delegation.children[0]",
            "child profile \"adapter\" must use a Pi harness",
        ),
        (
            "configs.coding.delegation.routes[0].profile",
            "\"pi\" is not in children",
        ),
    ];
    assert_eq!(problems.len(), expected.len(), "{problems:?}");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("corral.toml");
    fs::write(&path, text).unwrap();
    let error = Config::load(&path).unwrap_err().to_string();
    for (key, message) in expected {
        assert!(
            problems
                .iter()
                .any(|problem| problem.key.as_deref() == Some(key) && problem.message == message)
        );
        assert!(error.contains(&format!("{key}: {message}")), "{error}");
    }
}
