use std::fs;

use super::{Config, ConfigFile, read, revision};
#[cfg(unix)]
use super::{FileChange, StaleRevision, write};

#[test]
fn config_tables_merge_but_duplicate_keys_name_both_files() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let state = root.path().join(".corral-next");
    fs::create_dir_all(state.join("config"))?;
    let main = state.join("corral.toml");
    let fragment = state.join("config/defaults.toml");
    fs::write(&main, "[defaults]\nprofile = 'pi'\n")?;
    fs::write(&fragment, "[defaults]\nmax_rounds = 7\n")?;

    let files = read(&state)?;
    for config in [
        Config::load(&main)?,
        Config::check_files(root.path(), &files).unwrap(),
    ] {
        assert_eq!(config.defaults.profile.as_deref(), Some("pi"));
        assert_eq!(config.defaults.max_rounds, 7);
    }

    fs::write(&fragment, "[defaults]\nprofile = 'generic'\n")?;
    let problems = Config::check_files(root.path(), &read(&state)?).unwrap_err();
    let [problem] = problems.as_slice() else {
        panic!("expected one overlap, got {problems:?}")
    };
    assert_eq!(problem.key.as_deref(), Some("defaults.profile"));
    assert_eq!(
        problem.message,
        "set in both corral.toml and config/defaults.toml"
    );
    assert!(Config::load(&main).is_err());
    Ok(())
}

#[test]
fn config_revision_for_corral_toml_alone_is_sha256_of_bytes() {
    let files = [ConfigFile {
        name: "corral.toml".into(),
        text: "[limits]\nrunning = 7\n".into(),
    }];
    assert_eq!(
        revision(&files),
        "2507e016e6e3cfce21d162fc75e8354ada8f7a943566b8a1d2621608b39f5f6a"
    );
}

#[cfg(unix)]
#[test]
fn config_set_write_with_a_stale_revision_never_changes_any_file() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let state = root.path().join(".corral-next");
    fs::create_dir_all(state.join("config"))?;
    fs::write(state.join("corral.toml"), "[defaults]\nprofile = 'pi'\n")?;
    fs::write(state.join("config/limits.toml"), "[limits]\nrunning = 7\n")?;
    let old_revision = revision(&read(&state)?);
    fs::write(state.join("config/limits.toml"), "[limits]\nrunning = 8\n")?;
    let before = read(&state)?;
    let changes = [
        FileChange {
            name: "corral.toml".into(),
            text: Some("[defaults]\nprofile = 'generic'\n".into()),
        },
        FileChange {
            name: "config/limits.toml".into(),
            text: None,
        },
        FileChange {
            name: "config/new.toml".into(),
            text: Some("[limits]\nrunning = 9\n".into()),
        },
    ];
    let error = write(&state, &old_revision, &changes).unwrap_err();
    assert!(error.is::<StaleRevision>(), "{error:#}");
    assert_eq!(read(&state)?, before);
    Ok(())
}
