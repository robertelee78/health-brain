//! Check reviewed retrieval, never rescore reader proposals. Claim IDs bind
//! every role and qualifier. Arcs bind each restriction to its actual step.
use super::*;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cases {
    registry: String,
    snapshot: BTreeSet<String>,
    link_revision: String,
    questions: BTreeMap<String, Case>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    query: String,
    unsupported: bool,
    hits: Vec<Expected>,
    uncertainties: BTreeSet<String>,
    #[serde(default)]
    patterns: BTreeSet<String>,
}

#[derive(Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
struct Expected {
    edition: String,
    group: String,
    role: String,
    claim: String,
    via_signs: BTreeSet<(String, String)>,
    attachments: BTreeSet<(String, String)>,
}

fn expected_hit(group: &str, hit: &Hit<'_>) -> Expected {
    let direct = hit
        .restrictions
        .keys()
        .map(|id| (hit.id.to_owned(), (*id).to_owned()));
    let deeper = hit.step_restrictions.iter().flat_map(|(parent, children)| {
        children
            .keys()
            .map(move |id| ((*parent).to_owned(), (*id).to_owned()))
    });
    Expected {
        edition: hit.evidence_revision.into(),
        group: group.into(),
        role: hit.role.into(),
        claim: hit.id.into(),
        via_signs: hit
            .via_signs
            .iter()
            .map(|(rev, id)| ((*rev).into(), (*id).into()))
            .collect(),
        attachments: direct.chain(deeper).collect(),
    }
}

pub(in crate::graph::identity) fn check_paths(report: &Report, cases: Value) -> Result<Value> {
    let suite: Cases = serde_json::from_value(cases)?;
    ensure!(
        suite.registry == crate::graph::registry::pin()
            && suite.snapshot == report.snapshot
            && !suite.snapshot.is_empty()
            && suite.link_revision == report.link_revision,
        "stale registry, mount or reviewed link set"
    );
    ensure!(!suite.questions.is_empty(), "no path cases");
    let mut results = BTreeMap::new();
    let mut failed = 0;
    for (question, case) in suite.questions {
        ensure!(
            !question.trim().is_empty() && case.unsupported == case.hits.is_empty(),
            "expected explicit unsupported case or required results"
        );
        let result = search(report, &case.query)?;
        let actual: BTreeSet<_> = result
            .groups
            .iter()
            .flat_map(|(group, hits)| hits.iter().map(move |h| expected_hit(group, h)))
            .collect();
        let count = case.hits.len();
        let expected: BTreeSet<_> = case.hits.into_iter().collect();
        ensure!(expected.len() == count, "duplicate path expectation");
        let mut notices = BTreeSet::new();
        for action in result.uncertainties {
            expand(report, action.expand)?.validate(&report.editions)?;
            notices.insert(action.expand.to_owned());
        }
        let patterns: BTreeSet<_> = result.patterns.keys().map(|s| (*s).to_owned()).collect();
        let passed =
            expected == actual && notices == case.uncertainties && patterns == case.patterns;
        failed += usize::from(!passed);
        results.insert(
            question,
            json!({"passed":passed,"missing":expected.difference(&actual).collect::<Vec<_>>(),
            "unexpected":actual.difference(&expected).collect::<Vec<_>>(),
            "missing_uncertainties":case.uncertainties.difference(&notices).collect::<Vec<_>>(),
            "unexpected_uncertainties":notices.difference(&case.uncertainties).collect::<Vec<_>>(),
            "missing_patterns":case.patterns.difference(&patterns).collect::<Vec<_>>(),
            "unexpected_patterns":patterns.difference(&case.patterns).collect::<Vec<_>>() }),
        );
    }
    Ok(json!({"method":"reviewed_lookup_paths:1","failed":failed,"questions":results}))
}
