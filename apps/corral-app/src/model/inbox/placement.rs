//! A document placement: an agent's suggestion to put one exact artifact into its project's
//! Documents, as a new document (in an existing folder, the root, or a new folder it names) or
//! as a new revision of an existing document at the revision it saw. It is nonblocking:
//! nothing is published until the owner accepts or redirects it, and Dismiss changes nothing.
//!
//! A redirect is built only from the library as the page shows it, read fresh when Redirect
//! opens (`PlacementTarget::from_tree`), and sent only when the owner confirms the destination
//! shown. A refusal (the place changed since) keeps the item open and forgets the pick, so the
//! owner reviews a destination again; nothing is ever sent again by itself.

use corral_types::inbox::InboxItem;
use corral_types::placement::{
    PlacementDecision, PlacementDestination, PlacementResult, PlacementTarget,
};
use corral_types::{DocumentFolder, DocumentTree, Op};

use super::State;
use crate::model::act::Act;
use crate::model::daemon::Feed;
use crate::model::documents::{self, Item, tree};
use crate::model::{Effect, Id};

pub const KIND: &str = "Placement";
pub const ACCEPT: &str = "Accept";
pub const REDIRECT: &str = "Redirect…";
pub const DISMISS: &str = "Dismiss";
pub const CONFIRM: &str = "Redirect here";
pub const CANCEL: &str = "Cancel";
pub const SENDING: &str = "Sending to corrald…";
pub const NOTE: &str = "A suggestion, not a required action: nothing is published until you accept or redirect it, and Dismiss changes nothing in Documents.";
pub const REFUSED: &str = "This decision was not confirmed. Check History or review the current destination in Redirect. Nothing is sent again automatically.";
pub const PROPOSED: &str = "Proposed placement";
pub const PLACED: &str = "Placed";
pub const SOURCE: &str = "Source artifact";
pub const OPEN_SOURCE: &str = "Open source";
pub const TITLE_LABEL: &str = "Title";
pub const REASON: &str = "Reason";
pub const FOLDER: &str = "Folder";
pub const NEW_FOLDER: &str = "New folder";
pub const DOCUMENT: &str = "Document";
pub const AS: &str = "As";
pub const NEW_DOCUMENT: &str = "A new document";
pub const REDIRECT_HEAD: &str = "Redirect to";
pub const REDIRECT_LEAD: &str = "Choose a destination from the library as corrald serves it now. Revising an existing document is preferred when one fits. Nothing changes until you confirm.";
pub const SAME: &str = "The proposed place, as it is now";
pub const EXISTING: &str = "Revise an existing document";
pub const CREATE: &str = "Publish as a new document in";
pub const FILTER_LABEL: &str = "Find a document or folder";
pub const NEW_FOLDER_LABEL: &str = "New folder inside it (optional)";
pub const CHOSEN: &str = "You are sending";
pub const READING: &str = "Reading the library from corrald…";
pub const NO_PROJECT: &str = "This proposal names no project, so it cannot be redirected.";
pub const NOTHING: &str = "Nothing in this library matches.";
/// At most this many documents and folders each are offered; typing narrows them.
pub const MAX_CHOICES: usize = 40;

/// What a decision is called in the operation's title and its toast.
pub fn decision_label(decision: &PlacementDecision) -> &'static str {
    match decision {
        PlacementDecision::Accept => "Accept placement",
        PlacementDecision::Redirect { .. } => "Redirect placement",
        PlacementDecision::Dismiss => "Dismiss placement",
    }
}

/// `Documents › Task routing › Archive`: a folder ancestry as the breadcrumbs read it.
pub fn path_words(path: &[DocumentFolder]) -> String {
    std::iter::once(documents::ROOT)
        .chain(path.iter().map(|folder| folder.name.as_str()))
        .collect::<Vec<_>>()
        .join(" › ")
}

/// A destination in labelled words: its folder, any new folder it makes (said to be new),
/// and whether it is a new document or a new revision of an existing one, at the revision seen.
pub fn target_facts(target: &PlacementTarget) -> Vec<(&'static str, String)> {
    let at = path_words(&target.path);
    match &target.destination {
        PlacementDestination::Create { new_folder, .. } => {
            let mut facts = vec![(FOLDER, at.clone())];
            if let Some(name) = new_folder
                .as_deref()
                .map(str::trim)
                .filter(|n| !n.is_empty())
            {
                facts.push((NEW_FOLDER, format!("“{name}”, new: made inside {at}")));
            }
            facts.push((AS, NEW_DOCUMENT.to_owned()));
            facts
        }
        PlacementDestination::Update { document, revision } => {
            let title = target
                .document
                .as_ref()
                .map_or(document.as_str(), |page| page.title.as_str());
            vec![
                (FOLDER, at),
                (DOCUMENT, format!("{document} “{title}”, existing")),
                (
                    AS,
                    format!(
                        "A new revision after revision {revision}, its current one when reviewed"
                    ),
                ),
            ]
        }
    }
}

