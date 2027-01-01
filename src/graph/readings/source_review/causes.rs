//! A colon and a sequence of explicit numbered subheadings carry a
//! predicate across units. Numbering is not a clinical time sequence.
use super::*;
use crate::graph::claims::{Detail, Qualifier, Relation, Target};

pub(super) fn candidates(w: &Window) -> Result<BTreeMap<String, Claim>> {
    let target = w.parts["target"].unit;
    let mut parts: Vec<_> = w.parts.values().collect();
    parts.sort_by_key(|p| {
        let s = p.unit.pieces[0].span;
        (s.scan, s.start)
    });
    let mut out = BTreeMap::new();
    for (i, head) in parts.iter().enumerate() {
        let valid = |u: &Unit| u.scoped && u.unresolved.is_empty() && u.role == "text";
        if !valid(head.unit) || head.unit.path.len() != 2 {
            continue;
        }
        let line = head.text.trim();
        let lower = line.to_ascii_lowercase();
        let Some(rest) = lower.strip_prefix("the most frequent causes of ") else {
            continue;
        };
        let Some(subject) = rest.strip_suffix(" are:") else {
            continue;
        };
        if subject.is_empty() || !subject.eq_ignore_ascii_case(&head.unit.path[1]) {
            continue;
        }
        let base = head.text.len() - head.text.trim_start().len();
        let start = base + line.len() - rest.len();
        let mut list = Vec::new();
        for child in &parts[i + 1..] {
            let Some(label) = child.unit.path.get(2) else {
                break;
            };
            let Some(n) = [
                "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth",
                "ninth", "tenth",
            ]
            .iter()
            .position(|s| s.eq_ignore_ascii_case(label)) else {
                if child.text.starts_with(&format!("*{label}*—"))
                    && !matches!(
                        label.as_str(),
                        "Treatment" | "Care" | "Symptoms" | "Diagnosis" | "Prognosis"
                    )
                {
                    list.clear();
                }
                break;
            };
            if n != list.len()
                || !valid(child.unit)
                || child.unit.path.len() != 3
                || !child.unit.path.starts_with(&head.unit.path)
            {
                list.clear();
                break;
            }
            let marker = format!("*{label}*—");
            let Some(body) = child.text.strip_prefix(&marker) else {
                list.clear();
                break;
            };
            let Some((item, _)) = body.split_once('.') else {
                list.clear();
                break;
            };
            if item.trim().is_empty() || item.contains([';', ':', '?', '!']) {
                list.clear();
                break;
            }
            let mut predicate = w
                .source
                .anchor(head.unit, base + "The most frequent ".len()..start - 1)?;
            predicate.extend(w.source.anchor(child.unit, 0..marker.len())?);
            let claim = Claim {
                subject: w.source.anchor(head.unit, start..start + subject.len())?,
                relation: Relation::AttributedCause,
                predicate,
                object: w
                    .source
                    .anchor(child.unit, marker.len()..marker.len() + item.len())?,
                qualifiers: vec![Qualifier {
                    target: Target::Relation,
                    detail: Detail::Degree,
                    evidence: w
                        .source
                        .anchor(head.unit, base + 4..base + "The most frequent".len())?,
                }],
            };
            list.push((child.unit, claim));
        }
        if list.len() < 2 {
            continue;
        }
        for (child, c) in list {
            if head.unit.id == target.id || child.id == target.id {
                out.insert(c.validate(w.source)?, c);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_governing_predicate_keeps_all_causes_not_the_following_comment() -> Result<()> {
        let s = crate::graph::readings::tests::fixture()?;
        s.db.execute_batch("DELETE FROM page; DELETE FROM evidence;")?;
        for (i, (label, text)) in [
            ("", "The most frequent causes of fever are:"),
            ("First", "*First*—One."),
            ("Second", "*Second*—Two. Another assertion."),
            ("Third", "*Third*—Three."),
            ("Care", "*Care*—Rest."),
        ]
        .iter()
        .enumerate()
        {
            let mut path = vec!["Chapter", "Fever"];
            if !label.is_empty() {
                path.push(label)
            }
            let u = json!({"id":i.to_string(),"path":path,"role":"text","scoped":true,"unresolved":[],"pieces":[{"passage":"p","segment":1,"span":{"scan":i+1,"start":0,"end":text.chars().count()}}]});
            s.db.execute("INSERT INTO page VALUES(?,?)", (i + 1, text))?;
            s.db.execute(
                "INSERT INTO evidence VALUES('unit',?,?)",
                (i.to_string(), u.to_string()),
            )?;
        }
        let mut units = s.units()?;
        let all = candidates(&Window::new(&s, &units, 0)?)?;
        assert_eq!(all.len(), 3);
        let one = candidates(&Window::new(&s, &units, 2)?)?;
        let (id, c) = one.first_key_value().unwrap();
        assert_eq!(all[id], *c);
        assert_eq!(c.object[0].quote, "Two");
        assert_eq!(c.qualifiers[0].evidence[0].quote, "most frequent");
        assert_eq!(c.qualifiers[0].detail, Detail::Degree);
        assert!(candidates(&Window::new(&s, &units, 4)?)?.is_empty());
        units.remove(2);
        assert!(candidates(&Window::new(&s, &units, 0)?)?.is_empty());
        Ok(())
    }
}
