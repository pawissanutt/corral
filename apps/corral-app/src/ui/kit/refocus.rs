//! Keyboard focus carried over a rebuild: a view that builds its controls again (the shell in a
//! palette's new tokens, a row of actions that changes) names the control to focus next, by its
//! test id, in a [`Refocus`] context it provides; that control, once built and mounted, takes
//! the focus and clears the name.

use nsh_core::prelude::*;

/// The test id of the control to focus once it is built, provided as a context.
#[derive(Clone, Copy)]
pub struct Refocus(pub Signal<Option<String>>);

/// `build`'s controls focused by test id through `target`.
pub fn scope(
    target: Signal<Option<String>>,
    build: impl FnOnce() -> AnyElement + 'static,
) -> AnyElement {
    let build = std::cell::Cell::new(Some(build));
    dynamic(move || {
        provide_context(Refocus(target));
        untracked(|| build.take().map(|build| build()))
    })
    .into_element()
}

/// Focuses `handle` once it is mounted, when the scope around it names `test_id`.
pub fn watch(test_id: &str, handle: ElementRef) {
    let Some(Refocus(target)) = use_context::<Refocus>() else {
        return;
    };
    let id = test_id.to_owned();
    effect(move || {
        if target.with(|named| named.as_deref() == Some(id.as_str())) {
            // Runs only while this control stays: one a rebuild takes away leaves the name
            // for the control built in its place.
            after_answer(move || {
                if handle.node().is_some() {
                    target.set(None);
                    handle.focus();
                }
            });
        }
    });
}