/// Where a decided placement actually went, from the recorded result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub facts: Vec<(&'static str, String)>,
    pub document: String,
    pub revision: u32,
    pub open: String,
}

/// What the inspector shows of a placement item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub project: Option<String>,
    /// The exact artifact proposed (`T-12:3` or `<project>:4`).
    pub source: Option<String>,
    pub title: String,
    pub reason: Option<String>,
    pub proposed: Vec<(&'static str, String)>,
    /// The existing document the proposal revises, at the revision it saw.
    pub document: Option<(String, u32)>,
    pub placed: Option<Placed>,
    /// The destination as proposed, which Redirect offers again as the library is now.
    pub target: Option<PlacementTarget>,
}

fn placed(result: &PlacementResult) -> Placed {
    Placed {
        facts: vec![
            (
                DOCUMENT,
                format!(
                    "{} “{}”, revision {}",
                    result.document, result.title, result.revision
                ),
            ),
            (FOLDER, path_words(&result.path)),
        ],
        document: result.document.clone(),
        revision: result.revision,
        open: format!("Open {} at revision {}", result.document, result.revision),
    }
}

/// The proposal of `item`, when it is a placement.
pub fn proposal(item: &InboxItem) -> Option<Proposal> {
    let target = item.placement.as_ref();
    let decided = item
        .outcome
        .as_ref()
        .and_then(|outcome| outcome.placement.as_ref());
    if target.is_none() && decided.is_none() {
        return None;
    }
    Some(Proposal {
        project: item.project.clone(),
        source: item.artifacts.first().cloned(),
        title: item.title.clone(),
        reason: item.summary.clone().filter(|reason| !reason.is_empty()),
        proposed: target.map(target_facts).unwrap_or_default(),
        document: target.and_then(|target| match &target.destination {
            PlacementDestination::Update { document, revision } => {
                Some((document.clone(), *revision))
            }
            PlacementDestination::Create { .. } => None,
        }),
        placed: decided.map(placed),
        target: target.cloned(),
    })
}

/// The open Redirect: the item, its project, what is typed and what is picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redirect {
    pub item: String,
    pub project: String,
    pub filter: String,
    /// Captured from the library the owner saw when picking; sent only on confirm.
    pub picked: Option<PlacementTarget>,
    pub new_folder: String,
}

impl Redirect {
    /// What a confirm sends: the pick, with the typed new folder when it publishes a new one.
    pub fn target(&self) -> Option<PlacementTarget> {
        let mut target = self.picked.clone()?;
        if let PlacementDestination::Create { new_folder, .. } = &mut target.destination {
            let typed = self.new_folder.trim();
            *new_folder = (!typed.is_empty()).then(|| typed.to_owned());
        }
        Some(target)
    }
}

/// A decision on its way, under its operation's key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub item: String,
    pub project: Option<String>,
    pub key: Id,
}

/// How the library the picker offers stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeStatus {
    Reading,
    Unavailable(String),
    Ready,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub test_id: String,
    pub label: String,
    pub words: String,
    pub destination: PlacementDestination,
    pub picked: bool,
}

/// The Redirect picker as it shows now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picker {
    pub status: TreeStatus,
    pub same: Option<Choice>,
    pub documents: Vec<Choice>,
    pub folders: Vec<Choice>,
    /// How many matches past `MAX_CHOICES` are not offered.
    pub more: usize,
    /// The pick in words, as it would be sent; empty before one is picked.
    pub chosen: Vec<(&'static str, String)>,
    /// Whether the pick publishes a new document, so a new folder may be named.
    pub creates: bool,
}

/// The library of `project` only when it is current: not being read, not invalidated, not
/// failed. A pick is never made from an older copy.
pub fn fresh_tree<'a>(feed: &'a Feed, project: &str) -> Result<&'a DocumentTree, TreeStatus> {
    let cache = feed.detail(&documents::tree_target(project));
    if let Some(error) = cache.and_then(|cache| cache.error.as_ref()) {
        return Err(TreeStatus::Unavailable(documents::unavailable(
            &error.message,
        )));
    }
    match (cache, documents::served_tree(feed, project)) {
        (Some(cache), Some(tree)) if !cache.loading && !cache.stale => Ok(tree),
        _ => Err(TreeStatus::Reading),
    }
}

