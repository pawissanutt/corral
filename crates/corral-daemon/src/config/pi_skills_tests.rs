use super::*;
use std::{fs, os::unix::fs::symlink};
const BODY: &str = "---\nname: programming\ndescription: Test skill\n---\nOriginal\n";

#[test]
fn duplicate_user_root_spends_its_entry_budget_once() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::write(root.path().join("SKILL.md"), BODY)?;
    let mut scan = Scan {
        entries: Vec::new(),
        paths: HashSet::new(),
        roots: HashSet::new(),
        visited: 4095,
    };
    scan.root(root.path(), PiSkillSource::User)?;
    scan.root(&root.path().join("."), PiSkillSource::User)?;
    assert_eq!(scan.visited, 4096);
    assert_eq!(scan.entries.len(), 1);
    Ok(())
}

#[test]
fn catalog_save_and_toggle_use_pis_plain_scalar_name() -> Result<()> {
    const SKILL: &str =
        include_str!("../../../../packages/corral-pi/test/fixtures/skills/team/SKILL.md");
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let state = root.join(crate::STATE_DIR);
    fs::create_dir(&state)?;
    let skills = root.join("custom");
    fs::create_dir_all(skills.join("team"))?;
    let path = skills.join("team/SKILL.md");
    fs::write(&path, SKILL)?;
    const MERGE: &str =
        include_str!("../../../../packages/corral-pi/test/fixtures/skills/merge-name/SKILL.md");
    fs::create_dir(skills.join("merge-name"))?;
    fs::write(skills.join("merge-name/SKILL.md"), MERGE)?;
    fs::write(
        state.join("corral.toml"),
        format!(
            "[configs.main.skills]\nuser_dirs = [{}]\n",
            toml_edit::Value::from(skills.to_str().unwrap())
        ),
    )?;
    let before = catalog(
        root,
        PiSkillsRequest {
            config: "main".into(),
            project: None,
        },
    )?;
    assert!(before.skills.iter().any(|r| r.name == "merge-name"));
    assert!(!before.skills.iter().any(|r| r.name == "<<"));
    let row = before.skills.iter().find(|r| r.name == "0b101").unwrap();
    let detail = get(
        root,
        PiSkillGet {
            config: "main".into(),
            project: None,
            id: row.id.clone(),
        },
    )?;
    let put_req = |text: String| PiSkillPut {
        config: "main".into(),
        project: None,
        id: row.id.clone(),
        revision: detail.revision.clone(),
        text,
    };
    assert!(put(root, put_req(SKILL.replace("name: 0b101", "name: team"))).is_err());
    let duplicate = SKILL.replace(
        "description:",
        "metadata: {version: 1, version: 2}\ndescription:",
    );
    let aliases = SKILL.replace(
        "description:",
        &format!(
            "label: &label shared\nmetadata: [{}]\ndescription:",
            ["*label"; 100].join(",")
        ),
    );
    let early_delimiter = SKILL.replace("description:", "---note: draft\ndescription:");
    for invalid in [
        duplicate,
        aliases,
        format!("\u{feff}\u{feff}{SKILL}"),
        early_delimiter,
    ] {
        assert!(put(root, put_req(invalid)).is_err());
        assert_eq!(fs::read_to_string(&path)?, SKILL);
    }
    // Pi also accepts lone CR as a line ending. Keep the original bytes when saving.
    let updated = format!("{SKILL}\nUpdated.").replace('\n', "\r");
    put(root, put_req(updated.clone()))?;
    assert_eq!(fs::read_to_string(&path)?, updated);
    toggle(
        root,
        PiSkillToggle {
            config: "main".into(),
            project: None,
            name: row.name.clone(),
            enabled: false,
            revision: before.revision,
        },
    )?;
    assert_eq!(policy(&Settings::read(root, "main")?)?.disabled, ["0b101"]);
    Ok(())
}

