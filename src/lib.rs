//! Núcleo del editor. El ejecutable solo arranca `app::run`.

pub mod announce;
pub mod app;
pub mod background;
pub mod blocks;
pub mod dialogs;
pub mod document;
pub mod editor;
pub mod files;
mod folds;
pub mod form;
pub mod highlight;
pub mod lines;
pub mod preferences;
pub mod recovery;
pub mod search;
pub mod session;
pub mod shortcuts;
pub mod storage;
pub mod symbols;
pub mod tabs;
pub mod tree;
