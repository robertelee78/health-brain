//! Index assertion endpoints by occurrence, not by their spelling. Only identity
//! is symmetric. Subtype traversal and the sign-to-care join are search aids.
use super::super::claims::Frequency;
use super::*;
use unicode_casefold::UnicodeCaseFold;
mod paths;
pub(super) use paths::check_paths;

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Position {
    #[default]
    Subject,
    Object,
}

impl Position {
    pub(super) fn is_subject(&self) -> bool {
        matches!(self, Self::Subject)
    }

    fn endpoint(self, claim: &Claim) -> (&[Evidence], &'static str) {
        let def = claim.relation.definition();
        match self {
            Self::Subject => (&claim.subject, def.from),
            Self::Object => (&claim.object, def.to),
        }
    }
}

impl<'a> Bound<'a> {
    pub(super) fn spans(self) -> &'a [Evidence] {
        self.endpoint.position.endpoint(self.claim).0
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::graph) struct Notice {
    evidence_revision: String,
    evidence: Vec<Evidence>,
    reviewer: String,
    reason: String,
}

impl Notice {
    pub(super) fn validate(&self, editions: &BTreeMap<String, Edition>) -> Result<()> {
        check_review(&self.reviewer, &self.reason)?;
        let book = editions
            .get(&self.evidence_revision)
            .context("unknown uncertainty revision")?;
        book.source.verify(&self.evidence)?;
        ensure!(
            self.evidence.iter().all(|e| !e.quote.trim().is_empty()
                && e.quote.chars().count() == e.span.end - e.span.start),
            "invalid uncertainty span"
        );
        Ok(())
    }
}

pub(super) fn expand<'a>(report: &'a Report, id: &str) -> Result<&'a Notice> {
    report
        .uncertainties
        .get(id)
        .filter(|n| report.snapshot.contains(&n.evidence_revision))
        .context("unknown or unavailable uncertainty")
}

pub(in crate::graph) fn words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in tokens(text) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.case_fold());
    }
    out
}

fn tokens(text: &str) -> impl Iterator<Item = &str> + Clone {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

pub(super) fn check_subtype(
    child: Bound<'_>,
    parent: Bound<'_>,
    statement: &Evidence,
) -> Result<()> {
    let ([specific], [general]) = (child.spans(), parent.spans()) else {
        anyhow::bail!("subtype needs two unambiguous mentions")
    };
    child.book.source.verify(std::slice::from_ref(statement))?;
    ensure!(
        contains(statement, specific)
            && statement.span.start == specific.span.start
            && statement.quote.chars().count() == statement.span.end - statement.span.start
            && !uncertain(child.claim)
            && !uncertain(parent.claim),
        "subtype needs the cited narrower mention and definite endpoints"
    );
    // Do not accept a shared word (including the word within the child name)
    // as evidence. The reviewer cites a directional classification statement.
    let statement = words(&statement.quote);
    let child = words(&specific.quote);
    let parent = words(&general.quote);
    let classes = statement
        .strip_prefix(&child)
        .and_then(|s| s.strip_prefix(" is "))
        .context("cite the narrower type followed by its classification")?;
    ensure!(
        !child.is_empty()
            && !parent.is_empty()
            && child != parent
            && classes.split(" and ").any(|class| {
                [
                    "a ",
                    "an ",
                    "a kind of ",
                    "a form of ",
                    "a type of ",
                    "a variety of ",
                ]
                .iter()
                .any(|cue| class.strip_prefix(cue) == Some(&parent))
            }),
        "statement does not classify this narrower type under this parent"
    );
    Ok(())
}

// Quotes and unit membership have already been verified. The evidence revision
// distinguishes even two identical sets of source spans in different archives.
type Mention = [u8; 32];
fn mention(revision: &str, spans: &[Evidence]) -> Result<Mention> {
    let mut hash = Sha256::new();
    serde_json::to_writer(&mut hash, &(revision, spans))?;
    Ok(hash.finalize().into())
}

#[derive(Default)]
struct Index<'a> {
    meaning: BTreeMap<Mention, Mention>,
    children: BTreeMap<Mention, BTreeSet<Mention>>,
    links: BTreeMap<&'a str, (Mention, Mention)>,
}

impl<'a> Index<'a> {
    fn key(&self, m: Mention) -> Mention {
        self.meaning.get(&m).copied().unwrap_or(m)
    }

