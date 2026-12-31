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
    let mut sentences = text.split_inclusive(['.', '?', '!']).peekable();
    while let Some(sentence) = sentences.next() {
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
        let lower = line.to_ascii_lowercase();
        if !Claim::clear_scope(&lower)
            || lower
                .split(|c: char| !c.is_alphabetic())
                .any(|s| crate::graph::claims::cue(s).is_some())
        {
            continue;
        }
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
        // Only nominate the whole preceding stage, never an isolated time
        // limit. "This" is an unresolved reference until checked by an editor.
        let continuation = sentences
            .peek()
            .and_then(|s| s.trim().strip_suffix('.'))
            .and_then(|s| {
                s.strip_prefix("After this")
                    .map(|rest| (&s[.."After this".len()], rest))
            })
            .filter(|(_, rest)| rest.starts_with(char::is_whitespace));
        if let Some((predicate, rest)) = continuation {
            let next = rest.trim();
            if let Some((actor, action)) = next.split_once(" may be ")
                && !actor.is_empty()
                && !action.is_empty()
                && !next.contains([',', ';', ':'])
                && Claim::clear_scope(&next.to_ascii_lowercase())
                && next.split_whitespace().filter(|s| *s == "may").count() == 1
                && !next
                    .to_ascii_lowercase()
                    .split(|c: char| !c.is_alphabetic())
                    .any(|s| s != "may" && crate::graph::claims::cue(s).is_some())
                && !next.split_whitespace().any(|s| {
                    matches!(
                        s,
                        "not"
                            | "never"
                            | "except"
                            | "unless"
                            | "if"
                            | "but"
                            | "and"
                            | "before"
                            | "after"
                    )
                })
            {
                let mut qualifiers = vec![
                    Qualifier {
                        target: Target::Claim,
                        detail: Detail::Modality(Modality::Possible),
                        evidence: anchor(&next[actor.len() + 1..actor.len() + 4])?,
                    },
                    Qualifier {
                        target: Target::Object,
                        detail: Detail::InheritedScope,
                        evidence: anchor(line)?,
                    },
                ];
                // Preserve the coordinated phrase intact. Do not guess how
                // a trailing modifier distributes over the alternatives.
                let mut material = action
                    .split_whitespace()
                    .skip_while(|word| *word != "with")
                    .skip(1);
                if let Some(first) = material.next()
                    && material.any(|s| s == "or")
                    && material.next().is_some()
                {
                    let start = first.as_ptr() as usize - action.as_ptr() as usize;
                    qualifiers.push(Qualifier {
                        target: Target::Subject,
                        detail: Detail::Alternative,
                        evidence: anchor(&action[start..])?,
                    });
                }
                let follow = Claim {
                    subject: anchor(next)?,
                    relation: Relation::After,
                    predicate: anchor(predicate)?,
                    object: anchor(line)?,
                    qualifiers,
                };
                follow.validate(w.source)?;
                claims.push(claim);
                claims.push(follow);
                continue;
            }
        }
        claims.push(claim);
    }
    Ok(claims)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proposed_antecedent_is_the_entire_stage_not_just_the_endpoint() -> Result<()> {
        let s = crate::graph::readings::tests::fixture()?;
        let a = "After the wound closes, it should be covered for two days until dry. After this it may be dressed with";
        let b = "oil or cream on linen. After this it may be washed.";
        s.db.execute("UPDATE page SET body=?1", [a])?;
        s.db.execute("INSERT INTO page VALUES(2,?1)", [b])?;
        s.db.execute("UPDATE evidence SET record=json_set(record,'$.pieces[0].span.end',?1,'$.pieces[#]',json_object('passage','p','segment',2,'span',json_object('scan',2,'start',0,'end',?2)))",[a.chars().count(),b.chars().count()])?;
        let units = s.units()?;
        let w = Window::new(&s, &units, 0)?;
        let found = extract(&w)?;
        assert_eq!(found.len(), 2);
        let next = &found[1];
        assert_eq!(next.object[0].quote, a.split_once('.').unwrap().0);
        assert_eq!(next.predicate[0].quote, "After this");
        assert_eq!(next.subject[1].quote, "oil or cream on linen");
        assert_eq!(next.qualifiers[0].evidence[0].quote, "may");
        assert_eq!(next.qualifiers[2].detail, Detail::Alternative);
        assert_eq!(
            next.qualifiers[2].evidence[0].quote,
            "oil or cream on linen"
        );
        let dir = tempfile::tempdir()?;
        let pair = Pair::new(&w, None)?;
        let p = inventory(&pair, &w, dir.path())?;
        let ids = found
            .iter()
            .map(|c| c.validate(&s))
            .collect::<Result<Vec<_>>>()?;
        let mut draft = json!({"binding":p.binding,"author":"editor","claims":found,"patterns":[],
          "decisions":{"piece:0":{"disposition":{"include":ids},"evidence":p.pieces,"rationale":"First stage and transition"},
          "piece:1":{"disposition":{"include":[ids[1]]},"evidence":p.pieces,"rationale":"Continued alternatives"}}});
        assert_eq!(
            entries(&w, &mut serde_json::from_value(draft.clone())?, &p)?.len(),
            2
        );
        draft["claims"][1]["qualifiers"]
            .as_array_mut()
            .unwrap()
            .pop();
        assert!(entries(&w, &mut serde_json::from_value(draft)?, &p).is_err());
        Ok(())
    }
    #[test]
    fn order_preserves_limits_across_pieces_without_resolving_unmarked_prose() -> Result<()> {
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
