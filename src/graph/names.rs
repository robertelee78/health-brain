//! A reviewed spelling index, separate from claim identity and discovery hints.
use super::identity::lookup::words as normalize;
use super::{Evidence, Source, unique::Unique};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{BufReader, BufWriter, Write},
    path::{Path, PathBuf},
};

#[cfg(test)]
mod tests;
mod validation;

#[derive(clap::Args)]
pub(crate) struct Args {
    /// Pinned edition database or @book
    book: PathBuf,
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Validate a reviewed register and write a new deterministic index
    Build { register: PathBuf, output: PathBuf },
    /// Find verified meanings; expand one ID to inspect the link evidence
    Lookup {
        index: PathBuf,
        query: String,
        #[arg(long)]
        expect: String,
        #[arg(long)]
        expand: Option<String>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Input {
    concepts: Vec<Concept>,
    sources: BTreeMap<String, Terminology>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Terminology {
    version: String,
    citation: String,
    license: String,
    license_reviewer: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Concept {
    id: String,
    scope: String,
    printed: Evidence,
    reviewer: String,
    rationale: String,
    names: Vec<Name>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Name {
    label: String,
    reviewer: String,
    rationale: String,
    basis: Basis,
}

// A reviewed attestation is an input, not an inference from word co-occurrence.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Identification {
    provider: String,
    model: String,
    receipt_sha256: String,
    concept: String,
    label: String,
    evidence: Evidence,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Basis {
    // The title itself is page metadata outside the body pieces. Cite
    // both the title and a verified use of its alternative in the article.
    ArticleHeading {
        span: crate::anchors::Slice,
        quote: String,
        mention: Evidence,
    },
    // Opt-in grammatical variant, never a global stemming rule.
    Singular,
    Explicit {
        statement: Evidence,
        mention: Evidence,
    },
    Headings {
        first: Evidence,
        second: Evidence,
        mention: Evidence,
    },
    Independent {
        mention: Evidence,
        sol: Box<Identification>,
        glm: Box<Identification>,
    },
    Modern {
        source: String,
        version: String,
        entry: String,
    },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Index {
    schema: u8,
    revision: String,
    input: Input,
    postings: BTreeMap<String, BTreeSet<String>>,
}

fn build(source: &Source, mut input: Input) -> Result<Index> {
    validation::validate(source, &input)?;
    input.concepts.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    let mut postings = BTreeMap::<String, BTreeSet<String>>::new();
    for c in &mut input.concepts {
        c.names.sort_unstable_by(|a, b| a.label.cmp(&b.label));
        for label in std::iter::once(c.printed.quote.as_str())
            .chain(c.names.iter().map(|n| n.label.as_str()))
        {
            postings
                .entry(normalize(label))
                .or_default()
                .insert(c.id.clone());
        }
    }
    Ok(Index {
        schema: 1,
        revision: source.revision.clone(),
        input,
        postings,
    })
}

fn pin(index: &Index) -> Result<String> {
    let mut hash = Sha256::new();
    serde_json::to_writer(&mut hash, index)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn read<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let Unique(value) = serde_json::from_reader(BufReader::new(File::open(path)?))?;
    Ok(serde_json::from_value(value)?)
}

fn load(source: &Source, path: &Path, expected: &str) -> Result<Index> {
    let index: Index = read(path)?;
    ensure!(
        index.schema == 1 && index.revision == source.revision && pin(&index)? == expected,
        "wrong name index version, edition or digest"
    );
    let rebuilt = build(source, index.input)?;
    ensure!(
        rebuilt.postings == index.postings && pin(&rebuilt)? == expected,
        "inconsistent name index"
    );
    Ok(rebuilt)
}

fn lookup(index: &Index, query: &str, expand: Option<&str>) -> Result<Value> {
    let key = normalize(query);
    ensure!(!key.is_empty(), "empty name");
    let mut matches = Vec::new();
    for id in index.postings.get(&key).into_iter().flatten() {
        let pos = index
            .input
            .concepts
            .binary_search_by(|c| c.id.cmp(id))
            .ok()
            .context("unknown concept")?;
        let c = &index.input.concepts[pos];
        if let Some(selected) = expand {
            if selected != id {
                continue;
            }
            let mut out = serde_json::to_value(c)?;
            let mut sources = BTreeMap::new();
            for name in &c.names {
                if let Basis::Modern { source, .. } = &name.basis {
                    sources.insert(source, &index.input.sources[source]);
                }
            }
            out["sources"] = json!(sources);
            return Ok(out);
        }
        let matched = c
            .names
            .iter()
            .find(|n| normalize(&n.label) == key)
            .map_or(c.printed.quote.as_str(), |n| n.label.as_str());
        let alternatives: Vec<_> = std::iter::once(c.printed.quote.as_str())
            .chain(c.names.iter().map(|n| n.label.as_str()))
            .filter(|s| *s != matched)
            .collect();
        let mut hit = json!({"id":id,"scope":c.scope,"matched":matched,"printed":c.printed,"alternatives":alternatives});
        for name in &c.names {
            if let Basis::Modern {
                source,
                version,
                entry,
            } = &name.basis
            {
                hit["terminology"][&name.label] =
                    json!({"source":source,"version":version,"entry":entry});
            }
        }
        matches.push(hit);
    }
    ensure!(
        expand.is_none(),
        "concept is not a verified match for this name"
    );
    Ok(json!({"matches":matches}))
}

pub(crate) fn run(args: Args) -> Result<()> {
    let book = if args.book == Path::new("@book") {
        crate::install::installed_pack()?.0
    } else {
        args.book
    };
    let source = Source::open(&book)?;
    match args.action {
        Action::Build { register, output } => {
            let index = build(&source, read(&register)?)?;
            let mut file = BufWriter::new(File::create_new(output)?);
            serde_json::to_writer(&mut file, &index)?;
            file.flush()?;
            file.get_ref().sync_all()?;
            crate::emit(
                &json!({"names_sha256":pin(&index)?,"revision":index.revision,"concepts":index.input.concepts.len(),"sources":index.input.sources}),
            )
        }
        Action::Lookup {
            index,
            query,
            expect,
            expand,
        } => crate::emit(&lookup(
            &load(&source, &index, &expect)?,
            &query,
            expand.as_deref(),
        )?),
    }
}
