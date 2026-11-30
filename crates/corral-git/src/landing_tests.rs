use std::{fs, path::Path};

use super::*;
use crate::tests::{init, sh, wt};

const INCOMING: &str = "incoming.txt";

fn advance(path: &Path) -> String {
    fs::write(path.join("a.txt"), "candidate tracked contents\n").unwrap();
    fs::write(path.join(INCOMING), "candidate new file\n").unwrap();
    assert!(commit_all(path, "candidate").unwrap());
    rev_sha(path, "HEAD").unwrap()
}

#[test]
fn exact_landing_updates_main_linked_and_unchecked_targets_to_the_pinned_commit() {
    for mode in ["main", "linked", "unchecked"] {
        let (tmp, repo) = init();
        let source = wt(&tmp, &repo, "source");
        let before = rev_sha(&repo, "HEAD").unwrap();
        let candidate = advance(&source);
        let checkout = match mode {
            "main" => Some(repo.clone()),
            "linked" => Some(wt(&tmp, &repo, mode)),
            _ => {
                sh(&repo, &["branch", mode]);
                None
            }
        };
        let expected_path = checkout.as_deref().unwrap_or(&repo);
        fs::write(expected_path.join("keep.txt"), "unrelated untracked file\n").unwrap();
        let _lock = landing_lock(&repo).unwrap();
        fast_forward_exact_guarded(&repo, mode, &before, &candidate, |path| {
            assert_eq!(
                path.canonicalize().unwrap(),
                expected_path.canonicalize().unwrap()
            );
            // A mutable candidate branch would land this later commit instead.
            fs::write(source.join(INCOMING), "not approved\n").unwrap();
            assert!(commit_all(&source, "new candidate").unwrap());
            Ok(())
        })
        .unwrap();
        assert_eq!(
            rev_sha(&repo, &format!("refs/heads/{mode}")).unwrap(),
            candidate
        );
        assert_eq!(
            fs::read_to_string(expected_path.join("keep.txt")).unwrap(),
            "unrelated untracked file\n"
        );
        if let Some(path) = checkout {
            assert_eq!(
                fs::read_to_string(path.join(INCOMING)).unwrap(),
                "candidate new file\n"
            );
            assert_eq!(git(&path, &["diff", "HEAD", "--"]).unwrap(), "");
        } else {
            assert!(!repo.join(INCOMING).exists());
            assert_eq!(rev_sha(&repo, "HEAD").unwrap(), before);
        }
    }
}

