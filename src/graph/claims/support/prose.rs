//! Read continuous prose in scalar coordinates. Projection is private to the
//! support check: IDs, review evidence and citations keep physical positions.
use super::*;
use crate::overlay::Unit;

pub(super) struct Prose {
    pub reviewed_text: bool,
    pub first: usize,
    pub last: usize,
    pub text: String,
}

fn open(text: &str) -> bool {
    let line = text.trim_end();
    !line.is_empty() && !line.ends_with(['.', '?', '!', ';', ':', '|'])
}

impl Prose {
    pub fn read(source: &Source, unit: &Unit, index: usize, join: bool) -> Result<Self> {
        let pieces = &unit.pieces;
        let mut view = Self {
            reviewed_text: join && unit.role == "text",
            first: index,
            last: index,
            text: source.quote(pieces[index].span)?,
        };
        if !join || unit.role != "text" {
            return Ok(view);
        }
        while view.first > 0 {
            let previous = pieces[view.first - 1].span;
            if previous.scan == pieces[view.first].span.scan {
                break;
            }
            let mut prefix = source.quote(previous)?;
            if !open(&prefix) {
                break;
            }
            prefix.push(' ');
            prefix.push_str(&view.text);
            view.text = prefix;
            view.first -= 1;
        }
        while let Some(next) = pieces.get(view.last + 1) {
            if next.span.scan == pieces[view.last].span.scan || !open(&view.text) {
                break;
            }
            view.text.push(' ');
            view.text.push_str(&source.quote(next.span)?);
            view.last += 1;
        }
        Ok(view)
    }

    pub fn project(&self, original: &Claim, unit: &Unit) -> Result<Claim> {
        let range = &unit.pieces[self.first..=self.last];
        let origin = range[0].span;
        let mut claim = original.clone();
        for e in claim
            .subject
            .iter_mut()
            .chain(&mut claim.object)
            .chain(&mut claim.predicate)
            .chain(claim.qualifiers.iter_mut().flat_map(|q| &mut q.evidence))
        {
            if e.unit != unit.id {
                continue;
            }
            let mut offset = origin.start;
            for piece in range {
                let span = piece.span;
                if span.scan == e.span.scan && span.start <= e.span.start && e.span.end <= span.end
                {
                    e.span = Slice {
                        scan: origin.scan,
                        start: offset + (e.span.start - span.start),
                        end: offset + (e.span.end - span.start),
                    };
                    break;
                }
                offset += span.end - span.start + 1;
            }
        }
        let join = |physical: &[Evidence], projected: &mut Vec<Evidence>| -> Result<()> {
            if physical.len() < 2 {
                return Ok(());
            }
            for (pair, logical) in physical.windows(2).zip(projected.windows(2)) {
                let a = pair[0].span;
                let b = pair[1].span;
                ensure!(
                    pair.iter().all(|e| e.unit == unit.id)
                        && a.scan != b.scan
                        && range.windows(2).any(|pieces| {
                            let left = pieces[0].span;
                            let right = pieces[1].span;
                            a.scan == left.scan
                                && a.end == left.end
                                && b.scan == right.scan
                                && b.start == right.start
                        })
                        && logical.iter().all(|e| e.span.scan == origin.scan)
                        && logical[0].span.end + 1 == logical[1].span.start,
                    "discontinuous evidence across page boundary"
                );
            }
            let (first, parts) = projected.split_first_mut().unwrap();
            for part in parts {
                first.span.end = part.span.end;
                first.quote.push(' ');
                first.quote.push_str(&part.quote);
            }
            projected.truncate(1);
            Ok(())
        };
        join(&original.predicate, &mut claim.predicate)?;
        for (physical, projected) in [
            (&original.subject, &mut claim.subject),
            (&original.object, &mut claim.object),
        ] {
            if physical.len() > 1
                && physical
                    .windows(2)
                    .zip(projected.windows(2))
                    .all(|(pair, logical)| {
                        pair.iter().all(|e| e.unit == unit.id)
                            && range.windows(2).any(|pieces| {
                                pair[0].span.scan == pieces[0].span.scan
                                    && pair[0].span.end == pieces[0].span.end
                                    && pair[1].span.scan == pieces[1].span.scan
                                    && pair[1].span.start == pieces[1].span.start
                            })
                            && logical[0].span.end + 1 == logical[1].span.start
                    })
            {
                join(physical, projected)?;
            }
        }
        for (source, q) in original.qualifiers.iter().zip(&mut claim.qualifiers) {
            if matches!(q.detail, Detail::Condition) {
                join(&source.evidence, &mut q.evidence)?;
            }
        }
        Ok(claim)
    }
}
