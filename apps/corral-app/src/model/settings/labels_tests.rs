use super::*;
use crate::model::{
    preview,
    settings::{document, form},
};

#[test]
fn the_sample_setting_forms_do_not_fall_back_to_raw_keys() {
    let sample = preview::feed(1_800_000_000, String::new(), String::new(), None);
    let view = document::parse(&format!(
        "{}\n[[routing]]\nprofile = 'omp-sol'\n[automation.agents.digest]\nprofile = 'pi-luna'\n[automation.rules.weekly]\nagent = 'digest'\n",
        sample.sample_config.as_deref().unwrap()
    ))
    .unwrap();
    let mut seen = 0;
    for key in form::anchors(&view) {
        match key.0.as_slice() {
            [Seg::Key(root), Seg::Key(_)]
                if matches!(
                    root.as_str(),
                    "projects" | "profiles" | "harnesses" | "extensions" | "configs"
                ) =>
            {
                continue;
            }
            [.., Seg::Index(_)] => continue,
            _ => {}
        }
        assert!(label(&key).is_some(), "missing label for {key}");
        seen += 1;
    }
    assert!(seen > 0);
}

#[test]
fn every_home_opens_a_part_of_its_own_section() {
    use Home::*;
    for home in [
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
    ] {
        let (section, part) = home.place();
        assert!(
            part.is_none_or(|part| part.section() == section),
            "{home:?}"
        );
    }
}

#[test]
fn app_startup_and_only_the_worker_default_move_out_of_limits() {
    assert_eq!(home(&Path::of(&["startup", "build_profile"])), Home::Who);
    assert_eq!(home(&Path::of(&["defaults", "profile"])), Home::Who);
    assert_eq!(
        home(&Path::of(&["defaults", "auto_dispatch"])),
        Home::Limits
    );
}
