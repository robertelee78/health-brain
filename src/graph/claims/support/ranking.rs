//! Match the qualifier at its own occurrence. A rank cannot supply a rate.
use super::*;

pub(super) struct Prefix {
    pub start: usize,
    pub hedge: Option<(usize, usize, Modality)>,
}

// Byte offsets into ASCII-lowercased prose, converted to source scalars below.
pub(super) fn prefix(before: &str) -> Option<Prefix> {
    let mut words = before.split_whitespace().rev();
    let rank = words.next()?;
    if !matches!(rank, "most" | "least" | "more" | "less") {
        return None;
    }
    let mut prior = words.next();
    if prior == Some("the") {
        prior = words.next();
    }
    let hedge = prior.and_then(|word| {
        let modality = match word {
            "perhaps" => Modality::Uncertain,
            "probably" => Modality::Probable,
            "possibly" => Modality::Possible,
            _ => return None,
        };
        Some((before.rfind(word)?, word.len(), modality))
    });
    Some(Prefix {
        start: before.rfind(rank)?,
        hedge,
    })
}

pub(super) fn check(
    claim: &Claim,
    sentence: Slice,
    text: &str,
    before: &str,
    rank: Slice,
    matched: &mut [bool],
) -> Result<()> {
    let p = &claim.predicate[0];
    let spec = prefix(before).context("missing rank")?;
    let hedge = spec.hedge.map(|(at, len, value)| {
        let start = sentence.start + before[..at].chars().count();
        (
            Slice {
                start,
                end: start + len,
                ..rank
            },
            value,
        )
    });
    let mut degrees = claim
        .qualifiers
        .iter()
        .enumerate()
        .filter(|(_, q)| q.target == Target::Relation && q.detail == Detail::Degree);
    let (index, degree) = degrees.next().context("missing relation rank")?;
    ensure!(
        degrees.next().is_none() && !matched[index],
        "ambiguous rank"
    );
    let spans = &degree.evidence;
    let first = spans
        .iter()
        .position(|e| e.unit == p.unit && e.span.scan == rank.scan && e.span.start == rank.start)
        .context("missing rank occurrence")?;
    let mut end = rank.start;
    let mut last = first;
    while end < rank.end {
        let e = spans.get(last).context("truncated rank")?;
        ensure!(
            e.unit == p.unit
                && e.span.scan == rank.scan
                && e.span.start == end + usize::from(last != first)
                && e.span.end <= rank.end
                && e.span.end > e.span.start,
            "detached rank evidence"
        );
        end = e.span.end;
        last += 1;
    }
    let tail = &text[before.len() + "frequent".len()..];
    let rest = tail.trim_start();
    if rest.starts_with("of ") || rest.starts_with("among ") {
        let set = spans.get(last).context("missing comparison set")?;
        let start = rank.end + tail[..tail.len() - rest.len()].chars().count();
        ensure!(
            set.unit == p.unit
                && set.span.scan == rank.scan
                && set.span.start == start
                && set.span.end <= sentence.end,
            "detached comparison set"
        );
        let mut words = rest.split_whitespace();
        let preposition = words.next().unwrap();
        let first_word = words.next().context("empty comparison set")?;
        let reference = matches!(first_word, "those" | "these" | "their" | "them");
        let minimum = if matches!(first_word, "the" | "those" | "these" | "their") {
            3
        } else {
            2
        };
        let mut count = 0;
        let mut at = start;
        for e in &spans[last..] {
            ensure!(
                e.unit == p.unit
                    && e.span.scan == rank.scan
                    && e.span.start == at
                    && e.span.end <= sentence.end,
                "discontinuous comparison set"
            );
            count += e.quote.split_whitespace().count();
            at = e.span.end + 1;
        }
        ensure!(
            count >= minimum && set.quote.to_ascii_lowercase().starts_with(preposition),
            "incomplete comparison set"
        );
        ensure!(
            reference == (first > 0),
            "comparison antecedent missing or unstated"
        );
    } else {
        ensure!(
            first == 0 && last == spans.len(),
            "unstated comparison scope"
        );
    }
    matched[index] = true;
    let mut cited = false;
    for (i, q) in claim.qualifiers.iter().enumerate() {
        if q.target == Target::Degree {
            let (span, value) = hedge.context("unsupported rank hedge")?;
            ensure!(
                !cited
                    && q.detail == Detail::Modality(value)
                    && matches!(&q.evidence[..], [e] if e.unit == p.unit && e.span == span),
                "wrong rank hedge or occurrence"
            );
            matched[i] = true;
            cited = true;
        } else if matches!(q.detail, Detail::Modality(_) | Detail::Frequency(_)) {
            ensure!(
                !q.evidence.iter().any(|e| e.unit == p.unit
                    && e.span.scan == rank.scan
                    && e.span.end > hedge.map_or(rank.start, |(h, _)| h.start)
                    && e.span.start < rank.end),
                "do not transfer rank or hedge to the assertion"
            );
        }
    }
    ensure!(hedge.is_some() == cited, "missing rank modality");
    Ok(())
}
