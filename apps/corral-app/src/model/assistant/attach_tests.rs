use super::*;

#[test]
fn links_are_kept_as_typed_and_only_web_links_without_userinfo_pass() {
    assert_eq!(
        check_link("  https://nsh.dev/elements/diff-view?x=1#y ").as_deref(),
        Ok("https://nsh.dev/elements/diff-view?x=1#y")
    );
    assert!(check_link("HTTP://example.com").is_ok());
    for refused in [
        "",
        "file:///etc/passwd",
        "data:text/plain,hi",
        "javascript:alert(1)",
        "https://user:pw@example.com/",
        "https://exa mple.com",
        "https://",
        "https://a.example/\u{7}",
    ] {
        assert!(check_link(refused).is_err(), "{refused:?} was accepted");
    }
    let long = format!("https://example.com/{}", "a".repeat(ATTACHMENT_URL_MAX));
    assert!(check_link(&long).is_err());
}

#[test]
fn picked_files_are_checked_at_the_byte_bounds_before_upload() {
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    png.resize(ATTACHMENT_IMAGE_MAX as usize, 0);
    let at_cap = classify(PickKind::Image, "shot.png", "image/png", &png).unwrap();
    assert_eq!(at_cap.kind, AttachmentKind::Image);
    assert_eq!(at_cap.media_type, "image/png");
    png.push(0);
    assert!(classify(PickKind::Image, "shot.png", "image/png", &png).is_err());
    // An image picked as a file goes by the image rules.
    assert_eq!(
        classify(PickKind::File, "a.gif", "", b"GIF89a....")
            .unwrap()
            .kind,
        AttachmentKind::Image
    );
    let text = vec![b'a'; ATTACHMENT_TEXT_MAX as usize];
    assert_eq!(
        classify(PickKind::File, "log.txt", "", &text)
            .unwrap()
            .media_type,
        "text/plain"
    );
    let over = vec![b'a'; ATTACHMENT_TEXT_MAX as usize + 1];
    assert!(classify(PickKind::File, "log.txt", "", &over).is_err());
    assert!(classify(PickKind::File, "x.bin", "", b"a\0b").is_err());
    assert!(classify(PickKind::File, "x.pdf", "", &[0xff, 0xfe, 0x00]).is_err());
    assert!(classify(PickKind::Image, "notes.txt", "", b"hello").is_err());
    assert!(classify(PickKind::File, "empty.txt", "", b"").is_err());
}

#[test]
fn an_acp_send_holds_back_files_links_and_sets_over_its_limits() {
    let mut feed = Feed::default();
    let upload = |name: &str, kind| Staged::Upload {
        upload: Id::from(name),
        kind,
        name: name.into(),
    };
    for (name, bytes) in [("a.png", 2 * 1024 * 1024), ("b.png", 5 * 1024 * 1024)] {
        feed.uploads.insert(
            Id::from(name),
            crate::model::daemon::UploadState {
                kind: AttachmentKind::Image,
                name: name.into(),
                media_type: "image/png".into(),
                bytes,
                sent: bytes,
                sha256: String::new(),
                status: UploadStatus::Ready,
            },
        );
    }
    let check = |staged: &[Staged]| acp_check(staged, &feed, "B-acp");
    let image = upload("a.png", AttachmentKind::Image);
    assert_eq!(check(std::slice::from_ref(&image)), Ok(()));
    let note = upload("notes.txt", AttachmentKind::File);
    assert!(
        check(&[image.clone(), note])
            .unwrap_err()
            .contains("notes.txt")
    );
    let link = Staged::Link {
        url: "https://example.com".into(),
    };
    assert!(check(&[link]).is_err());
    assert!(check(&[image.clone(), upload("b.png", AttachmentKind::Image)]).is_err());
    assert!(check(&vec![image; 5]).is_err());
}

/// An ACP host that declares text attachments on a workbench connection was still refused every
/// text file as "images only", and one declaring none was still offered images.
#[test]
fn an_acp_session_takes_the_kinds_its_host_declares_within_text_limits() {
    use corral_protocol::session_state::{Capability, SessionState};

    let mut feed = Feed::default();
    let declare = |feed: &mut Feed, ids: &[&str]| {
        let mut live = crate::model::session::transcript::LiveSession::default();
        live.replace_state(Some(Box::new(SessionState {
            can: ids
                .iter()
                .map(|id| Capability {
                    id: (*id).into(),
                    unavailable: None,
                })
                .collect(),
            ..SessionState::default()
        })));
        feed.live.insert(Id::from("B-acp"), live);
    };
    declare(&mut feed, &["acp_option", "text_attachments"]);
    let file = AttachmentKind::File;
    let image = AttachmentKind::Image;
    let none = BTreeMap::new();
    let check = |feed: &Feed, staged: &[Staged], kind: &AttachmentKind, bytes| {
        stage_check(feed, "B-acp", staged, &none, kind, bytes)
    };
    // Without the workbench the text capability grants nothing.
    assert!(check(&feed, &[], &file, 12).is_err());
    feed.capabilities
        .insert(corral_protocol::app::ACP_WORKBENCH_V1.into());
    assert_eq!(check(&feed, &[], &file, 12), Ok(()));
    assert!(check(&feed, &[], &image, 12).is_err(), "no `attachments`");
    let texts: Vec<Staged> = (0..4)
        .map(|n| {
            let upload = Id::from(format!("t{n}"));
            feed.uploads.insert(
                upload.clone(),
                crate::model::daemon::UploadState {
                    kind: AttachmentKind::File,
                    name: format!("{n}.txt"),
                    media_type: "text/plain".into(),
                    bytes: 20 * 1024,
                    sent: 20 * 1024,
                    sha256: String::new(),
                    status: UploadStatus::Ready,
                },
            );
            Staged::Upload {
                upload,
                kind: AttachmentKind::File,
                name: format!("{n}.txt"),
            }
        })
        .collect();
    assert_eq!(check(&feed, &texts[..2], &file, 20 * 1024), Ok(()));
    assert!(
        check(&feed, &texts[..3], &file, 20 * 1024).is_err(),
        "over 64 KiB"
    );
    assert!(check(&feed, &texts, &file, 1).is_err(), "a fifth upload");
    assert_eq!(acp_check(&texts[..3], &feed, "B-acp"), Ok(()));
    assert!(acp_check(&texts, &feed, "B-acp").is_err());
    declare(
        &mut feed,
        &["acp_option", "attachments", "text_attachments"],
    );
    assert_eq!(check(&feed, &texts[..1], &image, 1024), Ok(()));
}

