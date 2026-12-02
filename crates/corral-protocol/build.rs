use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

const COMMIT_ENV: &str = "CORRAL_BUILD_COMMIT";
const DATE_ENV: &str = "CORRAL_BUILD_COMMIT_DATE";

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .current_dir(root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_WORK_TREE")
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8(output.stdout).ok()?.trim().to_owned())
}

fn valid_commit(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

// Git's %cs is a calendar date in ISO 8601's YYYY-MM-DD form.
fn valid_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes
            .iter()
            .enumerate()
            .any(|(i, b)| i != 4 && i != 7 && !b.is_ascii_digit())
    {
        return false;
    }
    let (Ok(year), Ok(month), Ok(day)) = (
        value[0..4].parse::<u32>(),
        value[5..7].parse::<usize>(),
        value[8..10].parse::<u32>(),
    ) else {
        return false;
    };
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = [
        0,
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    year != 0 && month > 0 && month < days.len() && day > 0 && day <= days[month]
}

fn watch_git_path(root: &Path, name: &str, watch_creation: bool) {
    if let Some(path) = git(root, &["rev-parse", "--git-path", name]) {
        let path = PathBuf::from(path);
        let path = if path.is_absolute() {
            path
        } else {
            root.join(path)
        };
        // Cargo treats a missing watched file as always dirty. A packed branch can
        // acquire a loose ref on its next commit; watch its closest existing parent.
        let watched = if watch_creation {
            path.ancestors().find(|candidate| candidate.exists())
        } else {
            path.exists().then_some(path.as_path())
        };
        if let Some(watched) = watched {
            println!("cargo:rerun-if-changed={}", watched.display());
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-env-changed={COMMIT_ENV}");
    println!("cargo:rerun-if-env-changed={DATE_ENV}");
    println!("cargo:rerun-if-changed=build.rs");
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).join("../..");
    let dot_git = root.join(".git");

    let supplied = (env::var(COMMIT_ENV).ok(), env::var(DATE_ENV).ok());
    let identity = match supplied {
        (Some(commit), Some(date)) => {
            if !valid_commit(&commit) || !valid_date(&date) {
                return Err("invalid source build identity".into());
            }
            Some((commit.to_ascii_lowercase(), date))
        }
        (None, None) if dot_git.exists() => {
            // Do not discover an enclosing repository for an exported source tree.
            // --git-path handles both ordinary checkouts and linked worktrees.
            if dot_git.is_file() {
                println!("cargo:rerun-if-changed={}", dot_git.display());
            }
            watch_git_path(&root, "HEAD", false);
            watch_git_path(&root, "packed-refs", false);
            if let Some(reference) = git(&root, &["symbolic-ref", "-q", "HEAD"]) {
                watch_git_path(&root, &reference, true);
            }
            git(&root, &["show", "-s", "--format=%H%n%cs", "HEAD"]).and_then(|output| {
                let mut lines = output.lines();
                let (commit, date) = (lines.next()?, lines.next()?);
                (valid_commit(commit) && valid_date(date))
                    .then(|| (commit.to_ascii_lowercase(), date.to_owned()))
            })
        }
        (None, None) => None,
        _ => return Err(format!("{COMMIT_ENV} and {DATE_ENV} must be supplied together").into()),
    };
    // Stamp even the unavailable case, so inherited internal variables can never
    // impersonate checked provenance when building from an archive.
    let (commit, date) = identity.unwrap_or_default();
    println!("cargo:rustc-env=CORRAL_SOURCE_COMMIT={commit}");
    println!("cargo:rustc-env=CORRAL_SOURCE_COMMIT_DATE={date}");
    Ok(())
}
