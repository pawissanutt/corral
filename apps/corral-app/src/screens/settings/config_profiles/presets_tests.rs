use super::*;

/// A preset naming a provider the workspace never logs in to would start a profile that
/// cannot run; one naming a missing set would be refused at Save.
#[test]
fn a_preset_takes_the_drafts_provider_model_and_only_an_existing_set() {
    let doc = document::parse(
        "[profiles.a]\nharness = \"pi\"\nmodel = \"anthropic/claude-sonnet-5-5\"\neffort = \"high\"\n\n[profiles.b]\nharness = \"pi\"\nmodel = \"openai-codex/gpt-6.2-sol\"\neffort = \"low\"\n\n[configs.readonly]\n",
    )
    .unwrap();
    let explorer = &PRESETS[0];
    assert_eq!(explorer.model_in(&doc), "openai-codex/gpt-6.2-sol");
    assert_eq!(PRESETS[2].model_in(&doc), "anthropic/claude-sonnet-5-5");
    let values = explorer.values(&doc);
    assert!(values.contains(&("config", "readonly".to_owned())));
    assert!(
        !PRESETS[1]
            .values(&doc)
            .iter()
            .any(|(key, _)| *key == "config")
    );
    let empty = document::parse("").unwrap();
    assert_eq!(explorer.model_in(&empty), explorer.model);
}
