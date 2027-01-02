//! Compile against retained editions; project only the exact mounted revisions.
//! No claim, qualifier, or procedure is ever copied along a link.
use super::{
    Evidence, Source,
    claims::{Claim, Detail, Modality, Polarity, Qualifier, Relation, Target},
    readings::family,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
};

pub(super) mod lookup;
use lookup::{Notice, Position};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    schema: u8,
    editions: Vec<Archive>,
    snapshot: BTreeSet<String>,
    links: Vec<Link>,
    #[serde(default)]
    uncertainties: Vec<Notice>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    database: PathBuf,
    sha256: String,
    reviews: Vec<Review>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Review {
    claim: Claim,
    reviewer: String,
    rationale: String,
}

#[derive(Serialize)]
struct Edition {
    #[serde(skip)]
    source: Source,
    work: String,
    edition: String,
    source_revision: String,
    sha256: String,
    claims: BTreeMap<String, Claim>,
    decisions: BTreeMap<String, Decision>,
}

#[derive(Serialize)]
struct Decision {
    reviewer: String,
    rationale: String,
}

fn revision(kind: &str, value: &impl Serialize) -> Result<String> {
    let mut digest = Sha256::new();
    serde_json::to_writer(&mut digest, value)?;
    Ok(format!("{kind}:1:{:x}", digest.finalize()))
}

fn check_review(reviewer: &str, rationale: &str) -> Result<()> {
    ensure!(
        !reviewer.trim().is_empty() && !rationale.trim().is_empty(),
        "reviewer and rationale required"
    );
    Ok(())
}

