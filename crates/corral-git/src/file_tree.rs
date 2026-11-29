//! Bounded, immutable object reads for the file browser.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};

use crate::bounded::{Bounded, Limits, read_bounded};
use crate::history::is_full_oid;

const DEADLINE: Duration = Duration::from_secs(10);
const TREE_BYTES: u64 = 1 << 20;
const SMALL_BYTES: u64 = 64 << 10;
const READ_ONLY: &[(&str, &str)] = &[
    ("GIT_NO_LAZY_FETCH", "1"),
    // Git versions predating GIT_NO_LAZY_FETCH must also deny all transports.
    ("GIT_ALLOW_PROTOCOL", ""),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_OPTIONAL_LOCKS", "0"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileTree {
    pub entries: Vec<FileTreeEntry>,
    /// More records existed than fit the byte bound.
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileTreeEntry {
    /// Repository-relative path, even for a listing rooted at a subdirectory.
    pub path: String,
    pub kind: FileTreeKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileTreeKind {
    Directory,
    /// The full blob ID of a regular file, executable or not.
    Regular(String),
    /// A symlink, gitlink, or other non-regular entry.
    Unsupported,
}

/// A commit requested for a file read is not available as an exact local commit object.
#[derive(Debug)]
pub struct MissingFileCommit;

impl std::fmt::Display for MissingFileCommit {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("git file commit is unavailable")
    }
}

impl std::error::Error for MissingFileCommit {}

/// Whether `sha` is the full ID of an existing commit, without ref or replacement resolution.
/// Invalid ID syntax is an error; a missing object or an object of another type returns false.
pub fn file_commit(repo: &Path, sha: &str) -> Result<bool> {
    require_oid(sha)?;
    FileRepo::open(repo)?.has_commit(sha)
}

/// Select the commit at an exact local branch or HEAD. Missing, invalid, and unborn refs
/// return `None`; Git and I/O failures are errors.
pub fn file_tip(repo: &Path, branch: Option<&str>) -> Result<Option<String>> {
    let repo = FileRepo::open(repo)?;
    let sha = match branch {
        Some(branch) => repo.branch(branch)?,
        None => repo.head()?,
    };
    match sha {
        Some(sha) if repo.has_commit(&sha)? => Ok(Some(sha)),
        _ => Ok(None),
    }
}

/// List an exact directory's children, or all its descendants when `recurse` is true.
/// The empty directory path selects the root. Returns `None` for a missing or non-directory
/// path; use [`file_tree_entry`] to distinguish those cases. An unavailable commit is a
/// [`MissingFileCommit`] error. Non-UTF-8 paths are skipped; truncated listings omit partial records.
pub fn file_tree(
    repo: &Path,
    sha: &str,
    directory: &str,
    recurse: bool,
) -> Result<Option<FileTree>> {
    let repo = FileRepo::for_commit(repo, sha)?;
    let treeish = if directory.is_empty() {
        sha.to_owned()
    } else {
        let Some(record) = repo.entry(sha, directory)? else {
            return Ok(None);
        };
        match record.kind {
            FileTreeKind::Directory => record.oid,
            _ => return Ok(None),
        }
    };
    let raw = repo.tree(&treeish, None, recurse, TREE_BYTES)?;
    Ok(Some(decode_listing(raw, directory, TREE_BYTES)?))
}

/// Look up an exact literal path. A symlink or gitlink is present but unsupported.
/// The empty path selects the root entry; paths are not followed through symlinks or gitlinks.
/// An unavailable commit is a [`MissingFileCommit`] error.
pub fn file_tree_entry(repo: &Path, sha: &str, path: &str) -> Result<Option<FileTreeEntry>> {
    let repo = FileRepo::for_commit(repo, sha)?;
    let kind = if path.is_empty() {
        FileTreeKind::Directory
    } else {
        let Some(record) = repo.entry(sha, path)? else {
            return Ok(None);
        };
        record.kind
    };
    Ok(Some(FileTreeEntry {
        path: path.to_owned(),
        kind,
    }))
}

/// Read a raw blob by its full object ID. Returns `None` only when the blob is too large.
pub fn file_blob(repo: &Path, oid: &str, max_bytes: usize) -> Result<Option<Vec<u8>>> {
    require_oid(oid)?;
    let repo = FileRepo::open(repo)?;
    let blob = repo.object(oid)?.context("git blob is missing")?;
    ensure!(blob.kind == "blob", "expected a git blob");
    if blob.size > max_bytes as u64 {
        return Ok(None);
    }
    let out = repo.bytes(&["cat-file", "blob", oid], &[], blob.size)?;
    ensure!(
        out.success() && !out.exceeded && out.value.len() as u64 == blob.size,
        "git could not read the complete blob"
    );
    Ok(Some(out.value))
}

fn require_oid(oid: &str) -> Result<()> {
    ensure!(is_full_oid(oid), "expected a full git object ID");
    Ok(())
}

struct Object {
    kind: String,
    size: u64,
}

struct FileRepo<'a> {
    path: &'a Path,
    git_dir: &'static str,
    oid_len: usize,
}