#[test]
fn exact_landing_refuses_a_target_move_even_if_the_candidate_still_fast_forwards_it() {
    let (tmp, repo) = init();
    let source = wt(&tmp, &repo, "source");
    let linked = wt(&tmp, &repo, "linked");
    sh(&repo, &["branch", "unchecked"]);
    let before = rev_sha(&repo, "HEAD").unwrap();
    sh(&source, &["commit", "--allow-empty", "-m", "intermediate"]);
    let intermediate = rev_sha(&source, "HEAD").unwrap();
    let candidate = advance(&source);
    let _lock = landing_lock(&repo).unwrap();
    for (target, path) in [("linked", &linked), ("unchecked", &repo)] {
        let target_ref = format!("refs/heads/{target}");
        let result = fast_forward_exact_guarded(&repo, target, &before, &candidate, |_| {
            sh(&repo, &["update-ref", &target_ref, &intermediate, &before]);
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(rev_sha(&repo, &target_ref).unwrap(), intermediate);
        assert_eq!(
            fs::read_to_string(path.join("a.txt")).unwrap(),
            "one\ntwo\n"
        );
        assert!(!path.join(INCOMING).exists());
        assert!(git(path, &["diff", "HEAD", "--"]).unwrap().is_empty());
    }
}

#[test]
fn exact_landing_protects_tracked_and_untracked_collisions_in_target_checkouts() {
    let (tmp, repo) = init();
    let source = wt(&tmp, &repo, "source");
    let linked = wt(&tmp, &repo, "linked");
    let before = rev_sha(&repo, "HEAD").unwrap();
    let candidate = advance(&source);
    let _lock = landing_lock(&repo).unwrap();
    for (target, checkout) in [("main", &repo), ("linked", &linked)] {
        let attempt = || fast_forward_exact_guarded(&repo, target, &before, &candidate, |_| Ok(()));
        // Both staged and unstaged changes to paths replaced by the commit.
        for staged in [false, true] {
            let tracked = checkout.join("a.txt");
            fs::write(&tracked, "owner's tracked edit\n").unwrap();
            if staged {
                sh(checkout, &["add", "a.txt"]);
            }
            let status = git(checkout, &["status", "--porcelain"]).unwrap();
            assert!(attempt().is_err());
            assert_eq!(rev_sha(checkout, "HEAD").unwrap(), before);
            assert_eq!(
                fs::read_to_string(tracked).unwrap(),
                "owner's tracked edit\n"
            );
            assert_eq!(git(checkout, &["status", "--porcelain"]).unwrap(), status);
            sh(
                checkout,
                &[
                    "restore",
                    "--source=HEAD",
                    "--staged",
                    "--worktree",
                    "a.txt",
                ],
            );
        }
        // read-tree refuses normal untracked collisions itself; ignored ones
        // need an explicit check because read-tree would overwrite them.
        let exclude = repo.join(".git/info/exclude");
        let prior = fs::read(&exclude).unwrap();
        for ignored in [false, true] {
            if ignored {
                fs::write(&exclude, format!("{INCOMING}\n")).unwrap();
            }
            let incoming = checkout.join(INCOMING);
            fs::write(&incoming, "owner's untracked file\n").unwrap();
            assert!(attempt().is_err());
            assert_eq!(rev_sha(checkout, "HEAD").unwrap(), before);
            assert_eq!(
                fs::read_to_string(&incoming).unwrap(),
                "owner's untracked file\n"
            );
            assert_eq!(
                fs::read_to_string(checkout.join("a.txt")).unwrap(),
                "one\ntwo\n"
            );
            fs::remove_file(incoming).unwrap();
        }
        fs::write(exclude, prior).unwrap();
        // Failure aborted the ref transaction and released its Git locks.
        attempt().unwrap();
        assert_eq!(rev_sha(checkout, "HEAD").unwrap(), candidate);
    }
}

#[test]
fn exact_landing_never_switches_to_an_unguarded_checkout() {
    let (tmp, repo) = init();
    let source = wt(&tmp, &repo, "source");
    let before = rev_sha(&repo, "HEAD").unwrap();
    let candidate = advance(&source);
    sh(&repo, &["branch", "target"]);
    let path = tmp.path().join("new checkout");
    let _lock = landing_lock(&repo).unwrap();
    let result = fast_forward_exact_guarded(&repo, "target", &before, &candidate, |selected| {
        assert_eq!(selected, repo);
        sh(
            &repo,
            &["worktree", "add", path.to_str().unwrap(), "target"],
        );
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(rev_sha(&path, "HEAD").unwrap(), before);
    assert!(!path.join(INCOMING).exists());
}

#[test]
fn exact_landing_refuses_a_branch_reserved_by_a_detached_rebase() {
    let (tmp, repo) = init();
    let source = wt(&tmp, &repo, "source");
    let linked = wt(&tmp, &repo, "target");
    let before = rev_sha(&linked, "HEAD").unwrap();
    let candidate = advance(&source);
    sh(&linked, &["checkout", "--detach"]);
    let admin = git(&linked, &["rev-parse", "--absolute-git-dir"]).unwrap();
    let rebase = Path::new(admin.trim_end()).join("rebase-merge");
    fs::create_dir(&rebase).unwrap();
    fs::write(rebase.join("head-name"), "refs/heads/target\n").unwrap();

    let _lock = landing_lock(&repo).unwrap();
    assert!(fast_forward_exact_guarded(&repo, "target", &before, &candidate, |_| Ok(())).is_err());
    assert_eq!(rev_sha(&repo, "refs/heads/target").unwrap(), before);
    fs::remove_dir_all(rebase).unwrap();
    fast_forward_exact_guarded(&repo, "target", &before, &candidate, |_| Ok(())).unwrap();
    assert_eq!(rev_sha(&repo, "refs/heads/target").unwrap(), candidate);
    assert_eq!(rev_sha(&linked, "HEAD").unwrap(), before);
}

#[test]
fn exact_landing_refuses_a_replacement_installed_after_checkout_selection() {
    let (tmp, repo) = init();
    let source = wt(&tmp, &repo, "source");
    let before = rev_sha(&repo, "HEAD").unwrap();
    let candidate = advance(&source);
    let _lock = landing_lock(&repo).unwrap();
    let result = fast_forward_exact_guarded(&repo, "main", &before, &candidate, |path| {
        sh(path, &["replace", &candidate, &before]);
        sh(path, &["pack-refs", "--all"]);
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(rev_sha(&repo, "HEAD").unwrap(), before);
    assert_eq!(
        fs::read_to_string(repo.join("a.txt")).unwrap(),
        "one\ntwo\n"
    );
    assert!(!repo.join(INCOMING).exists());
}

#[test]
fn exact_landing_rejects_a_non_fast_forward_and_symbolic_target() {
    let (tmp, repo) = init();
    let source = wt(&tmp, &repo, "source");
    let before = rev_sha(&repo, "HEAD").unwrap();
    let candidate = advance(&source);
    sh(
        &repo,
        &["symbolic-ref", "refs/heads/alias", "refs/heads/main"],
    );
    let _lock = landing_lock(&repo).unwrap();
    // The requested old ref is current, but the proposed move would go backwards.
    assert!(fast_forward_exact_guarded(&repo, "source", &candidate, &before, |_| Ok(())).is_err());
    assert_eq!(rev_sha(&source, "HEAD").unwrap(), candidate);
    // Updating a symbolic branch must neither dereference nor replace it.
    assert!(fast_forward_exact_guarded(&repo, "alias", &before, &candidate, |_| Ok(())).is_err());
    assert_eq!(
        symbolic_branch(&repo, "refs/heads/alias")
            .unwrap()
            .as_deref(),
        Some("refs/heads/main")
    );
    assert_eq!(rev_sha(&repo, "HEAD").unwrap(), before);
}