impl Archive {
    fn open(self, root: &Path) -> Result<Edition> {
        // The caller pins each reviewed export independently of the proposed
        // links. Hash the transaction's pages, not the pathname before opening.
        let db = Connection::open_with_flags(
            root.join(self.database),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        db.execute_batch("BEGIN")?;
        let digest = Sha256::digest(&*db.serialize("main")?);
        ensure!(
            format!("{digest:x}") == self.sha256,
            "edition digest mismatch"
        );
        let (work, edition, source_revision): (String, String, String) = db
            .query_row(
                "SELECT json_extract(i.record,'$.work'),json_extract(i.record,'$.edition'),
                    json_extract(i.record,'$.revision')
             FROM evidence i JOIN evidence c ON i.kind=c.kind
             WHERE i.kind='edition' AND i.key='inventory' AND c.key='coverage'
               AND json_extract(i.record,'$.revision')=json_extract(c.record,'$.revision')
               AND json_extract(c.record,'$.reviewed')=json_extract(c.record,'$.inputs.scans')",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .context("incomplete or inconsistent edition ledger")?;
        ensure!(
            !work.trim().is_empty()
                && !edition.trim().is_empty()
                && source_revision.len() == 64
                && source_revision.bytes().all(|c| c.is_ascii_hexdigit()),
            "invalid edition identity"
        );
        let source = Source {
            db,
            revision: source_revision.clone(),
        };
        let mut claims = BTreeMap::new();
        let mut decisions = BTreeMap::new();
        for Review {
            claim,
            reviewer,
            rationale,
        } in self.reviews
        {
            check_review(&reviewer, &rationale)?;
            let id = claim.validate(&source)?;
            claim.check_support(&source)?;
            for e in claim
                .subject
                .iter()
                .chain(&claim.predicate)
                .chain(&claim.object)
                .chain(claim.qualifiers.iter().flat_map(|q| &q.evidence))
            {
                let unit = source.unit(&e.unit)?;
                ensure!(
                    unit.scoped
                        && unit.unresolved.is_empty()
                        && unit.id == e.unit
                        && !e.quote.trim().is_empty()
                        && e.quote.chars().count() == e.span.end - e.span.start,
                    "unresolved or invalid endpoint span"
                );
            }
            ensure!(
                claims.insert(id.clone(), claim).is_none(),
                "duplicate review"
            );
            decisions.insert(
                id,
                Decision {
                    reviewer,
                    rationale,
                },
            );
        }
        for claim in claims.values() {
            claim.check_targets(&claims)?;
        }
        Ok(Edition {
            source,
            work,
            edition,
            source_revision,
            sha256: self.sha256,
            claims,
            decisions,
        })
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Endpoint {
    evidence_revision: String,
    claim: String,
    #[serde(default, skip_serializing_if = "Position::is_subject")]
    position: Position,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Identification {
    endpoint: Endpoint,
    // Ordered IDs of reviewed claims identifying this exact mention.
    support: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reading {
    provider: String,
    model: String,
    left: Identification,
    right: Identification,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields, tag = "kind")]
enum Basis {
    Explicit { side: Side, statement: Evidence },
    Independent { readers: Box<[Reading; 2]> },
    SameMention,
    Subtype { narrower: Side, statement: Evidence },
    DistinctVariant,
    Unresolved,
}

#[derive(Serialize, Deserialize, Copy, Clone)]
#[serde(rename_all = "snake_case")]
enum Side {
    Left,
    Right,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields, tag = "kind")]
enum Comparison {
    None,
    Authored { side: Side },
    System,
    Exception { narrower: Side },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    left: Endpoint,
    right: Endpoint,
    basis: Basis,
    comparison: Comparison,
    reviewer: String,
    rationale: String,
}

#[derive(Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
enum Finding {
    Authored,
    Exception,
    Contradiction,
    UncertainWarningLead,
    UnresolvedDifference,
}

#[derive(Serialize)]
struct Compiled {
    link: Link,
    verified_identity: bool,
    finding: Option<Finding>,
}

#[derive(Serialize)]
struct Report {
    schema: u8,
    editions: BTreeMap<String, Edition>,
    link_revision: String,
    links: BTreeMap<String, Compiled>,
    snapshot: BTreeSet<String>,
    traversable: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    subtypes: Vec<String>,
    #[serde(skip)]
    uncertainties: BTreeMap<String, Notice>,
    #[serde(skip)]
    patterns: BTreeMap<String, serde_json::Value>,
    comparisons: Vec<String>,
    unavailable: Vec<String>,
}

#[derive(Clone, Copy)]
struct Bound<'a> {
    endpoint: &'a Endpoint,
    book: &'a Edition,
    claim: &'a Claim,
}

impl Endpoint {
    fn resolve<'a>(&'a self, editions: &'a BTreeMap<String, Edition>) -> Result<Bound<'a>> {
        let book = editions
            .get(&self.evidence_revision)
            .context("unknown archived evidence revision")?;
        let claim = book
            .claims
            .get(&self.claim)
            .context("endpoint not reviewed in this revision")?;
        Ok(Bound {
            endpoint: self,
            book,
            claim,
        })
    }
}

fn orient<T>(side: Side, left: T, right: T) -> (T, T) {
    match side {
        Side::Left => (left, right),
        Side::Right => (right, left),
    }
}

fn same_text(a: &[Evidence], b: &[Evidence]) -> bool {
    a.iter().map(|e| &e.quote).eq(b.iter().map(|e| &e.quote))
}

fn contains(outer: &Evidence, inner: &Evidence) -> bool {
    outer.revision == inner.revision
        && outer.unit == inner.unit
        && outer.span.scan == inner.span.scan
        && outer.span.start <= inner.span.start
        && inner.span.end <= outer.span.end
}

fn explicit(local: Bound<'_>, other: Bound<'_>, statement: &Evidence) -> Result<()> {
    local.book.source.verify(std::slice::from_ref(statement))?;
    let ([subject], [alias]) = (local.spans(), other.spans()) else {
        anyhow::bail!("explicit equivalence needs two unambiguous names")
    };
    ensure!(
        contains(statement, subject),
        "equivalence must cite the local mention"
    );
    // The cue must join the actual names, not merely occur somewhere nearby.
    let words = |s: &str| {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase)
            .collect::<Vec<_>>()
            .join(" ")
    };
    let a = words(&subject.quote);
    let b = words(&alias.quote);
    let text = words(&statement.quote);
    ensure!(
        !a.is_empty()
            && !b.is_empty()
            && a != b
            && [
                "also called",
                "is also called",
                "also called in medicine",
                "also known as",
                "is also known as",
                "is synonymous with",
                "is the same as"
            ]
            .iter()
            .any(|cue| text == format!("{a} {cue} {b}") || text == format!("{b} {cue} {a}")),
        "cite just the two names and explicit equivalence, or supply independent identification"
    );
    Ok(())
}

fn same_qualifier(a: &Qualifier, b: &Qualifier) -> bool {
    a.target == b.target && a.detail == b.detail && same_text(&a.evidence, &b.evidence)
}

fn matches_scope(a: &Claim, b: &Claim, include: impl Fn(&Qualifier) -> bool) -> bool {
    let mut left = a.qualifiers.iter().filter(|q| include(q));
    let mut right = b.qualifiers.iter().filter(|q| include(q));
    loop {
        match (left.next(), right.next()) {
            (Some(x), Some(y)) if same_qualifier(x, y) => (),
            (None, None) => return true,
            _ => return false,
        }
    }
}

fn identifying<'a>(bound: Bound<'a>, id: &str) -> Result<&'a Claim> {
    let claim = bound
        .book
        .claims
        .get(id)
        .context("unreviewed identifying evidence")?;
    ensure!(
        claim.subject == bound.spans(),
        "identification for another mention"
    );
    ensure!(
        matches!(
            claim.relation,
            Relation::Formulation
                | Relation::Ingredient
                | Relation::PreparationStep
                | Relation::Sign
                | Relation::Finding
                | Relation::Stage
                | Relation::Progression
                | Relation::AttributedCause
        ) && !same_text(&claim.subject, &claim.object)
            && !uncertain(claim),
        "not identifying evidence"
    );
    Ok(claim)
}

