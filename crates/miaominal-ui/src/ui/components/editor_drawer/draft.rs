//! Only explicit UI dismissals and switches ask to discard edits. Successful saves,
//! catalog refreshes and tab restoration still use the controller directly.
use crate::ui::i18n;
use gpui_kit::{App, Context, Entity, PromptButton, PromptLevel, Window};
use std::{
    cell::Cell,
    hash::{BuildHasher, Hash, RandomState},
};

/// Compare raw input values so that incomplete drafts and edits undone by the user
/// are handled correctly. Keep no extra copy of passwords or script contents.
#[derive(Default)]
pub(in crate::ui) struct DraftBaseline {
    state: RandomState,
    initial: Cell<u64>,
}

impl DraftBaseline {
    pub(in crate::ui) fn stamp(&self, fields: impl Hash) -> u64 {
        self.state.hash_one(fields)
    }

    pub(in crate::ui) fn reset(&self, stamp: u64) {
        self.initial.set(stamp);
    }

    pub(in crate::ui) fn changed(&self, stamp: u64) -> bool {
        self.initial.get() != stamp
    }
}

pub(in crate::ui) trait Draft: Sized + 'static {
    fn dirty_revision(&self, cx: &App) -> Option<u64>;
    fn discard(&mut self, cx: &mut Context<Self>);
}

pub(in crate::ui) fn close_action<T: Draft>(owner: Entity<T>) -> impl Fn(&mut Window, &mut App) {
    move |window, cx| guard(&owner, window, cx, |this, _, cx| this.discard(cx))
}

pub(in crate::ui) fn guard<T: Draft>(
    owner: &Entity<T>,
    window: &mut Window,
    cx: &mut App,
    proceed: impl FnOnce(&mut T, &mut Window, &mut Context<T>) + 'static,
) {
    let Some(revision) = owner.read(cx).dirty_revision(cx) else {
        return owner.update(cx, |this, cx| proceed(this, window, cx));
    };
    let answer = window.prompt(
        PromptLevel::Warning,
        &i18n::string("editor_drawer.discard_question"),
        None,
        &[
            PromptButton::cancel(i18n::string("dialogs.common.cancel")),
            PromptButton::new(i18n::string("editor_drawer.discard")),
        ],
        cx,
    );
    let owner = owner.downgrade();
    window
        .spawn(cx, async move |cx| {
            if answer.await == Ok(1) {
                let _ = cx.update(|window, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        if this.dirty_revision(cx) == Some(revision) {
                            proceed(this, window, cx);
                        }
                    });
                });
            }
        })
        .detach();
}