fn same_place(a: &PlacementDestination, b: &PlacementDestination) -> bool {
    match (a, b) {
        (
            PlacementDestination::Create { folder: a, .. },
            PlacementDestination::Create { folder: b, .. },
        ) => a == b,
        (
            PlacementDestination::Update { document: a, .. },
            PlacementDestination::Update { document: b, .. },
        ) => a == b,
        _ => false,
    }
}

/// The proposed place re-read from `tree`: the same document at its current revision, or the
/// same folder (with the new folder the proposal named), when the library still holds it.
fn same(tree: &DocumentTree, proposed: &PlacementTarget) -> Option<(PlacementDestination, String)> {
    match &proposed.destination {
        PlacementDestination::Update { document, .. } => {
            let held = tree::document(tree, document)?;
            Some((
                PlacementDestination::Update {
                    document: held.id.clone(),
                    revision: held.revision,
                },
                format!(
                    "{} “{}”, now at revision {}",
                    held.id, held.title, held.revision
                ),
            ))
        }
        PlacementDestination::Create { folder, new_folder } => {
            if let Some(folder) = folder {
                tree::folder(tree, folder)?;
            }
            let at = tree::path_words(tree, folder.as_deref());
            let at = if at.is_empty() {
                documents::ROOT.to_owned()
            } else {
                format!("{} › {at}", documents::ROOT)
            };
            let words = match new_folder.as_deref() {
                Some(name) => format!("A new document in a new folder “{name}” inside {at}"),
                None => format!("A new document in {at}"),
            };
            Some((
                PlacementDestination::Create {
                    folder: folder.clone(),
                    new_folder: new_folder.clone(),
                },
                words,
            ))
        }
    }
}

/// The picker for `redirect` over the item's proposed `target`.
pub fn picker(redirect: &Redirect, proposed: Option<&PlacementTarget>, feed: &Feed) -> Picker {
    let chosen = redirect.target();
    let creates = matches!(
        chosen.as_ref().map(|target| &target.destination),
        Some(PlacementDestination::Create { .. })
    );
    let mut picker = Picker {
        status: TreeStatus::Reading,
        same: None,
        documents: Vec::new(),
        folders: Vec::new(),
        more: 0,
        chosen: chosen.as_ref().map(target_facts).unwrap_or_default(),
        creates,
    };
    let tree = match fresh_tree(feed, &redirect.project) {
        Ok(tree) => tree,
        Err(status) => {
            picker.status = status;
            return picker;
        }
    };
    picker.status = TreeStatus::Ready;
    let is_picked = |destination: &PlacementDestination| {
        redirect
            .picked
            .as_ref()
            .is_some_and(|picked| same_place(&picked.destination, destination))
    };
    picker.same = proposed
        .and_then(|proposed| same(tree, proposed))
        .map(|(destination, words)| Choice {
            test_id: "redirect-same".into(),
            label: SAME.into(),
            words,
            picked: false,
            destination,
        });
    let items: Vec<Item> = if redirect.filter.trim().is_empty() {
        tree.folders
            .iter()
            .map(|held| Item::Folder(held.id.clone()))
            .chain(
                tree.documents
                    .iter()
                    .map(|held| Item::Document(held.id.clone())),
            )
            .collect()
    } else {
        tree::search(tree, &redirect.filter)
    };
    if redirect.filter.trim().is_empty() {
        let root = PlacementDestination::Create {
            folder: None,
            new_folder: None,
        };
        picker.folders.push(Choice {
            test_id: "redirect-folder-root".into(),
            label: documents::ROOT.into(),
            words: "the library's root".into(),
            picked: is_picked(&root),
            destination: root,
        });
    }
    for item in items {
        let (list, choice) = match item {
            Item::Document(id) => {
                let Some(held) = tree::document(tree, &id) else {
                    continue;
                };
                let destination = PlacementDestination::Update {
                    document: held.id.clone(),
                    revision: held.revision,
                };
                let at = tree::path_words(tree, held.folder.as_deref());
                let choice = Choice {
                    test_id: format!("redirect-doc-{id}"),
                    label: format!("{} “{}”", held.id, held.title),
                    words: format!(
                        "current revision {} · {}",
                        held.revision,
                        if at.is_empty() {
                            documents::ROOT.to_owned()
                        } else {
                            format!("{} › {at}", documents::ROOT)
                        }
                    ),
                    picked: is_picked(&destination),
                    destination,
                };
                (&mut picker.documents, choice)
            }
            Item::Folder(id) => {
                let destination = PlacementDestination::Create {
                    folder: Some(id.clone()),
                    new_folder: None,
                };
                let choice = Choice {
                    test_id: format!("redirect-folder-{id}"),
                    label: format!(
                        "{} › {}",
                        documents::ROOT,
                        tree::path_words(tree, Some(&id))
                    ),
                    words: "existing folder".into(),
                    picked: is_picked(&destination),
                    destination,
                };
                (&mut picker.folders, choice)
            }
        };
        if list.len() < MAX_CHOICES {
            list.push(choice);
        } else {
            picker.more += 1;
        }
    }
    picker
}

