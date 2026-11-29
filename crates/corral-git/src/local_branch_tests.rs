use super::*;

#[test]
fn local_branch_validation_does_not_fetch_a_missing_promisor_commit() {
    let origin = tempfile::tempdir().unwrap();
    git(origin.path(), &["init", "-q", "-b", "main"]).unwrap();
    git(
        origin.path(),
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.test",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "--allow-empty",
            "-qm",
            "base",
        ],
    )
    .unwrap();
    let commit = rev_sha(origin.path(), "HEAD").unwrap();
    assert!(local_branch_has_commit(origin.path(), "main").unwrap());

    let checkout = tempfile::tempdir().unwrap();
    let checkout = checkout.path();
    git(checkout, &["init", "-q", "-b", "main"]).unwrap();
    let url = format!("file://{}", origin.path().display());
    for (key, value) in [
        ("remote.origin.url", url.as_str()),
        ("remote.origin.promisor", "true"),
        ("protocol.file.allow", "always"),
    ] {
        git(checkout, &["config", key, value]).unwrap();
    }
    // Name the promised base without copying its object to the checkout.
    std::fs::write(checkout.join(".git/refs/heads/main"), format!("{commit}\n")).unwrap();
    assert!(!matches!(
        local_branch_has_commit(checkout, "main"),
        Ok(true)
    ));
    let objects = checkout.join(".git/objects");
    assert!(objects.join("pack").read_dir().unwrap().next().is_none());
    assert!(!objects.join(&commit[..2]).join(&commit[2..]).exists());
}