impl<'a> FileRepo<'a> {
    fn for_commit(path: &'a Path, sha: &str) -> Result<Self> {
        require_oid(sha)?;
        let repo = Self::open(path)?;
        ensure!(repo.has_commit(sha)?, MissingFileCommit);
        Ok(repo)
    }

    fn open(path: &'a Path) -> Result<Self> {
        // Never discover a repository above this path. An explicit .git also resolves
        // a linked worktree's gitfile with its own HEAD. The other case supports bare repos.
        let git_dir = match path.join(".git").symlink_metadata() {
            Ok(_) => "--git-dir=.git",
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => "--git-dir=.",
            Err(err) => return Err(err).context("inspect file browser repository"),
        };
        let mut repo = Self {
            path,
            git_dir,
            oid_len: 0,
        };
        let format = repo.small(&["rev-parse", "--show-object-format"], &[])?;
        ensure!(
            format.success(),
            "git file browser repository is unavailable"
        );
        repo.oid_len = match format.value.as_slice() {
            b"sha1\n" => 40,
            b"sha256\n" => 64,
            _ => bail!("unrecognized git object format"),
        };
        Ok(repo)
    }

    fn oid(&self, oid: &str) -> bool {
        oid.len() == self.oid_len && is_full_oid(oid)
    }

    fn object(&self, oid: &str) -> Result<Option<Object>> {
        // A 40-hex string in a SHA-256 repo is an abbreviation, whereas a 64-hex
        // string in a SHA-1 repo could be a ref. Ask Git only about full IDs of its format.
        if !self.oid(oid) {
            return Ok(None);
        }
        let input = format!("{oid}\n");
        let out = self.small(&["cat-file", "--batch-check"], input.as_bytes())?;
        ensure!(out.success(), "git could not inspect the object");
        let line = std::str::from_utf8(&out.value)
            .context("decode git object metadata")?
            .strip_suffix('\n')
            .context("unterminated git object metadata")?;
        let (found, rest) = line
            .split_once(' ')
            .context("malformed git object metadata")?;
        ensure!(
            found.eq_ignore_ascii_case(oid),
            "git returned a different object ID"
        );
        if rest == "missing" {
            return Ok(None);
        }
        let (kind, size) = rest
            .split_once(' ')
            .context("malformed git object type and size")?;
        Ok(Some(Object {
            kind: kind.to_owned(),
            size: size.parse().context("parse git object size")?,
        }))
    }

    fn has_commit(&self, oid: &str) -> Result<bool> {
        Ok(self
            .object(oid)?
            .is_some_and(|object| object.kind == "commit"))
    }

    fn branch(&self, branch: &str) -> Result<Option<String>> {
        if branch.is_empty() || branch.starts_with('-') || branch == "HEAD" || branch.contains('\0')
        {
            return Ok(None);
        }
        let reference = format!("refs/heads/{branch}");
        // Validate a literal, fully qualified ref: --branch can expand @{-N}.
        let valid = self.small(&["check-ref-format", &reference], &[])?;
        match valid.code {
            Some(0) => (),
            Some(1) => return Ok(None),
            _ => bail!("git could not validate a branch name"),
        }
        let out = self.small(
            &[
                "for-each-ref",
                "--count=1",
                "--format=%(objectname) %(refname)",
                "--",
                &reference,
            ],
            &[],
        )?;
        ensure!(out.success(), "git could not look up the local branch");
        self.ref_oid(&out.value, &reference)
    }

