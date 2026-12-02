//! The served tree as the page walks it: a folder's contents, the chain of folders above an item
//! (the breadcrumbs), the destinations a move or a publish offers, and the search over titles,
//! types, descriptions and folder names. Everything here reads only `DocumentTree`.

use std::collections::BTreeSet;

use corral_types::{Document, DocumentFolder, DocumentTree};

use super::Item;

/// One visible entry in the hierarchical tree listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeNode {
    pub item: Item,
    pub depth: usize,
    pub expanded: bool,
    pub has_children: bool,
    pub count: usize,
}

/// A folder or a document's number: `F-12` and `D-12` are 12.
pub fn number(id: &str) -> u64 {
    id.split_once('-')
        .and_then(|(_, n)| n.parse().ok())
        .unwrap_or_default()
}

pub fn folder<'a>(tree: &'a DocumentTree, id: &str) -> Option<&'a DocumentFolder> {
    tree.folders.iter().find(|folder| folder.id == id)
}

pub fn document<'a>(tree: &'a DocumentTree, id: &str) -> Option<&'a Document> {
    tree.documents.iter().find(|document| document.id == id)
}

/// The folders from the root down to `folder` itself; a parent the tree does not hold, or a
/// loop in what was served, ends the chain rather than running on.
pub fn chain<'a>(tree: &'a DocumentTree, folder: Option<&str>) -> Vec<&'a DocumentFolder> {
    let mut chain: Vec<&DocumentFolder> = Vec::new();
    let mut at = folder;
    while let Some(id) = at {
        let Some(found) = self::folder(tree, id) else {
            break;
        };
        if chain.iter().any(|held| held.id == found.id) {
            break;
        }
        chain.push(found);
        at = found.parent.as_deref();
    }
    chain.reverse();
    chain
}

/// The folder names from the root down to `folder`, joined as the breadcrumbs read.
pub fn path_words(tree: &DocumentTree, folder: Option<&str>) -> String {
    chain(tree, folder)
        .iter()
        .map(|folder| folder.name.as_str())
        .collect::<Vec<_>>()
        .join(" › ")
}

/// The folder an item stands in: a folder's parent, a document's folder.
pub fn parent_of(tree: &DocumentTree, item: &Item) -> Option<String> {
    match item {
        Item::Folder(id) => folder(tree, id).and_then(|folder| folder.parent.clone()),
        Item::Document(id) => document(tree, id).and_then(|document| document.folder.clone()),
    }
}

/// What a folder holds directly (the root's for none): its subfolders, then its documents, each
/// in the order corrald served them (name, then ID).
pub fn contents(tree: &DocumentTree, folder: Option<&str>) -> Vec<Item> {
    let folders = tree
        .folders
        .iter()
        .filter(|held| held.parent.as_deref() == folder)
        .map(|held| Item::Folder(held.id.clone()));
    let documents = tree
        .documents
        .iter()
        .filter(|held| held.folder.as_deref() == folder)
        .map(|held| Item::Document(held.id.clone()));
    folders.chain(documents).collect()
}

/// How many subfolders and documents a folder holds directly.
pub fn counts(tree: &DocumentTree, folder: &str) -> (usize, usize) {
    let folders = tree
        .folders
        .iter()
        .filter(|held| held.parent.as_deref() == Some(folder))
        .count();
    let documents = tree
        .documents
        .iter()
        .filter(|held| held.folder.as_deref() == Some(folder))
        .count();
    (folders, documents)
}

