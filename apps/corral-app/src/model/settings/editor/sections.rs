//! Edits to whole-table capability settings: inheritance uses the merged draft, but a key
//! already set in the child must be written back to its own file.

use std::collections::{BTreeMap, btree_map::Entry};

use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

use super::super::{configs, document, resolved};
use super::Editor;

impl Editor {
    /// Edits keys of `section` in the named capability set. If the child only inherits this
    /// table, the first edit copies the complete merged table into the child before writing.
    pub(super) fn edit_section<'a>(
        &mut self,
        set: &str,
        section: &str,
        changes: impl FnOnce(Option<&dyn TableLike>) -> Vec<(&'a str, Option<Value>)>,
    ) -> Result<(), String> {
        let view = document::parse(&self.view())?;
        let effective = resolved::config_item(&view, set, section);
        let edits = changes(effective.and_then(|(_, item)| item.as_table_like()));
        let path = configs::path(set, &[section]);
        let at = configs::path(set, &[]);
        let owns_section = effective.is_some_and(|(origin, _)| origin == set);
        let masks_parent = document::get(&view, &configs::path(set, &["extends"]))
            .and_then(Item::as_str)
            .filter(|parent| *parent != set)
            .and_then(|parent| document::get(&view, &configs::path(parent, &[section])))
            .and_then(Item::as_table_like)
            .is_some();
        let mut docs = BTreeMap::<_, DocumentMut>::new();
        for (key, value) in edits {
            let key = configs::path(set, &[section, key]);
            let holder = self.holder(if owns_section { &key.0 } else { &path.0 });
            let doc = match docs.entry(holder) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let mut doc = document::parse(self.text(holder))?;
                    if !owns_section
                        && let Some(table) = document::table_mut(doc.as_table_mut(), &at.0, true)
                    {
                        let item = effective.map(|(_, item)| item.clone());
                        table.insert(section, local_table(item));
                    }
                    entry.insert(doc)
                }
            };
            match value {
                Some(value) => document::set(doc, &key, value),
                None => document::remove(doc, &key),
            }
        }
        for (holder, mut doc) in docs {
            if masks_parent
                && let Some(item) = document::table_mut(doc.as_table_mut(), &at.0, false)
                    .and_then(|table| table.get_mut(section))
            {
                keep_empty_override(item);
            }
            *self.text_mut(holder) = doc.to_string();
        }
        self.added = None;
        Ok(())
    }
}

fn keep_empty_override(item: &mut Item) {
    // Dotted tables serialize only their keys. An empty one needs a header or braces to
    // keep the child's whole-table override from disappearing.
    match item {
        Item::Table(table) if table.is_empty() => {
            table.set_dotted(false);
            table.set_implicit(false);
        }
        Item::Value(Value::InlineTable(table)) if table.is_empty() => table.set_dotted(false),
        _ => {}
    }
}

fn local_table(item: Option<Item>) -> Item {
    let mut item = item.unwrap_or_else(|| Item::Table(Table::new()));
    if let Item::Table(table) = &mut item {
        // Give the copy its own position in its new file, including any delegation routes.
        unposition(table);
        // Keep the child's override even after clearing the last inherited key.
        table.set_implicit(false);
        table.set_dotted(false);
    }
    item
}

fn unposition(table: &mut Table) {
    table.set_position(None);
    for (_, item) in table.iter_mut() {
        match item {
            Item::Table(nested) => unposition(nested),
            Item::ArrayOfTables(array) => array.iter_mut().for_each(unposition),
            _ => {}
        }
    }
}
