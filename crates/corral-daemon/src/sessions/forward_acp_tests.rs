use super::*;

#[test]
fn acp_workbench_only_expands_read_access() {
    for method in ["commands", "plan", "changes", "change_file"] {
        assert!(
            matches!(acp_access(method, &HostCall::Read).unwrap(), Some(acp::HostAccess::Read(name)) if name == method)
        );
        assert!(acp_access(method, &HostCall::Act).is_err());
    }
    for method in [
        "files",
        "owner_bash",
        "board",
        "plan_mode",
        "context",
        "usage",
        "set_model",
        "shutdown",
        "card_answer",
    ] {
        assert!(acp_access(method, &HostCall::Read).is_err());
    }
    assert!(acp_access("card_answer", &HostCall::Act).is_err());
}

#[test]
fn acp_question_answer_requires_one_form_value_or_an_empty_dismissal() {
    let text = |value: String| CardAnswer {
        options: vec![],
        text: Some(value),
    };
    let request = |answers, dismiss| SessionCardAnswer {
        id: "build".into(),
        card: "question".into(),
        expected_model: None,
        answers,
        dismiss,
    };
    let choice = CardAnswer {
        options: vec!["choice".into()],
        text: None,
    };
    assert!(valid_question_answer(&request(vec![choice.clone()], false)));
    assert!(valid_question_answer(&request(
        vec![text("💬".repeat(256))],
        false
    )));
    assert!(valid_question_answer(&request(vec![], true)));
    assert!(!valid_question_answer(&request(
        vec![text("💬".repeat(257))],
        false
    )));
    assert!(!valid_question_answer(&request(
        vec![text(String::new())],
        false
    )));
    assert!(!valid_question_answer(&request(vec![choice.clone()], true)));
    assert!(!valid_question_answer(&request(
        vec![choice.clone(), text("two".into())],
        false
    )));
    assert!(!valid_question_answer(&request(
        vec![CardAnswer {
            text: Some("both".into()),
            ..choice
        }],
        false
    )));
}
