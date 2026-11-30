use corral_protocol::detail::PatchPage;

use super::*;
use crate::model::files::Ask;
use crate::model::review::diff::parse_patch;

const BASE: &str = "1111111111111111111111111111111111111111";
const HEAD: &str = "2222222222222222222222222222222222222222";

fn page(base: Option<&str>, old_path: Option<&str>) -> PatchPage {
    PatchPage {
        path: "e.rs".into(),
        patch: String::new(),
        truncated: false,
        // Out of Review: corrald no longer attaches the run's coordinates.
        candidate: None,
        head: Some(HEAD.into()),
        base: base.map(str::to_owned),
        project: base.map(|_| "corral".to_owned()),
        old_path: old_path.map(str::to_owned),
    }
}

/// A historical patch opens its deleted lines at the base its submission recorded, under the
/// decoded pre-rename name, and its added lines at the stored head; a patch with no recorded
/// base still offers its deleted lines, as a version not recorded, never at today's HEAD unasked.
#[test]
fn a_hunks_sides_open_the_recorded_commits_and_name_a_missing_one() {
    let hunk = parse_patch("@@ -16,3 +16,3 @@\n-a\n+b\n c\n-d\n+e\n", true)
        .hunks
        .remove(0);
    // Submitted in `corral`; the task is in `site` now.
    let sides = Sides::of(Some("site".into()), &page(Some(BASE), Some("é.rs")), &[]);
    let base = sides.open("e.rs", &hunk.lines, LineKind::Del).unwrap();
    assert_eq!(
        (
            base.project.as_str(),
            base.version,
            base.path.as_str(),
            base.lines,
            base.ask
        ),
        (
            "corral",
            Version::Commit(BASE.into()),
            "é.rs",
            Some((16, 18)),
            None
        )
    );
    let added = sides.open("e.rs", &hunk.lines, LineKind::Add).unwrap();
    assert_eq!(
        (added.version, added.path.as_str(), added.lines),
        (Version::Commit(HEAD.into()), "e.rs", Some((16, 18)))
    );

    // An older corrald names the old path only in the header, quoted: it is decoded.
    let notes = ["rename from \"\\303\\251.rs\"".to_owned()];
    let unrecorded = Sides::of(Some("site".into()), &page(None, None), &notes)
        .open("e.rs", &hunk.lines, LineKind::Del)
        .unwrap();
    assert_eq!(
        (
            unrecorded.project.as_str(),
            unrecorded.ask,
            unrecorded.lines,
            unrecorded.path.as_str()
        ),
        ("site", Some(Ask::Version), Some((16, 18)), "é.rs")
    );
}
