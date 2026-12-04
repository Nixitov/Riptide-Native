//! Aggregate console `xbox.*` call sites across container files.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

use crate::{CallClass, calls};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub types: Vec<String>,
    pub count: usize,
    pub example: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub symbol: String,
    pub total: usize,
    pub shaders: usize,
    pub signatures: Vec<Signature>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub path: String,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Inventory {
    pub symbols: Vec<Symbol>,
    pub skipped: Vec<Skipped>,
}

#[derive(Default)]
struct SymbolBuild {
    total: usize,
    shaders: usize,
    signatures: BTreeMap<Vec<String>, (usize, String)>,
}

fn is_container(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                extension.eq_ignore_ascii_case("dxbc") || extension.eq_ignore_ascii_case("bin")
            })
}

fn display_path(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Walk `root` non-recursively and aggregate called `xbox.*` declarations.
pub fn scan(root: &Path) -> std::io::Result<Inventory> {
    let mut paths: Vec<PathBuf> = fs::read_dir(root)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| is_container(path))
        .collect();
    paths.sort();

    let mut builds: BTreeMap<String, SymbolBuild> = BTreeMap::new();
    let mut skipped = Vec::new();
    for path in paths {
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                skipped.push(Skipped {
                    path: display_path(&path, root),
                    error: error.to_string(),
                });
                continue;
            }
        };
        let sites = match calls(&bytes) {
            Ok(sites) => sites,
            Err(errors) => {
                skipped.push(Skipped {
                    path: display_path(&path, root),
                    error: errors
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join("; "),
                });
                continue;
            }
        };
        let mut seen = BTreeSet::new();
        for site in sites
            .into_iter()
            .filter(|site| site.class == CallClass::Xbox && site.count > 0)
        {
            let build = builds.entry(site.symbol.clone()).or_default();
            build.total += site.count;
            seen.insert(site.symbol.clone());
            for shape in site.arguments {
                let entry = build
                    .signatures
                    .entry(shape.types)
                    .or_insert_with(|| (0, display_path(&path, root)));
                entry.0 += shape.count;
            }
        }
        for symbol in seen {
            builds.entry(symbol).or_default().shaders += 1;
        }
    }

    let mut symbols: Vec<Symbol> = builds
        .into_iter()
        .map(|(symbol, build)| {
            let mut signatures: Vec<Signature> = build
                .signatures
                .into_iter()
                .map(|(types, (count, example))| Signature {
                    types,
                    count,
                    example,
                })
                .collect();
            signatures.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.types.cmp(&b.types)));
            Symbol {
                symbol,
                total: build.total,
                shaders: build.shaders,
                signatures,
            }
        })
        .collect();
    symbols.sort_by(|a, b| b.total.cmp(&a.total).then_with(|| a.symbol.cmp(&b.symbol)));
    skipped.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Inventory { symbols, skipped })
}

impl Inventory {
    pub fn to_tsv(&self) -> String {
        let mut out = String::from("symbol\ttotal\tshaders\tsignature\tcalls\texample\n");
        for symbol in &self.symbols {
            for signature in &symbol.signatures {
                writeln!(
                    out,
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    symbol.symbol,
                    symbol.total,
                    symbol.shaders,
                    signature.types.join(","),
                    signature.count,
                    signature
                        .example
                        .replace('\t', "\\t")
                        .replace('\n', "\\n")
                        .replace('\r', "\\r")
                )
                .expect("writing to a String is infallible");
            }
        }
        for skipped in &self.skipped {
            writeln!(out, "skipped\t{}\t{}", skipped.path, skipped.error)
                .expect("writing to a String is infallible");
        }
        writeln!(out, "skipped: {}", self.skipped.len())
            .expect("writing to a String is infallible");
        out
    }

    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"symbols\":[");
        for (index, symbol) in self.symbols.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            write!(
                out,
                "{{\"symbol\":\"{}\",\"total\":{},\"shaders\":{},\"signatures\":[",
                json(&symbol.symbol),
                symbol.total,
                symbol.shaders
            )
            .expect("writing to a String is infallible");
            for (index, signature) in symbol.signatures.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str("{\"types\":[");
                for (index, ty) in signature.types.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    write!(out, "\"{}\"", json(ty)).expect("writing to a String is infallible");
                }
                write!(
                    out,
                    "],\"count\":{},\"example\":\"{}\"}}",
                    signature.count,
                    json(&signature.example)
                )
                .expect("writing to a String is infallible");
            }
            out.push_str("]}");
        }
        out.push_str("],\"skipped\":[");
        for (index, skipped) in self.skipped.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            write!(
                out,
                "{{\"path\":\"{}\",\"error\":\"{}\"}}",
                json(&skipped.path),
                json(&skipped.error)
            )
            .expect("writing to a String is infallible");
        }
        out.push_str("]}\n");
        out
    }
}

fn json(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch < ' ' => {
                write!(&mut out, "\\u{:04x}", ch as u32)
                    .expect("writing to a String is infallible");
            }
            ch => out.push(ch),
        }
    }
    out
}
