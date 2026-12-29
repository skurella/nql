use nql::plan::builder::Builder;
use nql::stdlib::corpus::load_catalogs;
use nql::stdlib::function_catalog;
use nql::stdlib::types::type_catalog;
use nql::syntax::parser::parse;
fn main() {
    let corpus = std::fs::read_to_string("/home/user/nql/rust/corpus/corpus.json").unwrap();
    let schemas = load_catalogs(&corpus);
    let (functions, types) = (function_catalog(), type_catalog());
    let piece = std::env::args().nth(1).unwrap_or(" | {a: it, b: it}".to_string());
    for n in [10usize, 14, 16, 18, 20] {
        let q = format!("{{a: 1}}{}", piece.repeat(n));
        let ast = parse(&q).unwrap();
        let t = std::time::Instant::now();
        let built = Builder::new(&schemas[0].1, &functions, &types).build(&ast);
        println!("rs {n} {:?} ok={}", t.elapsed(), built.is_ok());
    }
}