fn corroborate(left: Bound<'_>, right: Bound<'_>, [a, b]: &[Reading; 2]) -> Result<()> {
    ensure!(
        family(&a.provider, &a.model)? != family(&b.provider, &b.model)?,
        "same reader family"
    );
    ensure!(
        a.left == b.left
            && a.right == b.right
            && &a.left.endpoint == left.endpoint
            && &a.right.endpoint == right.endpoint,
        "reader endpoint or evidence disagreement"
    );
    let (l, r) = (&a.left.support, &a.right.support);
    ensure!(
        !l.is_empty() && l.len() == r.len(),
        "need matching evidence on both sides"
    );
    let mut measured_formula = false;
    let mut ingredient = false;
    let mut preparation = false;
    let mut observations = BTreeSet::new();
    for (x, y) in l.iter().zip(r) {
        let x = identifying(left, x)?;
        let y = identifying(right, y)?;
        ensure!(
            x.relation == y.relation
                && same_text(&x.object, &y.object)
                && matches_scope(x, y, |_| true),
            "identifying features differ"
        );
        match x.relation {
            Relation::Formulation => {
                measured_formula |= x
                    .qualifiers
                    .iter()
                    .any(|q| matches!(q.detail, Detail::Quantity))
                    && x.qualifiers
                        .iter()
                        .any(|q| matches!(q.detail, Detail::Measure));
            }
            Relation::Ingredient => ingredient = true,
            Relation::PreparationStep => preparation = true,
            _ => {
                observations.insert(x.object.iter().map(|e| &e.quote).collect::<Vec<_>>());
            }
        }
    }
    ensure!(
        measured_formula || (ingredient && preparation) || observations.len() >= 2,
        "a shared ingredient, name or isolated feature cannot establish identity"
    );
    Ok(())
}

fn uncertain(c: &Claim) -> bool {
    c.qualifiers.iter().any(|q| {
        q.target != Target::Degree && matches!(q.detail, Detail::Modality(Modality::Uncertain))
    })
}

fn uncertain_warning(c: &Claim) -> bool {
    matches!(
        c.relation,
        Relation::Caution
            | Relation::Contraindication
            | Relation::WarningSign
            | Relation::AdverseEffect
    ) && uncertain(c)
}

