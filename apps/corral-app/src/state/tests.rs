use super::*;
use crate::model::devices::{BrowserPairing, PairBrowser};

#[test]
fn offline_cached_namespace_survives_session_invalidation() {
    let mut feed = daemon::Feed {
        store: Some("/workspace/.corral".into()),
        ..Default::default()
    };
    feed.capabilities.insert(corral_protocol::TASKS_V1.into());
    feed.mark_stale();
    feed.link = daemon::Link::Down;
    assert!(feed.session.is_none());
    assert!(cached_namespace(&feed));
    feed.capabilities.clear();
    assert!(!cached_namespace(&feed));
    feed.board.complete = true;
    assert!(cached_namespace(&feed));
    feed.store = None;
    assert!(!cached_namespace(&feed));
}

/// A browser without a saved pairing showed Now's skeletons and "corrald is not reachable"
/// while it dialed nothing: with no paired marker it opens Connection's pairing form at once
/// and says it is not paired; with the marker it still connects (and may be unreachable).
#[test]
fn unpaired_browser_opens_the_pairing_form_and_does_not_call_corrald_unreachable() {
    for form in [Form::Desktop, Form::Phone] {
        let mut nav = NavState::new(form);
        nav.destination = Destination::Home;
        let configured = crate::client::saved_pairing(None);
        let (data, feed) = startup(&mut nav, true, configured, Ok(None));
        assert_eq!(nav.destination, Destination::Settings);
        assert_eq!(nav.settings, SettingsSection::Connection);
        assert_eq!(data, DataState::Disconnected);
        assert!(matches!(
            crate::model::devices::pair_browser(&feed),
            PairBrowser::Form { prefilled: false }
        ));
        for client in [
            crate::model::devices::PairClient::Browser,
            crate::model::devices::PairClient::Native,
        ] {
            let guide = crate::model::settings::connect::pair_guide(&feed, client, None);
            let empty = crate::model::settings::connect::unavailable(&feed, Some(client));
            for line in [guide.status, empty.reason] {
                assert!(!line.contains("reachable"), "{line}");
            }
        }
        let mut nav = NavState::new(form);
        let (data, _) = startup(
            &mut nav,
            true,
            crate::client::saved_pairing(Some("1")),
            Ok(None),
        );
        assert_eq!(data, DataState::Daemon);
    }
}

#[test]
fn restart_never_restores_the_fixture_preview() {
    for form in [Form::Desktop, Form::Terminal] {
        let mut nav = NavState::new(form);
        let (data, _) = startup(&mut nav, false, false, Ok(None));
        assert_eq!(data, DataState::Disconnected);
        let (data, _) = startup(&mut nav, false, true, Ok(None));
        assert_eq!(data, DataState::Daemon);
    }
}

#[test]
fn explicit_pairing_link_overrides_old_identity_and_preferences_in_every_form() {
    for form in [Form::Desktop, Form::Terminal, Form::Phone] {
        let mut nav = NavState::new(form);
        let (_, feed) = startup(
            &mut nav,
            true,
            true,
            Ok(Some("corral-pair-1.fixture".into())),
        );
        assert_eq!(nav.destination, Destination::Settings);
        assert_eq!(nav.settings, SettingsSection::Connection);
        assert_eq!(nav.section_opens, 1);
        assert_eq!(feed.pairing_code.as_deref(), Some("corral-pair-1.fixture"));
        assert!(feed.browser_pairing_pending());
        assert_eq!(feed.browser_pairing, BrowserPairing::Idle);
        assert!(matches!(
            crate::model::devices::pair_browser(&feed),
            PairBrowser::Form { .. }
        ));
        assert_eq!(feed.link, daemon::Link::Connecting);
    }
}

#[test]
fn uncleared_link_is_visibly_blocked_and_normal_startup_stays_unchanged() {
    let mut nav = NavState::new(Form::Phone);
    let (_, feed) = startup(&mut nav, true, true, Err("cannot clear fragment"));
    assert_eq!(nav.settings, SettingsSection::Connection);
    assert!(feed.browser_pairing_pending());
    assert_eq!(feed.pairing_code, None);
    assert_eq!(
        crate::model::devices::pair_browser(&feed),
        PairBrowser::Blocked {
            line: "cannot clear fragment"
        },
    );
    let (data, feed) = startup(&mut nav, true, true, Ok(None));
    assert_eq!(data, DataState::Daemon);
    assert!(!feed.browser_pairing_pending());
}
