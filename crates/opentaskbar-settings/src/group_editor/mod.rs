//! App-group editor: a separate GPUI process (`--app-group-editor`) that
//! creates, edits and dissolves dock app groups.
//!
//! `model` is the pure, GPUI-free view-model; `catalog` turns the
//! installed-app list into it on a worker thread; `persist` commits the
//! result to the settings file; `layout` holds the dialog geometry and
//! colours; `view` is the window itself.
mod catalog;
mod layout;
pub(crate) mod model;
mod persist;
mod view;

pub use view::run_app_group_editor;
pub(crate) use view::shadow_hsla;

#[cfg(test)]
mod layout_tests;
