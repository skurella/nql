//! The pieces the guide shows are the code of this crate, of `nq` and of the
//! package API.

/// The code a page shows and does not compile.
fn shown(page: &str) -> impl Iterator<Item = &str> {
    let blocks = page.split("```rust ignore\n").skip(1);
    blocks.map(|block| block.split("```").next().unwrap())
}

#[test]
fn the_tutorial_shows_the_code() {
    let page = include_str!("../../../guide/tutorials/write-a-package.md");
    let code = [
        include_str!("../src/lib.rs"),
        include_str!("fs.rs"),
        include_str!("../../nq/src/workspace.rs"),
    ];
    for block in shown(page) {
        assert!(
            code.iter().any(|source| source.contains(block)),
            "the tutorial shows code that is not there:\n{block}"
        );
    }
}

/// Declarations are shown without their comments and default bodies, so each
/// line is looked for by itself.
#[test]
fn the_api_page_shows_the_declarations() {
    let page = include_str!("../../../guide/docs/packages.md");
    let code = [
        include_str!("../../nql/src/package/mod.rs"),
        include_str!("../../nql/src/package/request.rs"),
    ];
    for line in shown(page).flat_map(str::lines) {
        let line = line.trim().trim_end_matches([';', '{']).trim_end();
        assert!(
            code.iter().any(|source| source.contains(line)),
            "not in the package API: {line}"
        );
    }
}