    fn head(&self) -> Result<Option<String>> {
        // --head shows the repository's exact HEAD first if it resolves. Other refs
        // ending in /HEAD may also match the pattern, but are never accepted here.
        let out = self.read(
            &["show-ref", "--head", "HEAD"],
            &[],
            SMALL_BYTES,
            |reader| {
                let mut line = Vec::new();
                reader
                    .read_until(b'\n', &mut line)
                    .context("read git HEAD")?;
                Ok(line)
            },
        )?;
        ensure!(!out.exceeded, "git HEAD response exceeded the byte bound");
        if let Some(oid) = self.ref_oid(&out.value, "HEAD")? {
            return Ok(Some(oid));
        }
        ensure!(
            matches!(out.code, None | Some(0 | 1)) && (out.code.is_some() || !out.value.is_empty()),
            "git could not look up HEAD"
        );
        Ok(None)
    }

    fn ref_oid(&self, line: &[u8], expected: &str) -> Result<Option<String>> {
        if line.is_empty() {
            return Ok(None);
        }
        let (oid, name) = line
            .strip_suffix(b"\n")
            .and_then(|line| split_once(line, b' '))
            .context("malformed git ref record")?;
        if name != expected.as_bytes() {
            return Ok(None);
        }
        let oid = std::str::from_utf8(oid).context("decode git ref object ID")?;
        ensure!(self.oid(oid), "invalid git ref object ID");
        Ok(Some(oid.to_owned()))
    }

    fn entry(&self, sha: &str, path: &str) -> Result<Option<TreeRecord>> {
        let out = self.tree(sha, Some(path), false, TREE_BYTES)?;
        ensure!(!out.exceeded, "git tree lookup exceeded the byte bound");
        for raw in records(&out.value, false) {
            let (header, name) = split_record(raw?)?;
            if name == path.as_bytes() {
                return Ok(Some(tree_record(header)?));
            }
        }
        Ok(None)
    }

    fn tree(
        &self,
        treeish: &str,
        path: Option<&str>,
        recurse: bool,
        cap: u64,
    ) -> Result<Bounded<Vec<u8>>> {
        let mut args = vec!["--literal-pathspecs", "ls-tree", "--full-tree", "-z"];
        if recurse {
            // -t includes directories as well as the recursive leaf entries.
            args.extend(["-r", "-t"]);
        }
        args.extend([treeish, "--"]);
        args.extend(path);
        let out = self.bytes(&args, &[], cap)?;
        ensure!(out.exceeded || out.success(), "git could not read the tree");
        Ok(out)
    }

    fn small(&self, args: &[&str], input: &[u8]) -> Result<Bounded<Vec<u8>>> {
        let out = self.bytes(args, input, SMALL_BYTES)?;
        ensure!(!out.exceeded, "git metadata exceeded the byte bound");
        Ok(out)
    }

    fn bytes(&self, args: &[&str], input: &[u8], cap: u64) -> Result<Bounded<Vec<u8>>> {
        self.read(args, input, cap, |reader| {
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).context("read git output")?;
            Ok(bytes)
        })
    }

    fn read<T>(
        &self,
        args: &[&str],
        input: &[u8],
        cap: u64,
        read: impl FnOnce(&mut dyn std::io::BufRead) -> Result<T>,
    ) -> Result<Bounded<T>> {
        let mut scoped = vec![self.git_dir, "--no-replace-objects"];
        scoped.extend_from_slice(args);
        read_bounded(
            self.path,
            &scoped,
            &Limits {
                env: READ_ONLY,
                input,
                max_bytes: cap,
                deadline: DEADLINE,
            },
            read,
        )
    }
}

fn records(bytes: &[u8], truncated: bool) -> impl Iterator<Item = Result<&[u8]>> {
    bytes
        .split_inclusive(|&byte| byte == 0)
        .filter_map(move |raw| {
            if let Some(record) = raw.strip_suffix(b"\0") {
                Some(Ok(record))
            } else if truncated {
                None
            } else {
                Some(Err(anyhow::anyhow!("unterminated git tree record")))
            }
        })
}

fn split_record(raw: &[u8]) -> Result<(&[u8], &[u8])> {
    split_once(raw, b'\t').context("malformed git tree record")
}

fn split_once(bytes: &[u8], separator: u8) -> Option<(&[u8], &[u8])> {
    let index = bytes.iter().position(|&byte| byte == separator)?;
    Some((&bytes[..index], &bytes[index + 1..]))
}

