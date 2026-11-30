use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::memo::*;
use crate::rev_sha;
use crate::tests::{init, sh};
use crate::work::invocations;

const CHILD_DIR: &str = "CORRAL_MEMO_TEST_CHILD_DIR";
const CHILD_REPO: &str = "CORRAL_MEMO_TEST_CHILD_REPO";
const CHILD_PAIRS: &str = "CORRAL_MEMO_TEST_CHILD_PAIRS";

/// A history of additions and a modification, all memoizable; returns every commit.
fn history(repo: &Path) -> Vec<String> {
    let mut commits = vec![rev_sha(repo, "HEAD").unwrap()];
    for i in 0..6 {
        match i {
            2 => fs::write(repo.join("a.txt"), "changed\n").unwrap(),
            _ => fs::write(repo.join(format!("f{i}.txt")), format!("{i}\n")).unwrap(),
        }
        sh(repo, &["add", "-A"]);
        sh(repo, &["commit", "-m", &format!("c{i}")]);
        commits.push(rev_sha(repo, "HEAD").unwrap());
    }
    commits
}

#[derive(Debug, PartialEq, Eq)]
struct Facts4 {
    paths: Vec<String>,
    renames: Vec<String>,
    base: String,
    landed: Vec<Vec<u8>>,
}

fn facts(memo: &Memo, repo: &Path, a: &str, b: &str) -> Facts4 {
    Facts4 {
        paths: memo.changed_paths_between(repo, a, b).unwrap(),
        renames: memo.changed_paths_with_renames(repo, a, b).unwrap(),
        base: memo.merge_base(repo, a, b).unwrap(),
        landed: memo.landed_paths(repo, a, b).unwrap(),
    }
}

fn all_facts(memo: &Memo, repo: &Path, commits: &[String]) -> Vec<Facts4> {
    let mut out = Vec::new();
    for (i, a) in commits.iter().enumerate() {
        for b in &commits[i + 1..] {
            out.push(facts(memo, repo, a, b));
        }
    }
    out
}

fn memo_bytes(dir: &Path) -> Vec<u8> {
    let files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1, "one memo file per repository: {files:?}");
    fs::read(&files[0]).unwrap()
}

fn copy_memo(from: &Path, to: &Path, bytes: &[u8]) {
    let name = fs::read_dir(from)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name();
    fs::create_dir_all(to).unwrap();
    fs::write(to.join(name), bytes).unwrap();
}

#[test]
fn stored_facts_are_served_by_a_fresh_load_without_git() {
    let (tmp, repo) = init();
    let commits = history(&repo);
    let expected = all_facts(&Memo::disabled(), &repo, &commits);
    let fill = tmp.path().join("fill");
    assert_eq!(all_facts(&Memo::new(&fill), &repo, &commits), expected);

    let copy = tmp.path().join("copy");
    copy_memo(&fill, &copy, &memo_bytes(&fill));
    let before = invocations();
    assert_eq!(all_facts(&Memo::new(&copy), &repo, &commits), expected);
    assert_eq!(invocations(), before, "every fact came from the memo");
    assert_eq!(memo_bytes(&copy), memo_bytes(&fill), "nothing was appended");
    assert!(expected[2].landed.contains(&b"a.txt".to_vec()));
}

#[test]
fn deleted_truncated_and_flipped_memos_recompute_identical_results() {
    let (tmp, repo) = init();
    let commits = history(&repo);
    let expected = all_facts(&Memo::disabled(), &repo, &commits);
    let fill = tmp.path().join("fill");
    all_facts(&Memo::new(&fill), &repo, &commits);
    let good = memo_bytes(&fill);

    let deleted = tmp.path().join("deleted");
    let before = invocations();
    assert_eq!(all_facts(&Memo::new(&deleted), &repo, &commits), expected);
    assert!(invocations() > before);

    let mut truncated = good.clone();
    truncated.truncate(good.len() - 3);
    let mut flipped = good.clone();
    let middle = good.len() / 2;
    flipped[middle] ^= 0x01;
    for (name, bytes) in [("truncated", truncated), ("flipped", flipped)] {
        let dir = tmp.path().join(name);
        copy_memo(&fill, &dir, &bytes);
        let file = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        let loaded = load(&file).unwrap();
        assert!(loaded.len() < load(&fill.join(file.file_name().unwrap())).unwrap().len());
        let before = invocations();
        assert_eq!(
            all_facts(&Memo::new(&dir), &repo, &commits),
            expected,
            "{name}"
        );
        assert!(
            invocations() > before,
            "{name}: the damaged record was recomputed"
        );
        assert_eq!(
            load(&file).unwrap(),
            load(&fill.join(file.file_name().unwrap())).unwrap()
        );
    }
}

