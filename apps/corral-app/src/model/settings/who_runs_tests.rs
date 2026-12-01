use super::*;
use corral_protocol::rows::SettingsSnapshot;

#[test]
fn build_follows_terminal_only_when_the_build_key_is_absent() {
    let view = "[startup]\nprofile = 'main'\n[profiles.main]\nharness = 'pi'\nmodel = 'openai-codex/sol'\n";
    let feed = Feed::default();
    let build = |text: &str| {
        table(&text.parse().unwrap(), &feed)
            .into_iter()
            .find(|row| row.job == Job::BuildApp)
            .unwrap()
    };
    let inherited = build(view);
    assert_eq!(inherited.profile.as_deref(), Some("main"));
    assert_eq!(inherited.model.as_deref(), Some("openai-codex/sol"));
    assert_eq!(inherited.source, Source::InheritedStartup);
    assert_eq!(inherited.key, Some(Path::of(&["startup", "build_profile"])));
    let suppressed = build(&view.replacen("[startup]", "[startup]\nbuild_profile = ''", 1));
    assert_eq!(suppressed.profile, None);
    assert_eq!(suppressed.source, Source::ExplicitNone);
}

#[test]
fn ask_uses_the_daemon_choice_only_until_a_draft_sets_it() {
    let feed = Feed {
        settings: Some(SettingsSnapshot {
            ask_chat_profile: Some("live".into()),
            ..SettingsSnapshot::default()
        }),
        ..Feed::default()
    };
    let ask = &table(&DocumentMut::new(), &feed)[0];
    assert_eq!(ask.profile.as_deref(), Some("live"));
    assert_eq!(ask.source, Source::Daemon);
    let draft = "[startup]\nask_profile = 'draft'".parse().unwrap();
    let ask = &table(&draft, &feed)[0];
    assert_eq!(ask.profile.as_deref(), Some("draft"));
    assert!(matches!(ask.source, Source::Set(_)));
}

#[test]
fn clearing_the_ask_override_does_not_show_it_as_the_fallback() {
    let draft = "[defaults]\nprofile = 'pi'\n[profiles.custom]\nharness = 'pi'\n";
    let saved: DocumentMut = format!("{draft}[startup]\nask_profile = 'custom'\n")
        .parse()
        .unwrap();
    let feed = Feed {
        settings: Some(SettingsSnapshot {
            config: document::json(&saved),
            ask_chat_profile: Some("custom".into()),
            ..SettingsSnapshot::default()
        }),
        ..Feed::default()
    };
    let draft = draft.parse().unwrap();
    let ask = &table(&draft, &feed)[0];
    assert_eq!(ask.profile, None);
    assert_eq!(ask.source, Source::OnSave);
    for view in [&saved, &draft] {
        let ask = &table(view, &feed)[0];
        let default = offers(view, &feed, ask)
            .into_iter()
            .find(|offer| offer.pick == Pick::Default)
            .unwrap();
        assert!(!default.label.contains("custom"));
    }
}

#[test]
fn build_review_uses_the_builds_effective_delegation_not_default_child() {
    let view = r#"
[startup]
build_profile = 'worker'
[profiles.worker]
harness = 'pi'
config = 'coding'
[configs.coding]
extends = 'base'
[configs.base.delegation]
children = ['deep']
default_child = 'deep'
[profiles.deep]
harness = 'pi'
"#;
    let review = |text: &str| {
        table(&text.parse().unwrap(), &Feed::default())
            .into_iter()
            .find(|row| row.job == Job::BuildReview)
            .unwrap()
    };
    let default = review(view);
    assert_eq!(default.source, Source::BuiltIn);
    assert_eq!(default.profile, None);
    let named = review(&view.replace("default_child = 'deep'", "review_child = 'deep'"));
    assert_eq!(named.profile.as_deref(), Some("deep"));
    assert_eq!(
        named.source,
        Source::Set(configs::path("base", &["delegation", "review_child"]))
    );
    assert_eq!(
        named.key,
        Some(configs::path("coding", &["delegation", "review_child"]))
    );
}

#[test]
fn an_acp_profile_can_build_but_cannot_run_pi_only_jobs() {
    let view =
        "[harnesses.external]\nacp_argv = ['agent']\n[profiles.external]\nharness = 'external'"
            .parse()
            .unwrap();
    let choice = |job| {
        choices(&view, &Feed::default(), job)
            .into_iter()
            .find(|choice| choice.name == "external")
            .unwrap()
    };
    assert!(choice(Job::BuildApp).enabled);
    assert!(choice(Job::TaskWorkers).enabled);
    for job in [Job::AskChat, Job::Terminal, Job::BuildReview] {
        let choice = choice(job);
        assert!(!choice.enabled && choice.reason.is_some());
    }
}