struct TreeRecord {
    kind: FileTreeKind,
    oid: String,
}

fn tree_record(header: &[u8]) -> Result<TreeRecord> {
    let header = std::str::from_utf8(header).context("decode git tree header")?;
    let mut fields = header.split(' ');
    let (Some(mode), Some(kind), Some(oid), None) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        bail!("malformed git tree header");
    };
    require_oid(oid)?;
    let kind = match (mode, kind) {
        ("040000", "tree") => FileTreeKind::Directory,
        ("100644" | "100755", "blob") => FileTreeKind::Regular(oid.to_owned()),
        _ => FileTreeKind::Unsupported,
    };
    Ok(TreeRecord {
        kind,
        oid: oid.to_owned(),
    })
}

fn decode_listing(out: Bounded<Vec<u8>>, directory: &str, cap: u64) -> Result<FileTree> {
    let mut tree = FileTree {
        entries: Vec::new(),
        truncated: out.exceeded,
    };
    let prefix = if directory.is_empty() {
        String::new()
    } else {
        format!("{directory}/")
    };
    let mut remaining = cap;
    for raw in records(&out.value, out.exceeded) {
        let (header, path) = split_record(raw?)?;
        let Ok(path) = std::str::from_utf8(path) else {
            continue;
        };
        // Adding the directory prefix to every returned path must not amplify the
        // byte bound applied to Git's output (where that prefix was implicit).
        let bytes = (header.len() + 1 + prefix.len() + path.len() + 1) as u64;
        if bytes > remaining {
            tree.truncated = true;
            break;
        }
        remaining -= bytes;
        tree.entries.push(FileTreeEntry {
            path: format!("{prefix}{path}"),
            kind: tree_record(header)?.kind,
        });
    }
    Ok(tree)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{git, rev_sha};

    fn fixture(object_format: &str) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        git(repo, &["init", "-b", "main", object_format]).unwrap();
        git(repo, &["config", "user.name", "Fixture"]).unwrap();
        git(repo, &["config", "user.email", "fixture@example.test"]).unwrap();
        std::fs::write(repo.join("base"), b"base\n").unwrap();
        git(repo, &["add", "base"]).unwrap();
        git(repo, &["commit", "-m", "seed"]).unwrap();
        let head = rev_sha(repo, "HEAD").unwrap();
        (dir, head)
    }

    #[test]
    fn immutable_tree_paths_and_blob_bytes() {
        let (dir, base) = fixture("--object-format=sha1");
        let repo = dir.path();
        let nested = repo.join("nested[ab]/sub");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("note"), b"hello\0").unwrap();
        std::fs::write(repo.join("nesteda"), b"not a wildcard match").unwrap();
        git(repo, &["add", "--all"]).unwrap();
        let blob = rev_sha(repo, ":nested[ab]/sub/note").unwrap();
        let base_blob = rev_sha(repo, "HEAD:base").unwrap();
        let link = format!("120000,{blob},link");
        let gitlink = format!("160000,{base},vendor");
        git(
            repo,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &link,
                "--cacheinfo",
                &gitlink,
            ],
        )
        .unwrap();
        git(repo, &["commit", "-m", "files"]).unwrap();
        let head = rev_sha(repo, "HEAD").unwrap();
        git(repo, &["replace", &head, &base]).unwrap();
        git(repo, &["replace", &blob, &base_blob]).unwrap();
        std::fs::write(nested.join("note"), b"dirty").unwrap();
        std::fs::write(nested.join("untracked"), b"untracked").unwrap();

        assert!(file_commit(repo, &head.to_ascii_uppercase()).unwrap());
        assert!(!file_commit(repo, &base_blob).unwrap());
        let missing = "0".repeat(40);
        assert!(!file_commit(repo, &missing).unwrap());
        assert!(
            file_tree(repo, &missing, "", false)
                .unwrap_err()
                .is::<MissingFileCommit>()
        );
        assert!(
            file_tree_entry(repo, &base_blob, "missing")
                .unwrap_err()
                .is::<MissingFileCommit>()
        );
        assert!(file_commit(repo, "main^{commit}").is_err());
        assert!(file_blob(repo, &head, 100).is_err());
        let root = file_tree(repo, &head, "", false).unwrap().unwrap();
        assert!(!root.truncated);
        assert_eq!(
            root.entries
                .iter()
                .map(|entry| entry.path.as_str())
                .collect::<Vec<_>>(),
            ["base", "link", "nested[ab]", "nesteda", "vendor"]
        );
        assert_eq!(
            file_tree(repo, &head, "nested[ab]", false)
                .unwrap()
                .unwrap()
                .entries,
            [FileTreeEntry {
                path: "nested[ab]/sub".into(),
                kind: FileTreeKind::Directory
            }]
        );
        let descendants = file_tree(repo, &head, "nested[ab]", true).unwrap().unwrap();
        let note = FileTreeEntry {
            path: "nested[ab]/sub/note".into(),
            kind: FileTreeKind::Regular(blob.clone()),
        };
        assert_eq!(descendants.entries.len(), 2);
        assert_eq!(descendants.entries[1], note);
        assert_eq!(
            file_tree_entry(repo, &head, &note.path).unwrap(),
            Some(note)
        );
        for path in ["link", "vendor"] {
            assert_eq!(
                file_tree_entry(repo, &head, path).unwrap().unwrap().kind,
                FileTreeKind::Unsupported
            );
            assert_eq!(file_tree(repo, &head, path, true).unwrap(), None);
        }
        assert_eq!(file_tree_entry(repo, &head, "vendor/base").unwrap(), None);
        assert_eq!(
            file_tree_entry(repo, &head, "nested*/sub/note").unwrap(),
            None
        );
        assert_eq!(file_blob(repo, &blob, 5).unwrap(), None);
        assert_eq!(file_blob(repo, &blob, 6).unwrap().unwrap(), b"hello\0");
    }

    #[test]
    fn literal_tips_and_exact_hash_format_are_scoped_to_the_checkout() {
        let (dir, head) = fixture("--object-format=sha256");
        let repo = dir.path();
        assert_eq!(head.len(), 64);
        assert!(file_commit(repo, &head).unwrap());
        assert!(!file_commit(repo, &head[..40]).unwrap());
        git(repo, &["tag", "refs/heads/ghost"]).unwrap();
        git(repo, &["branch", "team/work"]).unwrap();
        assert_eq!(file_tip(repo, Some("main")).unwrap(), Some(head.clone()));
        for branch in ["ghost", "team", "main^", "@{-1}", "--all"] {
            assert_eq!(file_tip(repo, Some(branch)).unwrap(), None);
        }
        let linked = repo.join("linked");
        git(
            repo,
            &[
                "worktree",
                "add",
                "--detach",
                linked.to_str().unwrap(),
                &head,
            ],
        )
        .unwrap();
        assert_eq!(file_tip(&linked, None).unwrap(), Some(head));
        git(repo, &["tag", "HEAD"]).unwrap();
        git(repo, &["symbolic-ref", "HEAD", "refs/heads/unborn"]).unwrap();
        assert_eq!(file_tip(repo, None).unwrap(), None);
        let not_repo = repo.join("ordinary-subdir");
        std::fs::create_dir(&not_repo).unwrap();
        assert!(file_tip(&not_repo, None).is_err());
    }

    #[test]
    fn listing_preserves_nul_records_and_exact_bounds() {
        let header = b"100644 blob 0123456789abcdef0123456789abcdef01234567\t";
        let mut bytes = Vec::new();
        for name in [b"foo\t\n\0".as_slice(), b"\xff\0"] {
            bytes.extend(header);
            bytes.extend(name);
        }
        let cap = (header.len() + b"dir/foo\t\n\0".len()) as u64;
        let out = |exceeded| Bounded {
            value: bytes.clone(),
            exceeded,
            code: None,
        };
        let listing = decode_listing(out(false), "dir", cap).unwrap();
        assert!(!listing.truncated);
        assert_eq!(listing.entries[0].path, "dir/foo\t\n");
        assert_eq!(listing.entries.len(), 1);
        let listing = decode_listing(out(false), "dir", cap - 1).unwrap();
        assert!(listing.truncated);
        assert!(listing.entries.is_empty());
        bytes.extend(header);
        bytes.extend(b"cut before its NUL");
        let listing = decode_listing(
            Bounded {
                value: bytes,
                exceeded: true,
                code: None,
            },
            "dir",
            cap,
        )
        .unwrap();
        assert!(listing.truncated);
        assert_eq!(listing.entries.len(), 1);
    }
}