#[test]
fn project_edit_is_revision_checked_and_refuses_links() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let state = root.join(crate::STATE_DIR);
    let path = root.join("repo/.agents/skills/nested/demo/SKILL.md");
    fs::create_dir(&state)?;
    fs::create_dir_all(path.parent().context("Missing skill parent directory")?)?;
    fs::write(
        state.join("corral.toml"),
        "[projects.demo]\npath = 'repo'\n[configs.main]\n",
    )?;
    fs::write(&path, BODY)?;
    let skill_root = root.join("repo/.agents/skills");
    fs::write(
        skill_root.join("bad.md"),
        BODY.replace("programming", "\" padded \""),
    )?;
    fs::write(skill_root.join(".ignore"), "a/\n")?;
    for folder in ["a", "z"] {
        fs::create_dir(skill_root.join(folder))?;
        fs::write(
            skill_root.join(folder).join("SKILL.md"),
            BODY.replace("programming", "local-name"),
        )?;
    }
    let project = || Some("demo".into());
    let entries = catalog(
        root,
        PiSkillsRequest {
            config: "main".into(),
            project: project(),
        },
    )?
    .skills;
    assert!(!entries.iter().any(|e| e.name.contains("padded")));
    let candidates: Vec<_> = entries.iter().filter(|e| e.name == "local-name").collect();
    assert_eq!(candidates.len(), 2);
    assert!(candidates.iter().all(|e| e.enabled && !e.shadowed));
    let entry = entries
        .iter()
        .find(|e| e.path == path.to_str().unwrap())
        .unwrap();
    assert!(entry.shadowed && entry.editable && !entry.enabled);
    let request = || PiSkillGet {
        config: "main".into(),
        project: project(),
        id: entry.id.clone(),
    };
    let before = get(root, request())?;
    assert_eq!(before.text, BODY);
    assert!(
        get(
            root,
            PiSkillGet {
                config: "main".into(),
                project: None,
                ..request()
            }
        )
        .is_err()
    );
    assert!(
        get(
            root,
            PiSkillGet {
                id: path.display().to_string(),
                ..request()
            }
        )
        .is_err()
    );
    let change = |rev: &str| PiSkillPut {
        config: "main".into(),
        project: project(),
        id: entry.id.clone(),
        text: BODY.replace("Original", "Updated"),
        revision: rev.into(),
    };
    assert!(
        put(
            root,
            PiSkillPut {
                text: BODY.replace("programming", "renamed"),
                ..change(&before.revision)
            }
        )
        .is_err()
    );
    let saved = put(root, change(&before.revision))?;
    assert_eq!(saved.text, fs::read_to_string(&path)?);
    assert_eq!(saved.revision, get(root, request())?.revision);
    assert_eq!(
        put(root, change(&before.revision))
            .err()
            .unwrap()
            .to_string(),
        STALE
    );
    let alias = root.join("alias");
    fs::hard_link(&path, &alias)?;
    assert!(put(root, change(&saved.revision)).is_err());
    fs::remove_file(&path)?;
    symlink(&alias, &path)?;
    assert!(get(root, request()).is_err());
    assert!(put(root, change(&saved.revision)).is_err());
    assert_eq!(fs::read_to_string(alias)?, saved.text);
    Ok(())
}

#[test]
fn policy_toggles_preserve_unrelated_settings_and_required_procedures() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let state = root.join(crate::STATE_DIR);
    let user = root.join("user");
    fs::create_dir(&state)?;
    fs::create_dir(&user)?;
    fs::write(
        user.join("extra.md"),
        BODY.replace("programming", "Team-Notes"),
    )?;
    let path = state.join("corral.toml");
    let unrelated = "[configs.main.hosted_tools]\nweb_search = 'off'\n";
    fs::write(
        &path,
        format!(
            "{unrelated}[configs.main.skills]\nuser_dirs = [{}]\ndisabled = ['corral-worker']\n",
            toml_edit::Value::from(user.to_str().unwrap())
        ),
    )?;
    let before = catalog(
        root,
        PiSkillsRequest {
            config: "main".into(),
            project: None,
        },
    )?;
    let request = |name: &str, revision: &str| PiSkillToggle {
        config: "main".into(),
        project: None,
        name: name.into(),
        enabled: false,
        revision: revision.into(),
    };
    let shipped = get(
        root,
        PiSkillGet {
            config: "main".into(),
            project: None,
            id: "shipped:programming".into(),
        },
    )?;
    assert!(shipped.text.starts_with("---"));
    assert!(
        put(
            root,
            PiSkillPut {
                config: "main".into(),
                project: None,
                id: shipped.id,
                text: BODY.into(),
                revision: shipped.revision
            }
        )
        .is_err()
    );
    assert!(
        before
            .skills
            .iter()
            .any(|s| s.name == "Team-Notes" && s.editable)
    );
    assert!(
        before
            .skills
            .iter()
            .any(|s| s.name == "corral-worker" && s.enabled && s.required)
    );
    assert!(toggle(root, request("corral-worker", &before.revision)).is_err());
    let after = toggle(root, request("corral-diagrams", &before.revision))?;
    assert!(
        after
            .skills
            .iter()
            .any(|s| s.name == "corral-diagrams" && !s.enabled && !s.required)
    );
    assert!(toggle(root, request("Team-Notes", &before.revision)).is_err());
    assert!(toggle(root, request("unknown", &after.revision)).is_err());
    let after = toggle(root, request("Team-Notes", &after.revision))?;
    assert!(
        after
            .skills
            .iter()
            .any(|s| s.name == "Team-Notes" && !s.enabled)
    );
    fs::write(
        user.join("worker.md"),
        BODY.replace("programming", "corral-worker"),
    )?;
    let mut enable = request("corral-worker", &after.revision);
    enable.enabled = true;
    let enabled = toggle(root, enable)?;
    let disabled = toggle(root, request("corral-worker", &enabled.revision))?;
    assert!(
        disabled
            .skills
            .iter()
            .any(|s| s.name == "corral-worker" && !s.required && !s.enabled)
    );
    assert!(
        disabled
            .skills
            .iter()
            .any(|s| s.name == "corral-worker" && s.required && s.enabled)
    );
    assert!(fs::read_to_string(&path)?.starts_with(unrelated));
    for invalid in ["relative", "/", "~/"] {
        let invalid_doc = format!("[configs.main.skills]\nuser_dirs = ['{invalid}']\n");
        fs::write(&path, &invalid_doc)?;
        assert!(
            catalog(
                root,
                PiSkillsRequest {
                    config: "main".into(),
                    project: None
                }
            )
            .is_err()
        );
        let revision = Settings::read(root, "main")?.revision();
        assert!(toggle(root, request("frontend", &revision)).is_err());
        assert_eq!(fs::read_to_string(&path)?, invalid_doc);
    }
    Ok(())
}
