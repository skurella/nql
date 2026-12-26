//! The pieces the tutorial shows are the code of this crate and of `nq`.

#[test]
fn the_tutorial_shows_the_code() {
    let page = include_str!("../../../guide/tutorials/write-a-package.md");
    let code = [
        include_str!("../src/lib.rs"),
        include_str!("fs.rs"),
        include_str!("../../nq/src/workspace.rs"),
    ];
    let mut blocks = page.split("```rust ignore\n").skip(1);
    for block in &mut blocks {
        let shown = block.split("```").next().unwrap();
        assert!(
            code.iter().any(|source| source.contains(shown)),
            "the tutorial shows code that is not there:\n{shown}"
        );
    }
}
