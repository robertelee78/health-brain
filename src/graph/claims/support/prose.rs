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
        if claim.predicate.len() > 1 {
            for (physical, projected) in original
                .predicate
                .windows(2)
                .zip(claim.predicate.windows(2))
            {
                ensure!(
                    physical[0].span.scan != physical[1].span.scan
                        && projected[0].span.scan == origin.scan
                        && projected[1].span.scan == origin.scan
                        && projected[0].span.end + 1 == projected[1].span.start,
                    "discontinuous predicate across page boundary"
                );
            }
            let (first, parts) = claim.predicate.split_first_mut().unwrap();
            for part in parts {
                first.span.end = part.span.end;
                first.quote.push(' ');
                first.quote.push_str(&part.quote);
            }
            claim.predicate.truncate(1);
        }
        Ok(claim)
    }
}
