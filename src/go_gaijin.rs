use tree_sitter::Language;
use tree_sitter_language::LanguageFn;

unsafe extern "C" {
    fn tree_sitter_golang() -> *const ();
}

pub(crate) fn language() -> Language {
    // SAFETY: This is the generated language entry point from ABI 15, compiled
    // alongside its matching scanner and header in build.rs.
    unsafe { LanguageFn::from_raw(tree_sitter_golang) }.into()
}
