//! A Who runs what row's profile picker: a menu of the row's fallback and every profile, one
//! its job cannot run shown with why and not chosen. Choosing edits the row's key in the draft.

use nsh_base::{menu, menu_item};
use nsh_core::prelude::*;

use super::super::config_fields::edit;
use super::super::parts::cell;
use super::Line;
use crate::model::Form;
use crate::model::settings::who_runs::{Job, NO_SET, NO_SET_SHORT};
use crate::state::AppState;
use crate::ui::kit::button::menu_trigger;
use crate::ui::kit::overlay::counted;
use crate::ui::tokens::{Token, color};

/// The row's picker, `btn-who-<job>`, its entries `seg-who-<job>-<value>`; a Build review row
/// whose Build profile has no set to hold a reviewer says so instead.
pub(super) fn picker(app: AppState, line: &Line) -> AnyElement {
    let row = &line.row;
    if row.key.is_none() {
        let words = if row.job == Job::BuildReview && app.form == Form::Terminal {
            NO_SET_SHORT
        } else if row.job == Job::BuildReview {
            NO_SET
        } else {
            row.empty_label()
        };
        return cell(app, words, Token::Ink3, false).into_element();
    }
    let chosen = row.chosen();
    let label = line
        .offers
        .iter()
        .find(|offer| offer.pick == chosen)
        .map(|offer| offer.label.clone())
        .or_else(|| row.profile.clone())
        .unwrap_or_default();
    let slug = row.job.slug();
    let mut picker = menu()
        .popup_style(|s| {
            s.bg(color(Token::Surface))
                .border_1()
                .border_color(color(Token::Rule2))
        })
        .on_open_change(counted(app))
        .trigger(menu_trigger(
            app,
            label.clone(),
            format!("{} profile: {label}", row.job.label()),
            &format!("btn-who-{slug}"),
        ));
    for offer in &line.offers {
        let enabled = offer.reason.is_none();
        let marked = offer.pick == chosen;
        let change = row.edit(&offer.pick);
        let words = if marked {
            format!("✓ {}", offer.label)
        } else {
            offer.label.clone()
        };
        picker = picker.child(
            menu_item()
                .accessibility_label(offer.label.clone())
                .disabled(!enabled)
                .on_select(move || {
                    if let Some(change) = change.clone() {
                        edit(app, change);
                    }
                })
                .cursor_pointer()
                .hover(|s| s.bg(color(Token::Hover)))
                .focus(|s| s.bg(color(Token::Hover)))
                .child(
                    view()
                        .test_id(&format!("seg-who-{slug}-{}", offer.slug()))
                        .child(cell(
                            app,
                            words,
                            if enabled { Token::Ink } else { Token::Ink3 },
                            marked,
                        )),
                ),
        );
    }
    picker.into_element()
}
