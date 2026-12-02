//! Rust bindings for the Kense Labs K language grammar.

use tree_sitter_language::LanguageFn;

unsafe extern "C" {
    fn tree_sitter_klang() -> *const ();
}

// The upstream generated function returns a pointer to a static TSLanguage.
pub const LANGUAGE: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_klang) };

pub const HIGHLIGHTS: &str = include_str!("../highlights.scm");
