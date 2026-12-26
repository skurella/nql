//! `nq packages` and `nq functions`.

use std::sync::Arc;

use nql::package::{Manifest, Package, Run};
use nql::plan::functions::{Default as ArgumentDefault, Function, Parameter, PassedBy};
use nql::session::Session;
use unicode_width::UnicodeWidthStr;

use crate::failure::{Failure, Result};
use crate::layout::{render, tree, Paint};

/// Lines of `(name, text)` with the names padded.
fn table(rows: &[(String, String)], indent: &str, paint: Paint) -> String {
    let width = rows.iter().map(|r| r.0.width()).max().unwrap_or(0);
    let mut out = String::new();
    for (name, text) in rows {
        let pad = " ".repeat(width - name.width());
        let line = format!("{indent}{}{pad}  {text}", paint.bold(name));
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

fn opens(manifest: &Manifest) -> String {
    let mut ways: Vec<String> = manifest
        .schemes
        .iter()
        .filter(|s| *s == &manifest.name || s.starts_with(&manifest.name))
        .map(|s| format!("{s}:…"))
        .collect();
    ways.extend(manifest.extensions.iter().map(|e| format!("*.{e}")));
    if manifest.name == "git" {
        ways.push("a directory with .git".to_string());
    }
    ways.join(" ")
}

fn access(manifest: &Manifest) -> &'static str {
    match (manifest.reads, manifest.writes) {
        (true, true) => "read, write",
        (true, false) => "read",
        _ => "write",
    }
}

fn package(package: &dyn Package, paint: Paint) -> String {
    let manifest = package.manifest();
    let mut out = format!(
        "{}: {}\n\n  {}\n  opens: {}\n",
        paint.bold(&manifest.name),
        manifest.summary,
        access(&manifest),
        opens(&manifest),
    );
    let options: Vec<(String, String)> = manifest
        .options
        .iter()
        .map(|o| (o.name.clone(), o.summary.clone()))
        .collect();
    if !options.is_empty() {
        out.push_str("\noptions (after the location as ?name=value, or with -O, or in nq.yaml):\n");
        out.push_str(&table(&options, "  ", paint));
    }
    let types: Vec<String> = package
        .types()
        .iter()
        .map(|t| t.qualified_name().to_string())
        .collect();
    if !types.is_empty() {
        out.push_str("\ntypes, as in x::(");
        out.push_str(&types[0]);
        out.push_str("):\n");
        let mut line = String::from(" ");
        for ty in types {
            if line.len() + ty.len() > 92 {
                out.push_str(line.trim_end());
                out.push('\n');
                line = String::from(" ");
            }
            line.push(' ');
            line.push_str(&ty);
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

pub fn packages(session: &Session, name: Option<&str>, paint: Paint) -> Result<String> {
    let all = session.packages();
    let Some(name) = name else {
        let rows: Vec<(String, String)> = all
            .iter()
            .map(|p| {
                let m = p.manifest();
                let text = format!("{}  ({}; {})", m.summary, access(&m), opens(&m));
                (m.name, text)
            })
            .collect();
        let mut out = table(&rows, "", paint);
        out.push_str("\nnq packages NAME shows a package's options and types.\n");
        return Ok(out);
    };
    all.iter()
        .find(|p| p.manifest().name == name)
        .map(|p| package(p.as_ref(), paint))
        .ok_or_else(|| {
            let names: Vec<String> = all.iter().map(|p| p.manifest().name).collect();
            Failure::wrong(format!(
                "no package '{name}'; the packages are {}",
                names.join(", ")
            ))
        })
}

fn parameter(parameter: &Parameter) -> String {
    let ty = parameter.ty.as_ref().map(|t| t.name().to_string());
    let name = parameter.name;
    let text = match ty {
        Some(ty) => format!("{name}: {ty}"),
        None => name.to_string(),
    };
    match parameter.passed_by {
        PassedBy::Position => text,
        PassedBy::Name => {
            let example = parameter.example.unwrap_or("…");
            match parameter.default {
                Some(ArgumentDefault::Required) => format!("{name}: {example}"),
                _ => format!("[{name}: {example}]"),
            }
        }
    }
}

/// The ways to call a function, each once.
fn forms(function: &Arc<dyn Function>) -> Vec<String> {
    let mut forms: Vec<String> = Vec::new();
    for parameters in function.signatures_parameters() {
        let parameters: Vec<String> = parameters.iter().map(parameter).collect();
        let form = format!("{}({})", function.name(), parameters.join(", "));
        if !forms.contains(&form) {
            forms.push(form);
        }
    }
    forms
}

fn is_operator(name: &str) -> bool {
    !name.starts_with(|c: char| c.is_ascii_alphabetic()) || matches!(name, "and" | "or" | "not")
}

/// The function's example, run.
fn output(session: &Session, example: &str, paint: Paint) -> Option<String> {
    let prepared = session.prepare(example).ok()?;
    let value = prepared.run_in(Run::new()).ok()?;
    let mut out = String::new();
    render(&tree(prepared.ty(), &value), paint, 0, 0, 0, &mut out);
    Some(out)
}

pub fn functions(session: &Session, name: Option<&str>, paint: Paint) -> Result<String> {
    let all = &session.functions().functions;
    let Some(name) = name else {
        let summary = |name: &str| {
            let doc = all[name].doc();
            doc.map_or(String::new(), |d| d.summary.to_string())
        };
        let (operators, named): (Vec<&String>, Vec<&String>) =
            all.keys().partition(|name| is_operator(name));
        let rows = |names: &[&String]| -> Vec<(String, String)> {
            names.iter().map(|n| (n.to_string(), summary(n))).collect()
        };
        let mut out = table(&rows(&named), "", paint);
        out.push_str(&format!("\n{}\n", paint.bold("operators")));
        out.push_str(&table(&rows(&operators), "  ", paint));
        out.push_str("\nnq functions NAME shows how to call one, with an example.\n");
        return Ok(out);
    };
    let Some(function) = all.get(name) else {
        let named = all.keys().filter(|n| !is_operator(n));
        let names: Vec<String> = named.cloned().collect();
        return Err(Failure::wrong(format!(
            "no function '{name}'\nfunctions: {}",
            crate::report::list(name, &names)
        )));
    };
    let mut out = String::new();
    let doc = function.doc();
    out.push_str(&format!(
        "{}: {}\n",
        paint.bold(name),
        doc.map_or("", |d| d.summary)
    ));
    if !is_operator(name) {
        out.push('\n');
        for form in forms(function) {
            out.push_str(&format!("  {form}\n"));
        }
    }
    if let Some(doc) = doc {
        out.push_str(&format!("\n  $ nq '{}'\n", doc.example));
        if let Some(result) = output(session, doc.example, paint) {
            for line in result.lines() {
                out.push_str(&format!("  {line}\n"));
            }
        }
    }
    Ok(out)
}
