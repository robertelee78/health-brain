use super::*;
use crate::graph::claims::{Detail, Modality, Qualifier, Relation, Target};

// A grammatical ordering alone does not resolve pronouns, establish a
// treatment indication, or authorise an extra stop/change instruction.
pub(super) fn extract(w: &Window) -> Result<Vec<Claim>> {
    let target = &w.parts["target"];
    let unit = target.unit;
    let mut claims = Vec::new();
    if unit.role != "text" || !unit.scoped || !unit.unresolved.is_empty() {
        return Ok(claims);
    }
    let text = target.text.as_str();
    let anchor = |part: &str| {
        let start = part.as_ptr() as usize - text.as_ptr() as usize;
        w.source.anchor(unit, start..start + part.len())
    };
    for sentence in text.split_inclusive(['.', '?', '!']) {
        let Some(line) = sentence.trim().strip_suffix('.') else {
            continue;
        };
        let Some((lead, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        if !lead.eq_ignore_ascii_case("after") {
            continue;
        }
        let Some((reference, event)) = rest.split_once(',') else {
            continue;
        };
        let reference = reference.trim();
        let event = event.trim();
        if reference.split_whitespace().count() < 2
            || rest.contains([';', ':'])
            || event.contains(',')
            || rest.split_whitespace().any(|s| {
                matches!(
                    s.to_ascii_lowercase().as_str(),
                    "not"
                        | "never"
                        | "unless"
                        | "except"
                        | "if"
                        | "but"
                        | "and"
                        | "before"
                        | "after"
                )
            })
        {
            continue;
        }
        let words: Vec<_> = event.split_whitespace().collect();
        let Some(i) = words.iter().position(|s| *s == "should") else {
            continue;
        };
        if i == 0
            || words.get(i + 1) != Some(&"be")
            || words.len() <= i + 2
            || words[i + 2..].contains(&"should")
        {
            continue;
        }
        let mut qualifiers = vec![Qualifier {
            target: Target::Claim,
            detail: Detail::Modality(Modality::Recommended),
            evidence: anchor(words[i])?,
        }];
        let until = words
            .iter()
            .position(|s| *s == "until")
            .unwrap_or(words.len());
        if until <= i + 2
            || until + 1 == words.len()
            || words[until..].iter().filter(|s| **s == "until").count() > 1
        {
            continue;
        }
        let span = |first: usize, end: usize| {
            let start = words[first].as_ptr() as usize - event.as_ptr() as usize;
            let last = words[end - 1];
            &event[start..last.as_ptr() as usize - event.as_ptr() as usize + last.len()]
        };
        if let Some(j) = words[..until].iter().rposition(|s| *s == "for")
            && j > i + 2
            && until >= j + 3
            && matches!(
                words[until - 1],
                "minute"
                    | "minutes"
                    | "hour"
                    | "hours"
                    | "day"
                    | "days"
                    | "week"
                    | "weeks"
                    | "month"
                    | "months"
            )
        {
            qualifiers.push(Qualifier {
                target: Target::Subject,
                detail: Detail::Duration,
                evidence: anchor(span(j, until))?,
            });
        }
        if until < words.len() {
            qualifiers.push(Qualifier {
                target: Target::Subject,
                detail: Detail::Timing,
                evidence: anchor(span(until, words.len()))?,
            });
        }
        let claim = Claim {
            subject: anchor(event)?,
            relation: Relation::After,
            predicate: anchor(lead)?,
            object: anchor(reference)?,
            qualifiers,
        };
        claim.validate(w.source)?;
        claims.push(claim);
    }
    Ok(claims)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn order_preserves_limits_across_pieces_without_resolving_this() -> Result<()> {
        let s = crate::graph::readings::tests::fixture()?;
        let a = "Épisode. After the fever subsides, the patient should be watched for two";
        let b = "or three hours until the pulse settles. After this he should be moved. After rest, he should not be moved. After the meal, he should not be moved.";
        s.db.execute("UPDATE page SET body=?1", [a])?;
        s.db.execute("INSERT INTO page VALUES(2,?1)", [b])?;
        s.db.execute("UPDATE evidence SET record=json_set(record,'$.pieces[0].span.end',?1,'$.pieces[#]',json_object('passage','p','segment',2,'span',json_object('scan',2,'start',0,'end',?2)))",[a.chars().count(),b.chars().count()])?;
        let units = s.units()?;
        let w = Window::new(&s, &units, 0)?;
        let found = extract(&w)?;
        assert_eq!(found.len(), 1);
        let c = &found[0];
        assert_eq!(c.relation, Relation::After);
        assert_eq!(c.object[0].quote, "the fever subsides");
        assert_eq!(c.subject[0].quote, "the patient should be watched for two");
        assert_eq!(c.qualifiers[1].detail, Detail::Duration);
        assert_eq!(c.qualifiers[1].evidence[1].quote, "or three hours");
        assert_eq!(c.qualifiers[2].evidence[0].quote, "until the pulse settles");
        Ok(())
    }
}