impl State {
    /// Accept the proposal as it was proposed.
    pub fn accept(&mut self, id: &str, project: Option<String>) -> Vec<Effect> {
        self.decide(id, project, PlacementDecision::Accept)
    }

    /// Dismiss it: Documents is left unchanged.
    pub fn dismiss(&mut self, id: &str, project: Option<String>) -> Vec<Effect> {
        self.decide(id, project, PlacementDecision::Dismiss)
    }

    /// Opens Redirect for item `id`; nothing is picked or sent yet.
    pub fn redirect_open(&mut self, id: &str, project: &str) {
        self.redirect = Some(Redirect {
            item: id.to_owned(),
            project: project.to_owned(),
            filter: String::new(),
            picked: None,
            new_folder: String::new(),
        });
    }

    pub fn redirect_cancel(&mut self) {
        self.redirect = None;
    }

    pub fn redirect_filter(&mut self, words: &str) {
        if let Some(redirect) = &mut self.redirect {
            redirect.filter = words.to_owned();
        }
    }

    /// Picks `destination` from the library as it shows now, which must be current. The
    /// proposed place's new folder comes with it; another pick starts with none.
    pub fn redirect_pick(&mut self, feed: &Feed, destination: PlacementDestination) {
        let Some(redirect) = &mut self.redirect else {
            return;
        };
        let Ok(tree) = fresh_tree(feed, &redirect.project) else {
            return;
        };
        redirect.new_folder = match &destination {
            PlacementDestination::Create {
                new_folder: Some(name),
                ..
            } => name.clone(),
            _ => String::new(),
        };
        let destination = match destination {
            PlacementDestination::Create { folder, .. } => PlacementDestination::Create {
                folder,
                new_folder: None,
            },
            update => update,
        };
        redirect.picked = PlacementTarget::from_tree(tree, destination);
    }

    pub fn redirect_new_folder(&mut self, name: &str) {
        if let Some(redirect) = &mut self.redirect {
            redirect.new_folder = name.to_owned();
        }
    }

    /// Sends the picked destination exactly as it was shown; nothing without a pick.
    pub fn redirect_confirm(&mut self) -> Vec<Effect> {
        let Some(redirect) = &self.redirect else {
            return Vec::new();
        };
        let Some(target) = redirect.target() else {
            return Vec::new();
        };
        let (item, project) = (redirect.item.clone(), Some(redirect.project.clone()));
        self.decide(&item, project, PlacementDecision::Redirect { target })
    }

    /// One decision at a time: a second press while corrald works on the first would repeat it.
    fn decide(
        &mut self,
        id: &str,
        project: Option<String>,
        decision: PlacementDecision,
    ) -> Vec<Effect> {
        if self.sent.is_some() {
            return Vec::new();
        }
        let act = Act::new(
            &mut self.ids,
            Op::InboxDecidePlacement {
                id: id.to_owned(),
                decision,
            },
            false,
        );
        self.sent = Some(Sent {
            item: id.to_owned(),
            project,
            key: act.key.clone(),
        });
        self.refused = None;
        vec![Effect::Act(act)]
    }

    /// corrald applied the decision (`true`) or refused or failed it. A refusal leaves the
    /// item open and forgets the pick: a redirect needs a destination reviewed again.
    pub fn settled(&mut self, applied: bool) -> Option<Sent> {
        let sent = self.sent.take()?;
        let mine = self
            .redirect
            .as_ref()
            .is_some_and(|redirect| redirect.item == sent.item);
        if applied {
            if mine {
                self.redirect = None;
            }
        } else {
            self.refused = Some(sent.item.clone());
            if let Some(redirect) = self.redirect.as_mut().filter(|_| mine) {
                redirect.picked = None;
            }
        }
        Some(sent)
    }
}
