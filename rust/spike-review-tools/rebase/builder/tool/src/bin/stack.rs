//! stack MODE BYTES OPEN MIDDLE CLOSE [N]: nests OPEN^n MIDDLE CLOSE^n as deep as the parser
//! accepts (or N), then runs MODE (build | all | parse) on a thread with BYTES of stack.
//! Prints depth; a stack overflow kills the process.
use nql::plan::builder::Builder;
use nql::stdlib::corpus::load_catalogs;
use nql::stdlib::function_catalog;
use nql::stdlib::types::type_catalog;
use nql::syntax::parser::parse;

fn on<T: Send>(bytes: usize, f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|s| std::thread::Builder::new().stack_size(bytes).spawn_scoped(s, f).unwrap().join().unwrap())
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (mode, bytes) = (a[0].as_str(), a[1].parse::<usize>().unwrap());
    let make = |n: usize| format!("{}{}{}", a[2].repeat(n), a[3], a[4].repeat(n));
    let n = match a.get(5) {
        Some(n) => n.parse().unwrap(),
        None => on(256 << 20, || (1..600).take_while(|&n| parse(&make(n)).is_ok()).last().unwrap()),
    };
    let query = make(n);
    let corpus = std::fs::read_to_string("/home/user/nql/rust/corpus/corpus.json").unwrap();
    let schemas = load_catalogs(&corpus);
    let schema = &schemas.iter().find(|(n, _)| n == "optional").unwrap().1;
    let functions = function_catalog();
    let types = type_catalog();
    let build = |ast: &nql::syntax::ast::Expression| {
        let r = Builder::new(schema, &functions, &types).build(ast);
        (ast.depth(), r.is_ok())
    };
    let out = match mode {
        "build" => {
            let ast = on(256 << 20, || parse(&query).unwrap());
            let out = on(bytes, || build(&ast));
            on(256 << 20, move || drop(ast));
            out
        }
        "parse" => {
            let ast = on(bytes, || parse(&query).unwrap());
            let d = ast.depth();
            on(256 << 20, move || drop(ast));
            (d, true)
        }
        "drop" => {
            let ast = on(256 << 20, || parse(&query).unwrap());
            let d = ast.depth();
            on(bytes, move || drop(ast));
            (d, true)
        }
        _ => on(bytes, || {
            let ast = parse(&query).unwrap();
            build(&ast)
        }),
    };
    println!("{n} {} {}", out.0, out.1);
}