fn claim_polarity(q: &Qualifier) -> bool {
    q.target == Target::Claim && matches!(q.detail, Detail::Polarity(_))
}

fn contradicts(a: &Claim, b: &Claim) -> bool {
    let polarity = |claim: &Claim| {
        claim.qualifiers.iter().find_map(|q| match q.detail {
            Detail::Polarity(p) if claim_polarity(q) => Some(p),
            _ => None,
        })
    };
    a.relation == b.relation
        && same_text(&a.object, &b.object)
        && matches!(
            (polarity(a), polarity(b)),
            (Some(Polarity::Positive), Some(Polarity::Negative))
                | (Some(Polarity::Negative), Some(Polarity::Positive))
        )
        && matches_scope(a, b, |q| !claim_polarity(q))
        && a.qualifiers.iter().any(is_scope)
        && !a.qualifiers.iter().any(|q| {
            matches!(q.detail,
            Detail::Modality(m) if q.target != Target::Degree && m != Modality::Asserted)
        })
        && !a
            .qualifiers
            .iter()
            .any(|q| matches!(q.detail, Detail::Exception | Detail::AppliesTo(_)))
}

fn is_scope(q: &Qualifier) -> bool {
    matches!(
        q.detail,
        Detail::Population
            | Detail::MinimumAge(_)
            | Detail::MaximumAge(_)
            | Detail::Stage
            | Detail::Timing
            | Detail::Condition
            | Detail::InheritedScope
    )
}

fn exception(narrow: Bound<'_>, broad: Bound<'_>) -> bool {
    let (a, b) = (narrow.claim, broad.claim);
    // A narrower population alone is not evidence of qualification. Require
    // a reviewed exception anchored in the rule and in the narrower claim.
    let shared_exception = a.relation == b.relation
        && same_text(&a.object, &b.object)
        && a.qualifiers
            .iter()
            .any(|q| matches!(q.detail, Detail::Exception) && b.qualifiers.iter().any(|p| p == q));
    let explicit_target = a
        .qualifiers
        .iter()
        .any(|q| matches!(&q.detail, Detail::AppliesTo(id) if id == &broad.endpoint.claim))
        && a.qualifiers
            .iter()
            .any(|q| matches!(q.detail, Detail::Exception));
    narrow.endpoint.evidence_revision == broad.endpoint.evidence_revision
        && !uncertain(a)
        && !uncertain(b)
        && (shared_exception || explicit_target)
        && a.qualifiers
            .iter()
            .any(|q| is_scope(q) && !b.qualifiers.iter().any(|p| same_qualifier(q, p)))
        && b.qualifiers
            .iter()
            .filter(|q| is_scope(q))
            .all(|q| a.qualifiers.iter().any(|p| same_qualifier(q, p)))
}

