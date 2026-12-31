use super::*;

// Semicolons normally close the scope of a qualifier. In a list of
// expressly introduced reasons the comparison is in the governing clause.
pub(super) fn check(
    c: &Claim,
    text: &str,
    piece: Slice,
    clause: Slice,
    p: &Evidence,
) -> Result<bool> {
    let prior: String = text.chars().take(clause.start - piece.start).collect();
    let Some(prior) = prior.strip_suffix(';') else {
        return Ok(false);
    };
    let sentence = prior.rsplit(['.', '?', '!']).next().unwrap_or_default();
    let mut clauses = sentence.split(';');
    let head = clauses.next().unwrap().trim();
    let Some(pair) = head
        .strip_prefix("It is far better to ")
        .or_else(|| head.strip_prefix("It is better to "))
    else {
        return Ok(false);
    };
    let Some((preferred, alternative)) = pair.split_once(" than to ") else {
        return Ok(false);
    };
    let reason = |s: &str| {
        let s = s.trim_start();
        let s = s.strip_prefix("and ").unwrap_or(s);
        let s = match s.split_once(", ") {
            Some((ordinal, rest))
                if matches!(
                    ordinal,
                    "first" | "second" | "third" | "fourth" | "fifth" | "last" | "finally"
                ) =>
            {
                rest
            }
            _ => s,
        };
        s.starts_with("because ")
    };
    let lead: String = text
        .chars()
        .skip(clause.start - piece.start)
        .take(p.span.start - clause.start)
        .collect();
    if !clauses.all(reason) || !reason(&lead) {
        return Ok(false);
    }
    ensure!(
        !alternative.contains(" than to ") && !preferred.is_empty() && !alternative.is_empty(),
        "ambiguous comparison"
    );
    let exact = |evidence: &[Evidence], part: &str| {
        let offset = part.as_ptr() as usize - prior.as_ptr() as usize;
        let start = piece.start + prior[..offset].chars().count();
        matches!(evidence,[e] if e.unit==p.unit && e.span.scan==piece.scan && e.span.start==start && e.quote==part)
    };
    ensure!(
        exact(&c.subject, preferred)
            && c.object.iter().all(|e| e.unit == p.unit
                && e.span.scan == clause.scan
                && e.span.start >= clause.start
                && e.span.end <= clause.end),
        "wrong preferred event or detached result"
    );
    let mut alternatives = c
        .qualifiers
        .iter()
        .filter(|q| q.detail == Detail::Alternative);
    ensure!(
        alternatives
            .next()
            .is_some_and(|q| q.target == Target::Relation && exact(&q.evidence, alternative))
            && alternatives.next().is_none(),
        "missing or detached comparator"
    );
    Ok(true)
}
