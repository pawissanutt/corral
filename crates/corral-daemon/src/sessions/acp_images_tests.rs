use super::*;

/// One send of `key`: whether it created the copy, and whether the host refused it.
struct Send {
    created: bool,
    refused: bool,
}

/// Holds every send, notes which created the copy, then settles them in `order`, returning
/// whether the copy was removed.
fn removed(sends: &[Send], order: &[usize]) -> bool {
    let key = vec![PathBuf::from("store/abc")];
    let mut uses = Uses::new();
    for send in sends {
        hold(&mut uses, &key);
        if let Some(entry) = uses.get_mut(&key[0]).filter(|_| send.created) {
            entry.created = true;
        }
    }
    let mut gone = Vec::new();
    for &index in order {
        gone.extend(release(&mut uses, &key, sends[index].refused));
    }
    assert!(uses.is_empty(), "the last sender forgets the copy");
    !gone.is_empty()
}

#[test]
fn a_refused_send_removes_a_shared_copy_only_when_every_sender_was_refused() {
    let send = |created, refused| Send { created, refused };
    // A created the copy and is refused; B shares it and was taken (or its delivery is
    // unknown). Whichever settles last, the copy stays for B.
    for order in [[0, 1], [1, 0]] {
        assert!(!removed(&[send(true, true), send(false, false)], &order));
    }
    // Both refused: the copy A made goes once the last of them settles, in either order.
    for order in [[0, 1], [1, 0]] {
        assert!(removed(&[send(true, true), send(false, true)], &order));
    }
    // A copy no send created (it was already there) is never removed.
    assert!(!removed(&[send(false, true)], &[0]));
}

#[test]
fn only_a_matching_rejection_without_doubt_is_definite() {
    let reply = |input: Option<&str>, disposition, reason: Option<&str>| SubmitReply {
        request_id: "r".into(),
        input: input.map(Into::into),
        disposition,
        turn: None,
        reason: reason.map(Into::into),
    };
    let no_image = Some("This ACP agent does not accept image input");
    assert!(definitely_rejected(
        &reply(Some("c1"), Disposition::Rejected, no_image),
        "c1"
    ));
    assert!(!definitely_rejected(
        &reply(Some("c2"), Disposition::Rejected, no_image),
        "c1"
    ));
    assert!(!definitely_rejected(
        &reply(None, Disposition::Rejected, no_image),
        "c1"
    ));
    let lost = Some("delivery unknown; this input will not be replayed");
    assert!(!definitely_rejected(
        &reply(Some("c1"), Disposition::Rejected, lost),
        "c1"
    ));
    assert!(!definitely_rejected(
        &reply(Some("c1"), Disposition::Started, None),
        "c1"
    ));
}