impl Link {
    fn compile(self, editions: &BTreeMap<String, Edition>) -> Result<Compiled> {
        check_review(&self.reviewer, &self.rationale)?;
        ensure!(self.left != self.right, "self link");
        let left = self.left.resolve(editions)?;
        let right = self.right.resolve(editions)?;
        let (a, b) = (left.claim, right.claim);
        ensure!(
            (self.left.position.is_subject() && self.right.position.is_subject())
                || matches!(self.comparison, Comparison::None),
            "comparisons require subject endpoints"
        );
        let verified = match &self.basis {
            Basis::Explicit { side, statement } => {
                let (local, other) = orient(*side, left, right);
                explicit(local, other, statement)?;
                true
            }
            Basis::Independent { readers } => {
                corroborate(left, right, readers)?;
                true
            }
            Basis::SameMention => {
                ensure!(
                    self.left.evidence_revision == self.right.evidence_revision
                        && left.spans() == right.spans(),
                    "not the same edition-local mention"
                );
                true
            }
            Basis::Subtype {
                narrower,
                statement,
            } => {
                ensure!(
                    matches!(self.comparison, Comparison::None),
                    "subtype is not a comparison"
                );
                let (child, parent) = orient(*narrower, left, right);
                lookup::check_subtype(child, parent, statement)?;
                false
            }
            Basis::DistinctVariant | Basis::Unresolved => false,
        };
        if verified {
            ensure!(
                matches_scope(a, b, |q| matches!(q.detail, Detail::Variant))
                    && a.relation != Relation::FormulationVariant
                    && b.relation != Relation::FormulationVariant,
                "distinct or unverified variant"
            );
        }
        let warning = uncertain_warning(a) || uncertain_warning(b);
        let finding = if warning {
            Some(Finding::UncertainWarningLead)
        } else {
            match self.comparison {
                Comparison::None => None,
                Comparison::Authored { side } => {
                    let (author, other) = orient(side, a, b);
                    ensure!(
                        matches!(
                            author.relation,
                            Relation::Resembles
                                | Relation::Favors
                                | Relation::WeighsAgainst
                                | Relation::Prefer
                                | Relation::Substitute
                        ) && author.object == other.subject
                            && self.left.evidence_revision == self.right.evidence_revision,
                        "authored comparison needs a reviewed comparison naming the alternative"
                    );
                    Some(Finding::Authored)
                }
                Comparison::Exception { narrower } => {
                    let (narrow, broad) = orient(narrower, left, right);
                    Some(if verified && exception(narrow, broad) {
                        Finding::Exception
                    } else {
                        Finding::UnresolvedDifference
                    })
                }
                Comparison::System => Some(if verified && contradicts(a, b) {
                    Finding::Contradiction
                } else {
                    Finding::UnresolvedDifference
                }),
            }
        };
        Ok(Compiled {
            link: self,
            verified_identity: verified && !warning,
            finding,
        })
    }
}

fn compile(request: Request, root: &Path) -> Result<Report> {
    ensure!(request.schema == 1, "unsupported link schema");
    let mut editions = BTreeMap::new();
    for archive in request.editions {
        let book = archive.open(root)?;
        let id = revision("evidence", &book)?;
        ensure!(
            editions.insert(id, book).is_none(),
            "duplicate evidence revision"
        );
    }
    mount(
        request.snapshot,
        request.links,
        request.uncertainties,
        editions,
    )
}

fn mount(
    snapshot: BTreeSet<String>,
    proposed: Vec<Link>,
    notices: Vec<Notice>,
    editions: BTreeMap<String, Edition>,
) -> Result<Report> {
    let mut active = BTreeSet::new();
    for id in &snapshot {
        let book = editions.get(id).context("unknown mounted revision")?;
        ensure!(
            active.insert((&book.work, &book.edition)),
            "two revisions mounted for one edition"
        );
    }
    let mut links = BTreeMap::new();
    for link in proposed {
        let record = link.compile(&editions)?;
        let id = revision("link", &record)?;
        ensure!(links.insert(id, record).is_none(), "duplicate link");
    }
    let link_revision = revision("links", &links)?;
    let mut traversable = Vec::new();
    let mut subtypes = Vec::new();
    let mut uncertainties = BTreeMap::new();
    for notice in notices {
        notice.validate(&editions)?;
        let id = revision("uncertainty", &notice)?;
        ensure!(
            uncertainties.insert(id, notice).is_none(),
            "duplicate uncertainty"
        );
    }
    let mut comparisons = Vec::new();
    let mut unavailable = Vec::new();
    for (id, record) in &links {
        if !snapshot.contains(&record.link.left.evidence_revision)
            || !snapshot.contains(&record.link.right.evidence_revision)
        {
            unavailable.push(id.clone());
            continue;
        }
        if record.verified_identity {
            traversable.push(id.clone());
        }
        if matches!(record.link.basis, Basis::Subtype { .. }) {
            subtypes.push(id.clone());
        }
        if record.finding.is_some() {
            comparisons.push(id.clone());
        }
    }
    let report = Report {
        schema: 1,
        editions,
        link_revision,
        links,
        snapshot,
        traversable,
        subtypes,
        comparisons,
        unavailable,
        uncertainties,
        patterns: BTreeMap::new(),
    };
    lookup::validate(&report)?;
    Ok(report)
}