/// Every item whose words hold every typed word, ignoring case: a folder by its name and the
/// names above it, a document by its title, type, description and the names of the folders it
/// is in. Folders first, then documents, each in served order.
pub fn search(tree: &DocumentTree, typed: &str) -> Vec<Item> {
    let words: Vec<String> = typed.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let matches = |haystack: &str| {
        let haystack = haystack.to_lowercase();
        words.iter().all(|word| haystack.contains(word.as_str()))
    };
    let folders = tree
        .folders
        .iter()
        .filter(|held| matches(&path_words(tree, Some(&held.id))))
        .map(|held| Item::Folder(held.id.clone()));
    let documents = tree
        .documents
        .iter()
        .filter(|held| {
            matches(&format!(
                "{} {} {} {}",
                held.title,
                held.doc_type,
                held.description.as_deref().unwrap_or_default(),
                path_words(tree, held.folder.as_deref())
            ))
        })
        .map(|held| Item::Document(held.id.clone()));
    folders.chain(documents).collect()
}

/// Where a folder or a document can go: the root, then every folder by its path. The engine
/// decides whether a move is allowed (a folder into itself is refused there), so all are offered.
pub fn destinations(tree: &DocumentTree) -> Vec<(Option<String>, String)> {
    let mut folders: Vec<(Option<String>, String)> = tree
        .folders
        .iter()
        .map(|held| (Some(held.id.clone()), path_words(tree, Some(&held.id))))
        .collect();
    folders.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
    std::iter::once((None, super::ROOT.to_owned()))
        .chain(folders)
        .collect()
}

/// Depth-first visible tree nodes respecting `collapsed` folder IDs.
pub fn visible(tree: &DocumentTree, collapsed: &BTreeSet<String>) -> Vec<TreeNode> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    walk_visible(tree, None, 0, collapsed, &mut seen, &mut out);
    out
}

fn walk_visible(
    tree: &DocumentTree,
    parent: Option<&str>,
    depth: usize,
    collapsed: &BTreeSet<String>,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<TreeNode>,
) {
    for held in tree
        .folders
        .iter()
        .filter(|held| held.parent.as_deref() == parent)
    {
        if !seen.insert(held.id.clone()) {
            continue;
        }
        let (subfolders, docs) = counts(tree, &held.id);
        let count = subfolders + docs;
        let has_children = count > 0;
        let expanded = !collapsed.contains(&held.id);
        out.push(TreeNode {
            item: Item::Folder(held.id.clone()),
            depth,
            expanded,
            has_children,
            count,
        });
        if expanded && has_children {
            walk_visible(tree, Some(&held.id), depth + 1, collapsed, seen, out);
        }
    }
    for held in tree
        .documents
        .iter()
        .filter(|held| held.folder.as_deref() == parent)
    {
        out.push(TreeNode {
            item: Item::Document(held.id.clone()),
            depth,
            expanded: false,
            has_children: false,
            count: held.revision as usize,
        });
    }
}

/// All folder IDs in `tree` that hold at least one child folder or document.
pub fn collapsible_folders(tree: &DocumentTree) -> Vec<String> {
    tree.folders
        .iter()
        .filter(|held| {
            let (f, d) = counts(tree, &held.id);
            f + d > 0
        })
        .map(|held| held.id.clone())
        .collect()
}

/// The highest folder and document numbers the tree holds: what a newly made one goes past.
pub fn highest(tree: &DocumentTree) -> (u64, u64) {
    let folders = tree.folders.iter().map(|held| number(&held.id)).max();
    let documents = tree.documents.iter().map(|held| number(&held.id)).max();
    (folders.unwrap_or_default(), documents.unwrap_or_default())
}

/// The types the tree already uses, beside the usual ones, that start with what is typed.
pub fn type_suggestions(tree: Option<&DocumentTree>, typed: &str) -> Vec<String> {
    let typed = typed.trim().to_lowercase();
    let mut out: Vec<String> = Vec::new();
    let used = tree.into_iter().flat_map(|tree| {
        tree.documents
            .iter()
            .map(|held| held.doc_type.to_lowercase())
    });
    for kind in super::TYPES
        .iter()
        .map(|kind| (*kind).to_owned())
        .chain(used)
    {
        if kind.starts_with(&typed) && kind != typed && !out.contains(&kind) {
            out.push(kind);
        }
    }
    out
}