#[test]
fn included_ancestry_is_served_without_git_but_exclusion_is_rechecked() {
    let (tmp, repo) = init();
    let commits = history(&repo);
    let (old, new) = (&commits[1], &commits[4]);
    let memo = Memo::new(tmp.path().join("memo"));
    assert!(memo.is_ancestor(&repo, old, new).unwrap());
    assert!(!memo.is_ancestor(&repo, new, old).unwrap());
    let before = invocations();
    assert!(memo.is_ancestor(&repo, old, new).unwrap());
    assert_eq!(invocations(), before, "a stored inclusion needs no git");
    assert!(!memo.is_ancestor(&repo, new, old).unwrap());
    assert_eq!(invocations(), before + 1, "an exclusion is never stored");
}

#[test]
fn revspecs_short_shas_and_other_repositories_are_never_served() {
    let (tmp, repo) = init();
    let commits = history(&repo);
    let (a, b) = (&commits[0], &commits[3]);
    let truth = Memo::disabled().changed_paths_between(&repo, a, b).unwrap();
    let dir = tmp.path().join("memo");
    let memo = Memo::new(&dir);
    let slot = memo.slot(&repo, Kind::Paths, a, b).unwrap();
    let file = memo.file_for(&repo).unwrap();
    fs::create_dir_all(&dir).unwrap();
    fs::write(&file, encode_record(&slot.prefix, b"poison\0")).unwrap();
    assert_eq!(memo.changed_paths_between(&repo, a, b).unwrap(), ["poison"]);

    let clone = tmp.path().join("clone");
    sh(
        tmp.path(),
        &[
            "clone",
            "-q",
            repo.to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );
    assert_ne!(memo.file_for(&clone), memo.file_for(&repo));
    assert_eq!(memo.changed_paths_between(&clone, a, b).unwrap(), truth);
    let foreign_dir = tmp.path().join("foreign");
    let foreign = Memo::new(&foreign_dir);
    let foreign_file = foreign.file_for(&clone).unwrap();
    fs::create_dir_all(&foreign_dir).unwrap();
    fs::copy(&file, &foreign_file).unwrap();
    let before = invocations();
    assert_eq!(foreign.changed_paths_between(&clone, a, b).unwrap(), truth);
    assert!(
        invocations() > before,
        "a record copied from another repository is not served"
    );

    let poisoned = fs::read(&file).unwrap();
    let short = (&a[..12], &b[..12]);
    for (older, newer) in [short, ("HEAD~3", "HEAD"), (a.as_str(), "main")] {
        let before = invocations();
        assert!(memo.slot(&repo, Kind::Paths, older, newer).is_none());
        assert!(memo.changed_paths_between(&repo, older, newer).is_err());
        assert!(
            memo.changed_paths_with_renames(&repo, older, newer)
                .is_err()
        );
        assert!(memo.merge_base(&repo, older, newer).is_err());
        let landed = memo.landed_paths(&repo, older, newer).unwrap();
        assert!(!landed.contains(&b"poison".to_vec()));
        assert!(
            invocations() > before,
            "{older} {newer} was computed by git"
        );
    }
    assert_eq!(fs::read(&file).unwrap(), poisoned, "nothing was memoized");
    assert_eq!(
        memo.landed_paths(&repo, short.0, short.1).unwrap(),
        Memo::disabled().landed_paths(&repo, a, b).unwrap()
    );
}

fn release_after_ready(
    children: &mut [std::process::Child],
) -> Vec<BufReader<std::process::ChildStdout>> {
    let mut readers = Vec::new();
    for child in children.iter_mut() {
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        while !line.trim_end().ends_with("MEMO-READY") {
            line.clear();
            assert!(
                reader.read_line(&mut line).unwrap() > 0,
                "child reached the barrier"
            );
        }
        readers.push(reader);
    }
    for child in children.iter_mut() {
        drop(child.stdin.take());
    }
    readers
}

/// Two processes fill one memo concurrently, released together by a stdin barrier; a reader
/// loads the file throughout and must only ever see complete records with reference payloads.
#[test]
fn concurrent_processes_append_only_valid_records() {
    if let (Some(dir), Some(repo)) = (std::env::var_os(CHILD_DIR), std::env::var_os(CHILD_REPO)) {
        let repo = PathBuf::from(repo);
        let memo = Memo::new(PathBuf::from(dir));
        let commits: Vec<_> = (0..=6)
            .rev()
            .map(|k| rev_sha(&repo, &format!("HEAD~{k}")).unwrap())
            .collect();
        assert!(
            memo.slot(&repo, Kind::Paths, &commits[0], &commits[1])
                .unwrap()
                .get()
                .is_none()
        );
        println!("MEMO-READY");
        std::io::stdout().flush().unwrap();
        std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
        all_facts(&memo, &repo, &commits);
        return;
    }
    let (tmp, repo) = init();
    let commits = history(&repo);
    let reference_dir = tmp.path().join("reference");
    all_facts(&Memo::new(&reference_dir), &repo, &commits);
    let name = fs::read_dir(&reference_dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name();
    let reference = load(&reference_dir.join(&name)).unwrap();

    let shared = tmp.path().join("shared");
    let mut children: Vec<_> = (0..2)
        .map(|_| {
            Command::new(std::env::current_exe().unwrap())
                .args(["memo_tests::concurrent_processes_append_only_valid_records"])
                .args(["--exact", "--nocapture", "--test-threads=1"])
                .env(CHILD_DIR, &shared)
                .env(CHILD_REPO, &repo)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap()
        })
        .collect();
    let mut readers = release_after_ready(&mut children);
    let file = shared.join(&name);
    let mut running = true;
    while running {
        running = children.iter_mut().any(|c| c.try_wait().unwrap().is_none());
        for (prefix, payload) in load(&file).unwrap() {
            assert_eq!(
                reference.get(&prefix),
                Some(&payload),
                "torn or foreign record served"
            );
        }
    }
    for (mut child, reader) in children.into_iter().zip(&mut readers) {
        reader.read_to_end(&mut Vec::new()).unwrap();
        assert!(child.wait().unwrap().success());
    }
    let bytes = fs::read(&file).unwrap();
    assert_eq!(bytes.last(), Some(&b'\n'));
    let records: Vec<_> = bytes
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .collect();
    assert!(records.len() >= reference.len());
    assert!(
        records.iter().all(|line| decode_record(line).is_some()),
        "every line is valid"
    );
    assert_eq!(load(&file).unwrap(), reference);
}

/// The pre-memo lesson command, run directly; sorted like `landed_paths`.
fn name_only(repo: &Path, a: &str, b: &str) -> Vec<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--name-only",
            "-z",
            a,
            b,
            "--",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = out.stdout.strip_suffix(&[0]).unwrap_or(&out.stdout);
    let mut names: Vec<_> = text
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(<[u8]>::to_vec)
        .collect();
    names.sort();
    names
}

type Pair<'a> = (&'a str, &'a str);

/// Memoized facts agree with uncached facts, and landed paths agree with the original command.
fn assert_current(memo: &Memo, repo: &Path, (a, b): Pair<'_>, step: &str) -> Facts4 {
    let uncached = facts(&Memo::disabled(), repo, a, b);
    assert_eq!(facts(memo, repo, a, b), uncached, "{step}: {a} {b}");
    assert_eq!(uncached.landed, name_only(repo, a, b), "{step}: {a} {b}");
    uncached
}

fn set(repo: &Path, key: &str, value: Option<&str>) {
    match value {
        Some(value) => sh(repo, &["config", key, value]),
        None => sh(repo, &["config", "--unset", key]),
    }
}

/// Warm representative pairs, then vary settings that can change a diff of the same SHAs.
/// Check affected pairs in this process and after reloading the same memo in a fresh process.
#[test]
fn settings_changes_never_serve_facts_computed_under_other_settings() {
    if let (Some(dir), Some(repo), Some(pairs)) = (
        std::env::var_os(CHILD_DIR),
        std::env::var_os(CHILD_REPO),
        std::env::var(CHILD_PAIRS).ok(),
    ) {
        let shas: Vec<_> = pairs.split(' ').collect();
        let (pairs, remainder) = shas.as_chunks::<2>();
        assert!(remainder.is_empty(), "each child pair has two SHAs");
        let memo = Memo::new(PathBuf::from(dir));
        for &[a, b] in pairs {
            assert_current(&memo, Path::new(&repo), (a, b), "fresh process");
        }
        return;
    }
    let (tmp, repo) = init();
    let mut commits = vec![rev_sha(&repo, "HEAD").unwrap()];
    let mut commit = |message: &str| {
        sh(&repo, &["add", "-A"]);
        sh(&repo, &["commit", "-q", "-m", message]);
        commits.push(rev_sha(&repo, "HEAD").unwrap());
    };
    fs::write(repo.join("old.rs"), "fn a() {}\nfn b() {}\nfn c() {}\n").unwrap();
    commit("add old.rs");
    sh(&repo, &["mv", "old.rs", "new.rs"]);
    commit("rename");
    let gitlink = format!("160000,{},submodule", commits[0]);
    sh(&repo, &["update-index", "--add", "--cacheinfo", &gitlink]);
    sh(&repo, &["commit", "-q", "-m", "gitlink"]);
    commits.push(rev_sha(&repo, "HEAD").unwrap());
    fs::write(repo.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    sh(&repo, &["add", "a.txt"]);
    sh(&repo, &["commit", "-q", "-m", "modify"]);
    commits.push(rev_sha(&repo, "HEAD").unwrap());
    let crlf: String = (0..100).map(|i| format!("line {i}\r\n")).collect();
    fs::write(repo.join("old.txt"), &crlf).unwrap();
    sh(&repo, &["add", "old.txt"]);
    sh(&repo, &["commit", "-q", "-m", "crlf text"]);
    commits.push(rev_sha(&repo, "HEAD").unwrap());
    sh(&repo, &["rm", "-q", "old.txt"]);
    fs::write(repo.join("new.txt"), crlf.replace("\r\n", "\n")).unwrap();
    sh(&repo, &["add", "new.txt"]);
    sh(&repo, &["commit", "-q", "-m", "delete crlf, add lf"]);
    commits.push(rev_sha(&repo, "HEAD").unwrap());
    sh(&repo, &["branch", "filtered"]);

    let pair = |a: usize, b: usize| (commits[a].as_str(), commits[b].as_str());
    let (add, rename, gitlink, modify, crlf_rename) =
        (pair(0, 1), pair(1, 2), pair(2, 3), pair(3, 4), pair(5, 6));
    let dir = tmp.path().join("memo");
    let memo = Memo::new(&dir);
    let check = |checkout: &Path, step: &str, pairs: &[Pair<'_>]| {
        let current: Vec<_> = pairs
            .iter()
            .map(|&pair| assert_current(&memo, checkout, pair, step))
            .collect();
        let shas: Vec<_> = pairs.iter().flat_map(|&(a, b)| [a, b]).collect();
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["memo_tests::settings_changes_never_serve_facts_computed_under_other_settings"])
            .args(["--exact", "--nocapture", "--test-threads=1"])
            .env(CHILD_DIR, &dir)
            .env(CHILD_REPO, checkout)
            .env(CHILD_PAIRS, shas.join(" "))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(
            status.success(),
            "{step}: a fresh process serves only current facts"
        );
        current
    };
    let check_gitlink = |checkout: &Path, step: &str, expected: &[&str]| {
        assert_eq!(
            check(checkout, step, &[gitlink])[0].paths.as_slice(),
            expected,
            "{step}: gitlink visibility"
        );
    };
    let check_crlf = |step: &str, expected: Vec<Vec<u8>>| {
        assert_eq!(
            check(&repo, step, &[crlf_rename])[0].landed,
            expected,
            "{step}: CRLF-to-LF rename detection"
        );
    };

    // Cover all change shapes once, including a mixed range, then revisit only affected pairs.
    let baseline = check(
        &repo,
        "default",
        &[add, rename, gitlink, modify, crlf_rename, pair(1, 6)],
    );
    assert_eq!(baseline[1].landed, [b"new.rs".to_vec()]);
    assert_eq!(baseline[2].paths, ["submodule"]);
    assert_eq!(
        baseline[3].paths,
        ["a.txt"],
        "the gitlink is unchanged after it lands"
    );
    assert_eq!(baseline[4].landed, [b"new.txt".to_vec()]);

    set(&repo, "diff.renames", Some("false"));
    assert_eq!(
        check(&repo, "diff.renames=false", &[rename])[0].landed,
        [b"new.rs".to_vec(), b"old.rs".to_vec()]
    );
    set(&repo, "diff.ignoreSubmodules", Some("all"));
    check_gitlink(&repo, "diff.ignoreSubmodules=all", &[]);
    set(&repo, "diff.ignoreSubmodules", None);
    set(&repo, "diff.renames", None);
    let restored = check(&repo, "local settings removed", &[rename, gitlink]);
    assert_eq!(restored[0], baseline[1]);
    assert_eq!(restored[1], baseline[2]);

    let gitmodules =
        "[submodule \"submodule\"]\n\tpath = submodule\n\turl = ./other\n\tignore = all\n";
    fs::write(repo.join(".gitmodules"), gitmodules).unwrap();
    check_gitlink(&repo, ".gitmodules ignore=all", &[]);
    fs::remove_file(repo.join(".gitmodules")).unwrap();
    check_gitlink(&repo, ".gitmodules removed", &["submodule"]);

    let target = tmp.path().join("target.cfg");
    let link = tmp.path().join("link.cfg");
    fs::write(&target, "[diff]\n\tignoreSubmodules = none\n").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    set(&repo, "include.path", Some(link.to_str().unwrap()));
    check_gitlink(&repo, "symlinked include, none", &["submodule"]);
    fs::write(&target, "[diff]\n\tignoreSubmodules = all\n").unwrap();
    check_gitlink(&repo, "symlinked include target rewritten to all", &[]);
    fs::write(&target, "[diff]\n\tignoreSubmodules = none\n").unwrap();
    check_gitlink(
        &repo,
        "symlinked include target rewritten to none",
        &["submodule"],
    );
    set(&repo, "include.path", None);

    let branch_cfg = tmp.path().join("branch.cfg");
    fs::write(&branch_cfg, "[diff]\n\tignoreSubmodules = all\n").unwrap();
    set(
        &repo,
        "includeIf.onbranch:filtered.path",
        branch_cfg.to_str(),
    );
    check_gitlink(&repo, "onbranch include on main", &["submodule"]);
    sh(&repo, &["checkout", "-q", "filtered"]);
    check_gitlink(&repo, "onbranch include on filtered", &[]);
    sh(&repo, &["checkout", "-q", "main"]);
    check_gitlink(&repo, "onbranch include back on main", &["submodule"]);

    let hostile = [
        ("diff.external", "false"),
        ("diff.boom.textconv", "false"),
        ("diff.renameLimit", "1"),
        ("diff.relative", "true"),
        ("diff.noprefix", "true"),
        ("core.abbrev", "12"),
    ];
    fs::write(repo.join(".gitattributes"), "* diff=boom\n").unwrap();
    for (key, value) in hostile {
        set(&repo, key, Some(value));
    }
    // First compute the settings-free CRLF addition under hostile settings, and also
    // exercise the settings-sensitive inexact rename.
    let hostile_pairs = [pair(4, 5), crlf_rename];
    check(
        &repo,
        "hostile diff drivers, abbreviation and rename limit",
        &hostile_pairs,
    );
    for (key, _) in hostile {
        set(&repo, key, None);
    }
    fs::remove_file(repo.join(".gitattributes")).unwrap();
    check(&repo, "hostile settings removed", &hostile_pairs);

    let binary_paths = || vec![b"new.txt".to_vec(), b"old.txt".to_vec()];
    let text_paths = || vec![b"new.txt".to_vec()];
    fs::write(repo.join(".gitattributes"), "* -diff\n").unwrap();
    check_crlf(".gitattributes * -diff", binary_paths());
    fs::remove_file(repo.join(".gitattributes")).unwrap();
    check_crlf(".gitattributes removed", text_paths());
    let info = repo.join(".git/info/attributes");
    fs::create_dir_all(info.parent().unwrap()).unwrap();
    fs::write(&info, "* -diff\n").unwrap();
    check_crlf("info/attributes * -diff", binary_paths());
    fs::remove_file(&info).unwrap();
    check_crlf("info/attributes removed", text_paths());
    fs::write(repo.join(".gitattributes"), "* diff=custom\n").unwrap();
    for (binary, expected) in [
        ("true", binary_paths()),
        ("false", text_paths()),
        ("true", binary_paths()),
    ] {
        set(&repo, "diff.custom.binary", Some(binary));
        check_crlf(&format!("diff.custom.binary={binary}"), expected);
    }
    set(&repo, "diff.custom.binary", None);
    fs::remove_file(repo.join(".gitattributes")).unwrap();
    check_crlf("custom driver removed", text_paths());

    let worktree = tmp.path().join("linked");
    sh(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            worktree.to_str().unwrap(),
            "main",
        ],
    );
    fs::write(worktree.join(".gitmodules"), gitmodules).unwrap();
    assert_eq!(
        memo.file_for(&worktree),
        memo.file_for(&repo),
        "one shared memo file"
    );
    check_gitlink(
        &worktree,
        "linked worktree with .gitmodules ignore=all",
        &[],
    );
    check_gitlink(&repo, "main worktree without .gitmodules", &["submodule"]);

    let served = invocations();
    for (a, b) in [add, modify] {
        facts(&memo, &repo, a, b);
    }
    assert_eq!(
        invocations(),
        served,
        "settings-free pairs are served from the memo"
    );
    facts(&memo, &repo, gitlink.0, gitlink.1);
    assert!(invocations() > served, "a gitlink pair is always computed");
}