#[derive(clap::Args)]
pub(crate) struct Args {
    input: PathBuf,
    #[command(flatten)]
    actions: Actions,
}

#[derive(Default, clap::Args)]
pub(super) struct Actions {
    /// Search claim endpoints and modifiers. Only endpoints follow reviewed links.
    #[arg(long, conflicts_with = "expand")]
    lookup: Option<String>,
    /// Open a single source uncertainty returned by --lookup
    #[arg(long)]
    expand: Option<String>,
    /// Replay reviewed lookup paths against a separate frozen case file.
    #[arg(long, requires = "case_sha256", conflicts_with_all = ["lookup","expand"])]
    check_paths: Option<PathBuf>,
    /// Independently retained SHA-256 of the exact case file.
    #[arg(long, requires = "check_paths")]
    case_sha256: Option<String>,
}

pub(crate) fn run(args: Args) -> Result<()> {
    let request = serde_json::from_reader(BufReader::new(File::open(&args.input)?))?;
    let report = compile(
        request,
        args.input.parent().context("missing input directory")?,
    )?;
    execute(&report, args.actions)
}

impl Actions {
    pub(super) fn requested(&self) -> bool {
        self.lookup.is_some() || self.expand.is_some() || self.check_paths.is_some()
    }
}

pub(super) struct Ledger {
    pub revision: String,
    pub claims: BTreeMap<String, Claim>,
    pub decisions: BTreeMap<String, (String, String)>,
    pub notices: Vec<Notice>,
    pub patterns: BTreeMap<String, serde_json::Value>,
}

impl Ledger {
    pub(super) fn run(self, source: Source, actions: Actions) -> Result<()> {
        let (work,edition) = source.db.query_row(
            "SELECT json_extract(record,'$.work'), json_extract(record,'$.edition') FROM evidence WHERE kind='edition' AND key='inventory'",
            [], |row| Ok((row.get(0)?,row.get(1)?)))?;
        let book = Edition {
            source_revision: source.revision.clone(),
            source,
            work,
            edition,
            sha256: super::BOOK_1892.into(),
            claims: self.claims,
            decisions: self
                .decisions
                .into_iter()
                .map(|(id, (reviewer, rationale))| {
                    (
                        id,
                        Decision {
                            reviewer,
                            rationale,
                        },
                    )
                })
                .collect(),
        };
        let mut report = mount(
            BTreeSet::from([self.revision.clone()]),
            vec![],
            self.notices,
            BTreeMap::from([(self.revision, book)]),
        )?;
        report.patterns = self.patterns;
        execute(&report, actions)
    }
}

