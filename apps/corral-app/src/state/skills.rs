//! Source-bound skill requests and replies, independent of the mounted Settings tab. Every
//! request names the saved config the set's skills are listed against (`skills::context`);
//! switching a skill is a draft edit (`skills::switch`), not a request.
use super::AppState;
use crate::client::requests::{self, ClientRequest};
use crate::model::{
    Id,
    settings::{
        editor::Part,
        skills::{self, Context, Editor, Request},
    },
};
use nsh_core::prelude::*;

/// The store, the project in scope and the saved config the Configs part shows; none until all
/// three are known.
pub(crate) fn context(app: AppState) -> Option<Context> {
    let store = app.feed.with(|feed| feed.store.clone());
    let project = app.project_scope().project().map(ToString::to_string);
    app.settings
        .with(|state| skills::context(store, project, &state.config))
}

pub(crate) fn edit(app: AppState, ctx: &Context, update: impl FnOnce(&mut Editor)) {
    app.settings
        .update(|state| update(state.skills.entry(ctx.clone()).or_default()));
}

fn send(app: AppState, ctx: &Context, action: impl FnOnce(&mut Editor) -> Option<Request>) {
    if untracked(|| context(app).as_ref() != Some(ctx))
        || app
            .settings
            .with_untracked(|state| state.config.part != Part::Configs)
        || app.feed.with_untracked(skills::unavailable).is_some()
    {
        return;
    }
    let request_id = requests::new_id();
    let fixture = app.automation_preview();
    app.settings.update(|state| {
        let editor = state.skills.entry(ctx.clone()).or_default();
        if editor.pending.is_some() {
            return;
        }
        let Some(request) = action(editor) else {
            return;
        };
        if request.too_large() {
            editor.failed(
                "Markdown is too large to send. Shorten it and try again; your draft is kept."
                    .into(),
            );
            return;
        }
        editor.problem = None;
        editor.pending = Some((Id::from(&request_id), request.clone()));
        if fixture {
            // The sample's switches live beside its file, which therefore stays as read.
            editor.settle(state.skill_fixture.reply(&request));
        } else if !requests::send(ClientRequest::PiSkills {
            request_id,
            request,
        }) {
            editor.failed("Not sent: the app's connection task is not running.".into());
        }
    });
}

pub(crate) fn list(app: AppState, ctx: &Context) {
    send(app, ctx, |editor| editor.list(ctx));
}

pub(crate) fn get(app: AppState, ctx: &Context, id: &str) {
    send(app, ctx, |editor| editor.get(ctx, id));
}

pub(crate) fn save(app: AppState, ctx: &Context) {
    send(app, ctx, |editor| editor.save(ctx));
}

pub(super) fn settle(app: AppState) {
    let reason = computed(move || app.feed.with(skills::unavailable));
    effect(move || {
        let pending: Vec<_> = app.settings.with(|state| {
            state
                .skills
                .iter()
                .filter_map(|(ctx, editor)| {
                    let (key, _) = editor.pending.as_ref()?;
                    Some((ctx.clone(), key.clone()))
                })
                .collect()
        });
        let replies = app.feed.with(|feed| {
            pending
                .into_iter()
                .map(|(ctx, key)| {
                    let reply = feed.operations.get(&key).filter(|op| !op.loading).cloned();
                    (ctx, reply)
                })
                .collect::<Vec<_>>()
        });
        let unavailable = reason.get();
        untracked(|| {
            for (ctx, reply) in replies {
                if let Some(reply) = reply {
                    edit(app, &ctx, |editor| editor.settle(reply));
                } else if unavailable.is_some() {
                    edit(app, &ctx, |editor| {
                        editor.failed("Connection interrupted. Read again before retrying; unsaved Markdown is kept.".into())
                    });
                }
            }
        });
    });
}
