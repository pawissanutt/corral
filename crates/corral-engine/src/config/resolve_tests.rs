use std::path::Path;

use serde_json::json;

use super::*;

#[test]
fn resolves_inherited_profile_config_and_children() {
    let config = Config::check(
        Path::new("."),
        r#"
[mcp.servers.docs]
command = "docs-mcp"

[mcp.servers.unused]
command = "unused-mcp"

[configs.base]
mcp = ["docs"]
build = { max_parallel = 3 }
skills = { user_dirs = ["parent"], repo_dirs = ["not inherited"] }

[configs.base.delegation]
children = ["trace"]
default_child = "trace"

[[configs.base.delegation.routes]]
match = "Trace code paths"
kind = "explore"
profile = "trace"
strategy = "prefer_child"

[configs.coding]
extends = "base"
skills = { user_dirs = ["child"] }

[profiles.sol]
harness = "pi"
model = "openai-codex/example"
effort = "medium"
args = ["--quiet"]
fallback = ["openai/example"]
config = "coding"
description = "Not inherited"

[profiles.sol-high]
extends = "sol"
effort = "high"

[profiles.trace-base]
harness = "pi"
model = "openai-codex/trace"
effort = "low"
service_tier = "priority"

[profiles.trace]
extends = "trace-base"
description = "Bounded read-only exploration"
"#,
    )
    .unwrap();
    let resolved = config.resolve_profile("sol-high").unwrap();
    let serialized = serde_json::to_string(&resolved).unwrap();
    let (payload, _) = serialized.rsplit_once(",\"digest\":").unwrap();
    assert_eq!(
        resolved.digest,
        format!("{:x}", Sha256::digest(format!("{payload}}}")))
    );
    assert_eq!(
        serde_json::to_value(&resolved).unwrap(),
        json!({
            "v": 1, "name": "sol-high", "extends": "sol", "harness": "pi", "kind": "pi",
            "harness_digest": resolved.harness_digest,
            "model": "openai-codex/example", "effort": "high", "mode": null, "args": ["--quiet"],
            "fallback": ["openai/example"], "service_tier": null, "description": null,
            "config": {
                "name": "coding",
                "mcp": { "servers": { "docs": { "command": "docs-mcp" } } },
                "build": { "max_parallel": 3 }, "skills": { "user_dirs": ["child"] },
                "delegation": {
                    "children": [{ "name": "trace", "model": "openai-codex/trace", "effort": "low",
                        "service_tier": "priority", "description": "Bounded read-only exploration" }],
                    "default_child": "trace", "review_child": null, "mode": "standard",
                    "routes": [{ "match": "Trace code paths", "kind": "explore", "profile": "trace",
                        "strategy": "prefer_child" }],
                },
            },
            "digest": resolved.digest,
        })
    );
}

#[test]
fn editing_a_same_named_harness_command_changes_profile_digest() {
    let mut config = Config::default();
    let before = config.resolve_profile("pi").unwrap();
    config.harnesses.get_mut("pi").unwrap().command = "different-pi-wrapper {model_args}".into();
    let after = config.resolve_profile("pi").unwrap();
    assert_ne!(before.digest, after.digest);
}
