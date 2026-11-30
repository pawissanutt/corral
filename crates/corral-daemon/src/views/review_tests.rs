use super::*;

/// A renamed file's base side is its decoded old name: Git quotes and octal-escapes a
/// non-ASCII path (`"\303\251.rs"`), which the file API would not resolve as written.
#[test]
fn a_renamed_files_base_path_is_its_decoded_old_name() {
    let patch = "diff --git \"a/\\303\\251.rs\" b/e.rs\n\
                 similarity index 90%\n\
                 rename from \"\\303\\251.rs\"\n\
                 rename to e.rs\n\
                 --- \"a/\\303\\251.rs\"\n\
                 +++ b/e.rs\n\
                 @@ -1 +1 @@\n\
                 -a\n\
                 +b\n\
                 diff --git a/same.rs b/same.rs\n\
                 --- a/same.rs\n\
                 +++ b/same.rs\n\
                 @@ -1 +1 @@\n\
                 -a\n\
                 +b\n";
    let found: Vec<_> = sections(patch)
        .into_iter()
        .map(|section| (section.file.path, section.old_path))
        .collect();
    assert_eq!(
        found,
        [
            ("e.rs".to_owned(), Some("é.rs".to_owned())),
            ("same.rs".to_owned(), None)
        ]
    );
}
