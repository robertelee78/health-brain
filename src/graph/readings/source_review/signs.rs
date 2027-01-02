//! Locate explicit symptom descriptions without inventing a subject from
//! the heading or splitting a qualified list into unqualified graph edges.
use super::*;
use crate::graph::registry::Relation;

#[derive(Serialize)]
pub(super) struct Lead {
    rule: &'static str,
    relation: Relation,
    predicate: Vec<Evidence>,
    description: Vec<Evidence>,
}

pub(super) fn candidates(w: &Window) -> Result<Vec<Lead>> {
    let target = &w.parts["target"];
    let u = target.unit;
    let mut out = Vec::new();
    if !u.scoped || !u.unresolved.is_empty() || !matches!(u.role.as_str(), "text" | "symptoms") {
        return Ok(out);
    }
    let text = &target.text;
    let mut offset = 0;
    for (at, mark) in text.match_indices(['.', '!', '?']) {
        if mark == "."
            && at > 0
            && text.as_bytes()[at - 1].is_ascii_digit()
            && text.as_bytes().get(at + 1).is_some_and(u8::is_ascii_digit)
        {
            continue;
        }
        let sentence = &text[offset..=at];
        offset = at + 1;
        let Some(body) = sentence.strip_suffix('.') else {
            continue;
        };
        let line = body
            .trim_start()
            .trim_start_matches(['*', '—'])
            .trim_start();
        let start = offset - 1 - line.len();
        let mut words = line.split_whitespace();
        let Some(first) = words.next() else { continue };
        let noun = if first.eq_ignore_ascii_case("the") {
            words.next().unwrap_or("")
        } else {
            first
        };
        let noun = if [
            "first",
            "earliest",
            "chief",
            "principal",
            "usual",
            "characteristic",
        ]
        .iter()
        .any(|s| noun.eq_ignore_ascii_case(s))
        {
            words.next().unwrap_or("")
        } else {
            noun
        };
        let Some(verb) = words.next() else { continue };
        if !routing::sign_pair(noun, verb) {
            continue;
        }
        if verb.eq_ignore_ascii_case("complains")
            && !words.next().is_some_and(|s| s.eq_ignore_ascii_case("of"))
        {
            continue;
        }
        let Some(head) = words.next() else { continue };
        let split = head.as_ptr() as usize - line.as_ptr() as usize;
        if !head.starts_with(char::is_alphabetic) {
            continue;
        }
        let predicate = w
            .source
            .anchor(u, start..start + line[..split].trim_end().len())?;
        let description = w.source.anchor(u, start + split..offset - 1)?;
        out.push(Lead {
            rule: "symptom_description:1",
            relation: Relation::Sign,
            predicate,
            description,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qualified_list_spans_scans_without_becoming_an_assertion() -> Result<()> {
        let s = crate::graph::readings::tests::fixture()?;
        s.db.execute_batch("DELETE FROM page; DELETE FROM evidence;")?;
        let mut pieces = vec![];
        for (i, body) in ["*Symptoms.*—The first symptoms are swelling,", "usually mild, and thirst; not always pain. The patient complains of cold. The symptoms are obscure? No symptoms are present. The symptoms are a temperature of 101.5 degrees, with thirst."].into_iter().enumerate() {
            s.db.execute("INSERT INTO page VALUES(?,?)", (i+1,body))?;
            pieces.push(json!({"passage":"p","segment":i+1,"span":{"scan":i+1,"start":0,"end":body.chars().count()}}));
        }
        let unit = json!({"id":"u","path":["Chapter","Condition","Symptoms"],"role":"text","scoped":true,"unresolved":[],"pieces":pieces});
        s.db.execute(
            "INSERT INTO evidence VALUES('unit','u',?)",
            [unit.to_string()],
        )?;
        let units = s.units()?;
        let w = Window::new(&s, &units, 0)?;
        let found = candidates(&w)?;
        assert_eq!(found.len(), 3);
        assert_eq!(
            found[2].description[0].quote,
            "a temperature of 101.5 degrees, with thirst"
        );
        assert_eq!(found[0].predicate[0].quote, "The first symptoms are");
        assert_eq!(found[0].description[0].quote, "swelling,");
        assert_eq!(found[0].description[1].span.scan, 2);
        assert_eq!(
            found[0].description[1].quote,
            "usually mild, and thirst; not always pain"
        );
        assert_eq!(found[1].description[0].quote, "cold");
        let screen = super::super::screen::extract(&s, &["u".into()])?;
        assert_eq!(screen["summary"]["claims"], 0);
        assert_eq!(
            screen["summary"]["uncited_scalars"],
            screen["summary"]["source_scalars"]
        );
        Ok(())
    }
}
