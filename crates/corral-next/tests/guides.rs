use std::process::Command;

use serde_json::Value;

#[test]
fn guides_are_offline_browsable_and_have_build_identity() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_corral-next"))
            .current_dir(dir.path())
            .env("CORRAL_NEXT_ROOT", dir.path().join("missing-workspace"))
            .args(args)
            .output()
            .unwrap()
    };
    let list = run(&["guide", "list", "--json"]);
    assert!(list.status.success(), "{list:?}");
    let list: Value = serde_json::from_slice(&list.stdout).unwrap();
    assert!(list["build"]["schema"].is_number());
    assert!(!list["build"]["digest"].as_str().unwrap().is_empty());
    assert!(!list["build"]["version"].as_str().unwrap().is_empty());
    let guides = list["guides"].as_array().unwrap();
    assert!(!guides.is_empty());
    let id = guides[0]["id"].as_str().unwrap();
    let open = run(&["guide", "open", "--json", id]);
    assert!(open.status.success(), "{open:?}");
    let open: Value = serde_json::from_slice(&open.stdout).unwrap();
    assert_eq!(open["build"], list["build"]);
    assert_eq!(open["section"], guides[0]);
    let plain = run(&["guide", "open", id]);
    assert!(plain.status.success(), "{plain:?}");
    assert!(
        String::from_utf8(plain.stdout)
            .unwrap()
            .contains(guides[0]["markdown"].as_str().unwrap())
    );
    let browse = run(&["guide", "--json"]);
    assert!(browse.status.success(), "{browse:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&browse.stdout).unwrap(),
        list
    );
    let none = run(&["guide", "search", "--json", "zzzz-no-such-guide-term-2257"]);
    assert!(none.status.success(), "{none:?}");
    let none: Value = serde_json::from_slice(&none.stdout).unwrap();
    assert_eq!(none["build"], list["build"]);
    assert!(none["results"].as_array().unwrap().is_empty());
    let missing = run(&["guide", "open", "not-a-guide-2257"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("unknown guide or section"));
    let help = run(&["guide", "--help"]);
    assert!(help.status.success());
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("search") && help.contains("open") && help.contains("list"));
}