fn execute(report: &Report, args: Actions) -> Result<()> {
    if let Some(path) = args.check_paths {
        let bytes = std::fs::read(path)?;
        ensure!(
            Some(super::readings::digest(&bytes)) == args.case_sha256,
            "changed path cases"
        );
        let super::unique::Unique(cases) = serde_json::from_slice(&bytes)?;
        let summary = lookup::check_paths(report, cases)?;
        crate::emit(&summary)?;
        ensure!(summary["failed"] == 0, "reviewed retrieval failures");
        Ok(())
    } else if let Some(query) = args.lookup {
        crate::emit(&lookup::search(report, &query)?)
    } else if let Some(id) = args.expand {
        crate::emit(lookup::expand(report, &id)?)
    } else {
        crate::emit(&report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    // Small controlled editions; no production database or model access.
    fn database(root: &Path, name: &str, body: &str) -> Result<(String, String)> {
        let source = format!("{:x}", Sha256::digest(body.as_bytes()));
        let db = Connection::open(root.join(name))?;
        db.execute_batch(
            "CREATE TABLE evidence(kind TEXT,key TEXT,record TEXT);
                          CREATE TABLE page(scan INTEGER,body TEXT);",
        )?;
        db.execute("INSERT INTO page VALUES(1,?)", [&body])?;
        for (kind, key, value) in [
            (
                "edition",
                "inventory",
                json!({"work":"fixture","edition":name,"revision":source}),
            ),
            (
                "edition",
                "coverage",
                json!({"revision":source,"reviewed":1,"inputs":{"scans":1}}),
            ),
            (
                "unit",
                name,
                json!({"id":name,"path":[],"role":"text","unresolved":[],"scoped":true,
                "pieces":[{"segment":1,"passage":name,"span":{"scan":1,"start":0,"end":body.len()}}]}),
            ),
        ] {
            db.execute(
                "INSERT INTO evidence VALUES(?,?,?)",
                [kind, key, &value.to_string()],
            )?;
        }
        let sha = format!("{:x}", Sha256::digest(&*db.serialize("main")?));
        Ok((sha, source))
    }

    fn archive(root: &Path, name: &str) -> Result<Value> {
        let body = format!(
            "{name} contains salt; stir slowly. For adults it does stain, except on glass it does not stain."
        );
        let (sha, source) = database(root, name, &body)?;
        let cite = |quote: &str| {
            let start = body.find(quote).unwrap();
            json!({"unit":name,"revision":source,"quote":quote,"span":{"scan":1,"start":start,"end":start+quote.len()}})
        };
        let review = |relation: &str,
                      predicate: &str,
                      object: &str,
                      occurrence: usize,
                      qualifiers: Value| {
            let start = body.match_indices(object).nth(occurrence).unwrap().0;
            let mut evidence = cite(object);
            evidence["span"]["start"] = json!(start);
            evidence["span"]["end"] = json!(start + object.len());
            json!({"reviewer":"test","rationale":"fixture","claim":{"relation":relation,
                "subject":[cite(name)],"predicate":[cite(predicate)],"object":[evidence],"qualifiers":qualifiers}})
        };
        let q = |kind: &str, quote: &str| json!({"target":"claim","evidence":[cite(quote)],"detail":{"kind":kind}});
        let mut positive = q("polarity", "does");
        positive["detail"]["value"] = json!("positive");
        let mut negative = q("polarity", "does not");
        negative["detail"]["value"] = json!("negative");
        let adults = q("population", "adults");
        let exception = q("exception", "except on glass");
        Ok(json!({"database":name,"sha256":sha,"reviews":[
            review("ingredient","contains","salt",0,json!([])),
            review("preparation_step","stir","slowly",0,json!([])),
            review("expected_benefit","does","stain",0,json!([positive,adults,exception])),
            review("expected_benefit","does not","stain",1,json!([negative,adults,exception,q("condition","on glass")])),
        ]}))
    }

    fn run(root: &Path, input: &Value) -> Result<Report> {
        compile(Request::deserialize(input)?, root)
    }

    #[test]
    fn only_exact_reviewed_pairs_survive_snapshot_selection() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut input = json!({"schema":1,"editions":[archive(root,"Alpha")?,archive(root,"Beta")?],
            "snapshot":[],"links":[]});
        let catalog = run(root, &input)?;
        let endpoint = |name: &str, role: Relation| {
            let (revision, book) = catalog
                .editions
                .iter()
                .find(|(_, b)| b.edition == name)
                .unwrap();
            let (id, _) = book
                .claims
                .iter()
                .find(|(_, c)| c.relation == role)
                .unwrap();
            json!({"evidence_revision":revision,"claim":id})
        };
        let identify = |name: &str| {
            let e = endpoint(name, Relation::PreparationStep);
            json!({"endpoint":e,"support":[endpoint(name,Relation::Ingredient)["claim"],e["claim"]]})
        };
        let left = identify("Alpha");
        let right = identify("Beta");
        let reader = |provider: &str, model: &str| json!({"provider":provider,"model":model,"left":left,"right":right});
        input["snapshot"] = json!([
            left["endpoint"]["evidence_revision"],
            right["endpoint"]["evidence_revision"]
        ]);
        input["links"] = json!([{"left":left["endpoint"],"right":right["endpoint"],"reviewer":"test",
            "rationale":"matched recipe","comparison":{"kind":"none"},"basis":{"kind":"independent",
            "readers":[reader("openai-codex","gpt-5.6-sol"),reader("modal","DeepSeek-V4.1-Flash")]}}]);
        let original = run(root, &input)?;
        assert_eq!(original.traversable.len(), 1);
        let mut bad = input.clone();
        for reader in bad["links"][0]["basis"]["readers"].as_array_mut().unwrap() {
            for side in ["left", "right"] {
                reader[side]["support"].as_array_mut().unwrap().pop();
            }
        }
        assert!(
            run(root, &bad)
                .err()
                .unwrap()
                .to_string()
                .contains("shared ingredient")
        );
        bad = input.clone();
        bad["links"][0]["basis"]["readers"][1] = bad["links"][0]["basis"]["readers"][0].clone();
        assert!(run(root, &bad).is_err());
        bad = input.clone();
        bad["editions"][1]["reviews"][0]["claim"]["object"][0]["quote"] = json!("silt");
        assert!(run(root, &bad).is_err());
        bad = input.clone();
        bad["links"][0]["right"]["claim"] = left["endpoint"]["claim"].clone();
        assert!(run(root, &bad).is_err());

        let local = |index: usize| -> Result<Value> {
            let claim = Claim::deserialize(&input["editions"][0]["reviews"][index]["claim"])?;
            Ok(
                json!({"evidence_revision":left["endpoint"]["evidence_revision"],
                "claim":revision("claim",&claim)?}),
            )
        };
        let exception = json!({"left":local(2)?,"right":local(3)?,"reviewer":"test",
            "rationale":"qualified rule","basis":{"kind":"same_mention"},
            "comparison":{"kind":"exception","narrower":"right"}});
        input["links"].as_array_mut().unwrap().push(exception);
        let both = run(root, &input)?;
        assert_eq!(both.traversable.len(), 2);
        assert_eq!(
            both.links[&both.comparisons[0]].finding,
            Some(Finding::Exception)
        );
        let mut replacement = input["editions"][1].clone();
        replacement["reviews"][0]["rationale"] = json!("renewed review");
        input["editions"].as_array_mut().unwrap().push(replacement);
        input["snapshot"].as_array_mut().unwrap().pop();
        let missing = run(root, &input)?;
        assert_eq!(missing.unavailable, original.traversable);
        let new = missing
            .editions
            .keys()
            .find(|id| !catalog.editions.contains_key(*id))
            .unwrap();
        input["snapshot"].as_array_mut().unwrap().push(json!(new));
        let replaced = run(root, &input)?;
        assert_eq!(replaced.link_revision, both.link_revision);
        assert_eq!(replaced.unavailable, original.traversable);
        assert_eq!(replaced.traversable, both.comparisons);
        Ok(())
    }

    mod groups;

    #[test]
    fn scope_and_actual_qualification_are_both_required() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let book = archive(dir.path(), "Alpha")?;
        let mut broad = Claim::deserialize(&book["reviews"][2]["claim"])?;
        let mut narrow = Claim::deserialize(&book["reviews"][3]["claim"])?;
        let edition = Archive::deserialize(&book)?.open(dir.path())?;
        let endpoint = Endpoint {
            evidence_revision: revision("evidence", &edition)?,
            position: Position::Subject,
            claim: broad.validate(&edition.source)?,
        };
        let other = Endpoint {
            evidence_revision: endpoint.evidence_revision.clone(),
            position: Position::Subject,
            claim: narrow.validate(&edition.source)?,
        };
        let qualifies = |a: &Claim, b: &Claim| {
            exception(
                Bound {
                    endpoint: &other,
                    book: &edition,
                    claim: a,
                },
                Bound {
                    endpoint: &endpoint,
                    book: &edition,
                    claim: b,
                },
            )
        };
        assert!(qualifies(&narrow, &broad));
        assert!(!contradicts(&narrow, &broad));
        broad.qualifiers.pop();
        narrow.qualifiers.remove(2);
        assert!(!qualifies(&narrow, &broad));
        assert!(!contradicts(&narrow, &broad));
        narrow.qualifiers.pop();
        assert!(contradicts(&narrow, &broad));
        narrow.qualifiers.pop();
        assert!(!contradicts(&narrow, &broad));
        Ok(())
    }
}