/// The picker and paste staged text files, links and a fifth image (or a set over 6 MiB) for an
/// ACP session, which then held them back only at Send.
#[test]
fn staging_for_an_acp_session_takes_only_images_within_its_limits() {
    use corral_protocol::session_state::{Capability, SessionState};

    let mut feed = Feed::default();
    let mut live = crate::model::session::transcript::LiveSession::default();
    live.replace_state(Some(Box::new(SessionState {
        can: ["acp_option", "attachments"]
            .into_iter()
            .map(|id| Capability {
                id: id.into(),
                unavailable: None,
            })
            .collect(),
        ..SessionState::default()
    })));
    feed.live.insert(Id::from("B-acp"), live);
    let image = AttachmentKind::Image;
    let none = BTreeMap::new();
    let staged: Vec<Staged> = (0..4)
        .map(|n| Staged::Upload {
            upload: Id::from(format!("u{n}")),
            kind: AttachmentKind::Image,
            name: format!("{n}.png"),
        })
        .collect();
    // Local paths the client is still reading: their size is not known yet.
    let reading: Vec<Staged> = (0..3)
        .map(|n| {
            let upload = Id::from(format!("p{n}"));
            feed.uploads.insert(
                upload.clone(),
                crate::model::daemon::UploadState {
                    kind: AttachmentKind::Image,
                    name: format!("{n}.png"),
                    media_type: String::new(),
                    bytes: 0,
                    sent: 0,
                    sha256: String::new(),
                    status: UploadStatus::Uploading,
                },
            );
            Staged::Upload {
                upload,
                kind: AttachmentKind::Image,
                name: format!("{n}.png"),
            }
        })
        .collect();
    let check = |staged: &[Staged], picked: &BTreeMap<Id, u64>, kind: &AttachmentKind, bytes| {
        stage_check(&feed, "B-acp", staged, picked, kind, bytes)
    };
    let small: BTreeMap<Id, u64> = (0..4).map(|n| (Id::from(format!("u{n}")), 1024)).collect();
    assert_eq!(check(&staged[..3], &small, &image, 1024), Ok(()));
    assert!(check(&[], &none, &AttachmentKind::File, 12).is_err());
    assert!(check(&[], &none, &AttachmentKind::Link, 0).is_err());
    assert!(check(&staged, &small, &image, 1024).is_err());
    // A picked image the client has not counted yet still counts toward 6 MiB.
    let picked = BTreeMap::from([(Id::from("u0"), 5 * 1024 * 1024)]);
    assert!(check(&staged[..1], &picked, &image, 2 * 1024 * 1024).is_err());
    // A path still being read reserves the most its read admits (2 MiB), so three of them
    // leave no room in 6 MiB for a fourth path or any other image.
    assert_eq!(
        check(&reading[..2], &none, &image, ATTACHMENT_IMAGE_MAX),
        Ok(())
    );
    assert!(check(&reading, &none, &image, ATTACHMENT_IMAGE_MAX).is_err());
    assert!(check(&reading, &none, &image, 1).is_err());
    // A pasted path the client has not recorded yet (its request still queued) reserves as much.
    let queued: Vec<Staged> = (0..3)
        .map(|n| Staged::Upload {
            upload: Id::from(format!("q{n}")),
            kind: AttachmentKind::Image,
            name: format!("{n}.png"),
        })
        .collect();
    assert!(check(&queued, &none, &image, ATTACHMENT_IMAGE_MAX).is_err());
    assert_eq!(
        stage_check(&feed, "B-pi", &staged, &none, &AttachmentKind::File, 12),
        Ok(())
    );
}

#[test]
fn names_are_bounded_on_a_character_boundary() {
    let name = "é".repeat(ATTACHMENT_NAME_MAX);
    let bounded = bounded_name(&name);
    assert!(bounded.len() <= ATTACHMENT_NAME_MAX);
    assert!(bounded.chars().all(|c| c == 'é'));
    assert_eq!(bounded_name("\u{1b}[2Jshot.png"), "[2Jshot.png");
}
