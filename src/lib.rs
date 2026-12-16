//! Консольный редактор текста и исходного кода с просмотром Markdown.
//!
//! `key`, `keymap`, `input`, `app` не обращаются к терминалу и тестируются отдельно;
//! работа с терминалом собрана в `term`, отрисовка в `ui`.

pub mod app;
pub mod brackets;
pub mod buffer;
pub mod changes;
pub mod cli;
pub mod clipboard;
pub mod code;
pub mod command;
pub mod comment;
pub mod config;
pub mod console;
pub mod diag;
pub mod dialog;
pub mod encoding;
pub mod file;
pub mod fileops;
pub mod files;
pub mod git;
pub mod graphics;
pub mod i18n;
pub mod indent;
pub mod input;
pub mod key;
pub mod keymap;
pub mod layout;
pub mod links;
pub mod mdline;
pub mod mermaid;
pub mod pane;
pub mod picker;
pub mod preview;
pub mod project;
pub mod recovery;
pub mod scripts;
pub mod search;
pub mod session;
pub mod settings;
pub mod style;
pub mod term;
pub mod tex;
pub mod typing;
pub mod ui;
pub mod update;
pub mod view;
