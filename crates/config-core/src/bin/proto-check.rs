use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::Path;
use std::process::ExitCode;
use umbriel_config_core::format_path;
use umbriel_config_core::provenance::{load_closure, Closure};
use umbriel_config_core::schema::{PathTemplate, Schema};

fn read_schema(path: &Path) -> Result<Schema, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Schema::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn templates(schema: &Schema) -> Result<Vec<(&str, PathTemplate)>, String> {
    schema.options.iter().map(|opt| {
        Ok((opt.path.as_str(), PathTemplate::parse(&opt.path)?))
    }).collect()
}

fn print_schema(schema: &Schema) -> Result<(), String> {
    templates(schema)?;
    println!("version: {}\nrevision: {}\noptions: {}", schema.version,
        schema.revision.as_deref().unwrap_or("null"), schema.options.len());
    let mut counts = BTreeMap::new();
    for opt in &schema.options {
        *counts.entry(&opt.kind).or_insert(0usize) += 1;
    }
    for (kind, count) in counts {
        println!("{kind}\t{count}");
    }
    Ok(())
}

fn print_closure(closure: &Closure) {
    println!("files (discovery order):");
    for file in &closure.files {
        let status = if closure.documents.contains_key(file) { "loaded" } else { "missing" };
        println!("  {status}\t{}", file.display());
    }
    println!("warnings ({}):", closure.warnings.len());
    for warning in &closure.warnings {
        println!("  {warning}");
    }
    if !closure.errors.is_empty() {
        println!("declaration errors ({}):", closure.errors.len());
        for error in &closure.errors {
            println!("  {error}");
        }
    }
    println!("leaves ({}):", closure.leaves.len());
    for (path, origin) in &closure.leaves {
        println!("{path}\t{}\t{}", origin.file.display(), format_path(&origin.key_path_in_file));
    }
}

fn print_coverage(schema: &Schema, closure: &Closure) -> Result<(), String> {
    let templates = templates(schema)?;
    let mut unmatched = Vec::new();
    println!("matched:");
    for (path, origin) in &closure.leaves {
        // Merge only renumbers indices. [] matches any index, so the structured
        // local path matches exactly the same templates as the merged path.
        let hits: Vec<_> = templates.iter()
            .filter(|(_, t)| t.matches(&origin.key_path_in_file))
            .map(|(name, _)| *name)
            .collect();
        if hits.is_empty() {
            unmatched.push(path);
        } else {
            println!("{path}\t{}", hits.join(", "));
        }
    }
    println!("unmatched ({}):", unmatched.len());
    for path in unmatched {
        println!("{path}");
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [cmd, path] if cmd == "schema" => print_schema(&read_schema(Path::new(path))?),
        [cmd, root] if cmd == "closure" => {
            print_closure(&load_closure(Path::new(root))?);
            Ok(())
        }
        [cmd, schema, root] if cmd == "coverage" => {
            print_coverage(&read_schema(Path::new(schema))?, &load_closure(Path::new(root))?)
        }
        _ => Err("usage: proto-check schema <schema.json> | closure <config.toml> | coverage <schema.json> <config.toml>".into()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