    fn build(report: &'a Report, mounted_only: bool) -> Result<Self> {
        let mut index = Self::default();
        let mut neighbors = BTreeMap::<_, Vec<_>>::new();
        for (id, record) in &report.links {
            let link = &record.link;
            if mounted_only
                && (!report.snapshot.contains(&link.left.evidence_revision)
                    || !report.snapshot.contains(&link.right.evidence_revision))
            {
                continue;
            }
            let endpoint =
                |e: &Endpoint| mention(&e.evidence_revision, e.resolve(&report.editions)?.spans());
            let pair = (endpoint(&link.left)?, endpoint(&link.right)?);
            if record.verified_identity {
                neighbors.entry(pair.0).or_default().push(pair.1);
                neighbors.entry(pair.1).or_default().push(pair.0);
            }
            index.links.insert(id, pair);
        }
        // Collapse equivalent occurrences before checking the subtype DAG. A
        // cycle through an alias is just as invalid as a direct self-edge.
        for &root in neighbors.keys() {
            if index.meaning.contains_key(&root) {
                continue;
            }
            let mut stack = vec![root];
            while let Some(m) = stack.pop() {
                if index.meaning.insert(m, root).is_none() {
                    stack.extend(&neighbors[&m]);
                }
            }
        }
        let mut parents = BTreeMap::<_, usize>::new();
        for (&id, &(a, b)) in &index.links {
            let (a, b) = (index.key(a), index.key(b));
            match report.links[id].link.basis {
                Basis::Subtype { narrower, .. } => {
                    let (child, parent) = orient(narrower, a, b);
                    if index.children.entry(parent).or_default().insert(child) {
                        *parents.entry(child).or_default() += 1;
                        parents.entry(parent).or_default();
                    }
                }
                Basis::DistinctVariant | Basis::Unresolved => {
                    ensure!(
                        a != b,
                        "disputed identity cannot be traversed via another link"
                    );
                }
                _ => (),
            }
        }
        let mut roots: Vec<_> = parents
            .iter()
            .filter_map(|(&m, &n)| (n == 0).then_some(m))
            .collect();
        while let Some(parent) = roots.pop() {
            for child in index.children.get(&parent).into_iter().flatten() {
                let count = parents.get_mut(child).unwrap();
                *count -= 1;
                if *count == 0 {
                    roots.push(*child);
                }
            }
        }
        ensure!(parents.values().all(|&n| n == 0), "subtype cycle");
        Ok(index)
    }
}

pub(super) fn validate(report: &Report) -> Result<()> {
    if !report.links.is_empty() {
        Index::build(report, false)?;
    }
    Ok(())
}

#[derive(Serialize)]
struct Action<'a> {
    expand: &'a str,
}

#[derive(Serialize)]
struct Hit<'a> {
    evidence_revision: &'a str,
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    position: Option<Position>,
    role: &'static str,
    matched_by: &'static str,
    claim: &'a Claim,
    restrictions: BTreeMap<&'a str, &'a Claim>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    step_restrictions: BTreeMap<&'a str, BTreeMap<&'a str, &'a Claim>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    via_signs: Vec<(&'a str, &'a str)>,
}

#[derive(Serialize)]
pub(super) struct Results<'a> {
    schema: u8,
    link_revision: &'a str,
    groups: BTreeMap<&'static str, Vec<Hit<'a>>>,
    navigation: BTreeMap<&'a str, &'a Link>,
    uncertainties: Vec<Action<'a>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    patterns: BTreeMap<&'a str, &'a serde_json::Value>,
}

fn group(role: &'static str, relation: Relation) -> &'static str {
    match (role, relation) {
        ("to_sign", _) => "signs",
        (_, Relation::RelievesSymptom) => "direct_relief",
        ("from_condition", r) if r.care_target() => "care_subjects",
        ("to_condition", r) if r.care_target() => "illness_care",
        ("from_condition" | "to_condition", _) => "named_conditions",
        _ => role,
    }
}

fn matches(spans: &[Evidence], query: &str) -> bool {
    let mut words = spans.iter().flat_map(|e| tokens(&e.quote));
    while let Some(first) = words.next() {
        let mut candidate = std::iter::once(first).chain(words.clone());
        if query.split(' ').all(|q| {
            candidate
                .next()
                .is_some_and(|s| s.case_fold().eq(q.chars()))
        }) {
            return true;
        }
    }
    false
}

// Follow only reviewed applies_to edges in this edition. Group each attachment
// under its immediate target: a stop condition on a step is not a stop
// condition on the entire course or on another use of the same preparation.
type Attachments<'a> = BTreeMap<(&'a str, &'a str), BTreeMap<&'a str, &'a Claim>>;

fn step_restrictions<'a>(
    links: &Attachments<'a>,
    revision: &'a str,
    root: &'a str,
) -> BTreeMap<&'a str, BTreeMap<&'a str, &'a Claim>> {
    let mut linked = BTreeMap::new();
    if let Some(direct) = links.get(&(revision, root)) {
        let mut todo: Vec<_> = direct.keys().copied().collect();
        while let Some(step) = todo.pop() {
            if step != root
                && let Some(children) = links.get(&(revision, step))
                && let std::collections::btree_map::Entry::Vacant(entry) = linked.entry(step)
            {
                entry.insert(children.clone());
                todo.extend(children.keys().copied());
            }
        }
    }
    linked
}

