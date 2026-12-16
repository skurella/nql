use std::io::{BufRead, Write};
use nql::plan::builder::Builder;
use nql::plan::format::TypeFormatter;
use nql::syntax::parser::parse;
use nql::tooling::{describe_schema, plan_graph, typed_spans};
use serde_json::{json, Value as Json};

fn main() {
    let catalogs = nql::stdlib::corpus::load_catalogs(include_str!("/home/user/nql/rust/corpus/corpus.json"));
    let functions = nql::stdlib::function_catalog();
    let types = nql::stdlib::types::type_catalog();
    let out = std::io::stdout();
    let mut out = out.lock();
    let h = std::thread::Builder::new().stack_size(256 << 20).spawn(move || {
        let mut res = Vec::new();
        for (name, c) in &catalogs {
            res.push(json!(["schema", name, describe_schema(c)]).to_string());
        }
        for line in std::io::stdin().lock().lines() {
            let line = line.unwrap();
            let (catalog, query): (String, String) = serde_json::from_str(&line).unwrap();
            let schema = catalogs.get(&catalog).unwrap();
            let r: Json = match parse(&query) {
                Err(_) => json!(null),
                Ok(ast) => match Builder::new(schema, &functions, &types).build(&ast) {
                    Err(_) => json!(null),
                    Ok(built) => {
                        let mut f = TypeFormatter::new();
                        let hovers: Vec<Json> = typed_spans(&ast, &built).into_iter()
                            .map(|(span, ty)| json!([span.start, span.end, f.format(&ty)])).collect();
                        let graph = plan_graph(&built.plan, built.root, |n| built.source_span(n), &mut TypeFormatter::new());
                        json!({"hovers": hovers, "graph": graph})
                    }
                },
            };
            res.push(r.to_string());
        }
        res
    }).unwrap();
    for l in h.join().unwrap() { writeln!(out, "{l}").unwrap(); }
}