pub(super) fn search<'a>(report: &'a Report, query: &str) -> Result<Results<'a>> {
    let query = words(query);
    ensure!(!query.is_empty(), "lookup needs at least one word");
    let index = Index::build(report, true)?;
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    let mut direct = BTreeSet::new();
    let mut selected = BTreeSet::new();
    let mut claims = Vec::new();
    let mut restrictions = Attachments::new();
    for rev in &report.snapshot {
        for (id, claim) in &report.editions[rev].claims {
            for q in &claim.qualifiers {
                if let Detail::AppliesTo(target) = &q.detail {
                    restrictions
                        .entry((rev.as_str(), target.as_str()))
                        .or_default()
                        .insert(id.as_str(), claim);
                }
            }
            let mut endpoint = |position: Position| -> Result<_> {
                let (spans, role) = position.endpoint(claim);
                let m = mention(rev, spans)?;
                let key = index.key(m);
                if matches(spans, &query) {
                    direct.insert(m);
                    selected.insert(key);
                }
                Ok((position, role, m, key))
            };
            let endpoints = [endpoint(Position::Subject)?, endpoint(Position::Object)?];
            claims.push((rev.as_str(), id.as_str(), claim, endpoints));
        }
    }
    let mut stack: Vec<_> = selected.iter().copied().collect();
    let mut narrower = BTreeSet::new();
    while let Some(parent) = stack.pop() {
        for &child in index.children.get(&parent).into_iter().flatten() {
            narrower.insert(child);
            if selected.insert(child) {
                stack.push(child);
            }
        }
    }
    // Join only an affirmed sign's *condition occurrence* to a care target.
    // No path in the other direction, no join on spelling or common remedy.
    let mut conditions = BTreeMap::<_, Vec<_>>::new();
    for &(rev, id, claim, [(_, _, _, subject), (_, role, _, object)]) in &claims {
        if role == "to_sign"
            && selected.contains(&object)
            && !uncertain(claim)
            && !claim.qualifiers.iter().any(|q| {
                matches!(
                    q.detail,
                    Detail::Polarity(Polarity::Negative) | Detail::Frequency(Frequency::Never)
                )
            })
        {
            conditions.entry(subject).or_default().push((rev, id));
        }
    }
    for (rev, id, claim, endpoints) in claims {
        let mut emit = |category, position, role, matched_by, via_signs| {
            groups.entry(category).or_default().push(Hit {
                evidence_revision: rev,
                id,
                position,
                role,
                matched_by,
                claim,
                via_signs,
                restrictions: restrictions.get(&(rev, id)).cloned().unwrap_or_default(),
                step_restrictions: step_restrictions(&restrictions, rev, id),
            });
        };
        let mut returned = false;
        for (position, role, m, key) in endpoints {
            let mut category = group(role, claim.relation);
            let mut via_signs = Vec::new();
            let matched_by = if selected.contains(&key) {
                if narrower.contains(&key) {
                    "subtype"
                } else if direct.contains(&m) {
                    "word"
                } else {
                    "identity"
                }
            } else if matches!(category, "illness_care" | "care_subjects")
                && conditions.contains_key(&key)
            {
                category = "associated_illness_care";
                via_signs = conditions[&key].clone();
                "sign_context"
            } else {
                continue;
            };
            emit(category, Some(position), role, matched_by, via_signs);
            returned = true;
        }
        // Modifiers describe this assertion, not a traversable occurrence.
        // An applies_to citation identifies another assertion, not a modifier.
        if !returned
            && claim
                .qualifiers
                .iter()
                .any(|q| !matches!(q.detail, Detail::AppliesTo(_)) && matches(&q.evidence, &query))
        {
            emit("modifiers", None, "modifier", "word", Vec::new());
        }
    }
    let mut navigation = BTreeMap::new();
    for (id, (a, b)) in &index.links {
        let record = &report.links[*id];
        let (a, b) = (index.key(*a), index.key(*b));
        if (record.verified_identity && (selected.contains(&a) || conditions.contains_key(&a)))
            || (matches!(record.link.basis, Basis::Subtype { .. })
                && selected.contains(&a)
                && selected.contains(&b))
        {
            navigation.insert(*id, &record.link);
        }
    }
    let uncertainties = report
        .uncertainties
        .iter()
        .filter(|(_, n)| {
            report.snapshot.contains(&n.evidence_revision) && matches(&n.evidence, &query)
        })
        .map(|(id, _)| Action { expand: id })
        .collect();
    let mut patterns = BTreeMap::new();
    if !report.patterns.is_empty() {
        let returned: BTreeSet<_> = groups.values().flatten().map(|hit| hit.id).collect();
        for (id, pattern) in &report.patterns {
            let members = pattern["members"]
                .as_array()
                .context("invalid pattern members")?;
            if members
                .iter()
                .all(|m| m.as_str().is_some_and(|key| returned.contains(key)))
            {
                patterns.insert(id.as_str(), pattern);
            }
        }
    }
    Ok(Results {
        schema: 1,
        patterns,
        link_revision: &report.link_revision,
        groups,
        navigation,
        uncertainties,
    })
}
