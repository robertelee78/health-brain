//! Conservative local constructions. An unsupported reading stays on its review card.
use super::*;
use crate::anchors::Slice;
use anyhow::{Context, bail};
mod comparison;
#[cfg(test)]
mod conditional_tests;
mod conditions;
mod prose;
mod ranking;
use prose::Prose;

fn covers(e: &Evidence, unit: &str, s: Slice) -> bool {
    e.unit == unit && e.span.scan == s.scan && e.span.start <= s.start && e.span.end >= s.end
}

pub(in crate::graph) fn cue(word: &str) -> Option<Detail> {
    use super::{Frequency as F, Modality as M, Polarity as P};
    use Detail::{Characteristic, Exception, Frequency, Modality, Polarity};
    Some(match word {
        "always" | "invariably" => Frequency(F::Always),
        "usual" | "usually" | "ordinarily" | "commonly" | "generally" => Frequency(F::Usual),
        "often" | "frequent" | "frequently" => Frequency(F::Frequent),
        "sometimes" | "occasionally" => Frequency(F::Sometimes),
        "rarely" | "seldom" => Frequency(F::Rare),
        "never" => Frequency(F::Never),
        "absent" | "not" | "lacks" | "without" | "no" => Polarity(P::Negative),
        "characteristic" | "characteristically" => Characteristic,
        "may" | "might" | "possibly" => Modality(M::Possible),
        "probably" => Modality(M::Probable),
        "must" => Modality(M::Required),
        "except" | "unless" | "excepting" => Exception,
        _ => return None,
    })
}

impl Claim {
    // In "If X, the pulse is weak" the predicate belongs inside the
    // observed finding. Require the full antecedent and the full finding,
    // not just isolated matching words. Only the independent source-review
    // path may decide whether this describes a sign rather than an action.
    fn conditional_observation(&self, sentence: Slice, phrase: &str) -> bool {
        let ([subject], [object], [predicate]) =
            (&self.subject[..], &self.object[..], &self.predicate[..])
        else {
            return false;
        };
        let Some((antecedent, findings)) = phrase.trim().split_once(',') else {
            return false;
        };
        let Some((intro, condition)) = antecedent.split_once(char::is_whitespace) else {
            return false;
        };
        if !intro.eq_ignore_ascii_case("if")
            || subject.quote != condition.trim()
            || subject.unit != predicate.unit
            || object.unit != predicate.unit
            || !covers(object, &predicate.unit, predicate.span)
            || predicate.span.start <= object.span.start
            || findings.contains([',', ':'])
        {
            return false;
        }
        let start = sentence.start + phrase.chars().take_while(|c| c.is_whitespace()).count();
        let end = start + antecedent.chars().count();
        let mut conditions = self
            .qualifiers
            .iter()
            .filter(|q| q.detail == Detail::Condition);
        let Some(scope) = conditions.next() else {
            return false;
        };
        let [anchor] = &scope.evidence[..] else {
            return false;
        };
        if conditions.next().is_some()
            || scope.target != Target::Claim
            || anchor.unit != predicate.unit
            || anchor.span
                != (Slice {
                    scan: sentence.scan,
                    start,
                    end,
                })
            || anchor.quote != antecedent
            || subject.span.end != end
            || !covers(anchor, &subject.unit, subject.span)
        {
            return false;
        }
        let mut offset = end + 1;
        const JOIN: &str = " and ";
        // Do not split a compound description ("cold and weak") into
        // independently scoped observations.
        if findings.contains(JOIN)
            && !findings.split(JOIN).all(|part| {
                let mut words = part.split_whitespace();
                words.next().is_some_and(|w| w.eq_ignore_ascii_case("the"))
                    && words.take(3).count() == 3
            })
        {
            return false;
        }
        for clause in findings.split(JOIN) {
            let first = offset + clause.chars().take_while(|c| c.is_whitespace()).count();
            offset += clause.chars().count() + JOIN.len();
            if first == object.span.start && clause.trim() == object.quote {
                let left = predicate.span.start - first;
                let right = predicate.span.end - first;
                let boundary = |i| object.quote.chars().nth(i).is_none_or(char::is_whitespace);
                let mut words = predicate.quote.split_whitespace();
                let Some(verb) = words.next() else {
                    return false;
                };
                return boundary(left - 1)
                    && boundary(right)
                    && matches!(
                        verb.to_ascii_lowercase().as_str(),
                        "is" | "are"
                            | "becomes"
                            | "become"
                            | "appears"
                            | "appear"
                            | "seems"
                            | "seem"
                    )
                    && (right < object.quote.chars().count() || words.next().is_some())
                    && predicate
                        .quote
                        .chars()
                        .all(|c| c.is_alphabetic() || c.is_whitespace());
            }
        }
        false
    }

    pub(in crate::graph) fn clear_scope(lower: &str) -> bool {
        ![
            "n't",
            "n’t",
            "cannot",
            "with the exception of",
            "neither ",
            "nor ",
        ]
        .iter()
        .any(|cue| lower.contains(cue))
    }

    pub(super) fn ordered(spans: &[Evidence]) -> Result<()> {
        ensure!(
            spans.iter().all(|e| !e.quote.trim().is_empty())
                && spans.windows(2).all(|w| {
                    (w[0].span.scan, w[0].span.end) <= (w[1].span.scan, w[1].span.start)
                }),
            "empty, repeated or unordered role evidence"
        );
        Ok(())
    }

    pub(in crate::graph) fn check_support(&self, source: &Source) -> Result<()> {
        self.check_construction(source, false, &BTreeMap::new())
    }

    pub(in crate::graph) fn check_source_review(&self, source: &Source) -> Result<()> {
        self.check_construction(source, true, &BTreeMap::new())
    }

    pub(in crate::graph) fn check_source_group(
        &self,
        source: &Source,
        group: &BTreeMap<String, Claim>,
    ) -> Result<()> {
        self.check_construction(source, true, group)
    }

    fn check_construction(
        &self,
        source: &Source,
        prospective: bool,
        group: &BTreeMap<String, Claim>,
    ) -> Result<()> {
        let p = self.predicate.first().context("missing predicate")?;
        let unit = source.unit(&p.unit)?;
        let continued_sign = unit.pieces.len() > 1 && self.relation == Relation::Sign;
        ensure!(
            unit.scoped && unit.unresolved.is_empty(),
            "unresolved governing scope"
        );
        let index = unit
            .pieces
            .iter()
            .position(|s| {
                s.span.scan == p.span.scan
                    && s.span.start <= p.span.start
                    && s.span.end >= p.span.end
            })
            .context("missing governing piece")?;
        let piece = &unit.pieces[index];
        let project_prose = prospective
            && (!continued_sign
                || self
                    .qualifiers
                    .iter()
                    .any(|q| q.detail == Detail::Condition && q.evidence.len() > 1));
        // Do not diagnose a broken local clause when the assertion itself
        // crosses the break. Otherwise report role and cue errors first.
        if continued_sign
            && !project_prose
            && (self.predicate.len() != 1
                || self
                    .subject
                    .iter()
                    .chain(&self.object)
                    .chain(self.qualifiers.iter().flat_map(|q| &q.evidence))
                    .any(|e| {
                        e.unit != p.unit
                            || e.span.scan != p.span.scan
                            || e.span.start < piece.span.start
                            || e.span.end > piece.span.end
                    }))
        {
            return crate::graph::shadow::check_continuation(source, &unit, self);
        }
        let view = Prose::read(source, &unit, index, project_prose)?;
        if view.first != view.last {
            let projected = group
                .iter()
                .filter(|(_, claim)| {
                    claim.predicate.iter().all(|e| {
                        e.unit == unit.id
                            && unit.pieces[view.first..=view.last].iter().any(|piece| {
                                piece.span.scan == e.span.scan
                                    && piece.span.start <= e.span.start
                                    && e.span.end <= piece.span.end
                            })
                    })
                })
                .map(|(id, claim)| Ok((id.clone(), view.project(claim, &unit)?)))
                .collect::<Result<BTreeMap<_, _>>>()?;
            return view.project(self, &unit)?.check_local(
                source,
                &unit,
                &view,
                prospective,
                &projected,
            );
        }
        self.check_local(source, &unit, &view, prospective, group)
    }

    fn check_local(
        &self,
        source: &Source,
        unit: &crate::overlay::Unit,
        view: &Prose,
        prospective: bool,
        group: &BTreeMap<String, Claim>,
    ) -> Result<()> {
        let index = view.first;
        let piece = &unit.pieces[index];
        let continued_sign = unit.pieces.len() > 1 && self.relation == Relation::Sign;
        let p = &self.predicate[0];
        ensure!(
            self.predicate.len() == 1,
            "compound predicate requires scope review"
        );
        let text = &view.text;
        let before = p.span.start - piece.span.start;
        let after = p.span.end - piece.span.start;
        let left = text
            .chars()
            .take(before)
            .enumerate()
            .filter(|(_, c)| matches!(c, '.' | '!' | '?' | ';'))
            .map(|(i, _)| i + 1)
            .last()
            .unwrap_or(0);
        let right = after
            + text
                .chars()
                .skip(after)
                .take_while(|c| !matches!(c, '.' | '!' | '?' | ';'))
                .count();
        let sentence = Slice {
            scan: p.span.scan,
            start: piece.span.start + left,
            end: piece.span.start + right,
        };
        let local = |e: &Evidence| {
            e.unit == p.unit
                && e.span.scan == sentence.scan
                && sentence.start <= e.span.start
                && e.span.end <= sentence.end
        };
        let inherited = self
            .qualifiers
            .iter()
            .find(|q| q.detail == Detail::InheritedScope);
        for e in self.subject.iter().chain(&self.object) {
            if e.unit != p.unit || e.span.scan != p.span.scan {
                ensure!(
                    inherited
                        .is_some_and(|q| q.evidence.iter().any(|a| covers(a, &e.unit, e.span))),
                    "crossing a unit or page needs cited inherited scope"
                );
            }
        }
        let phrase: String = text.chars().skip(left).take(right - left).collect();
        let lower = phrase.to_ascii_lowercase();
        if self.relation.care_target() || self.relation == Relation::Ingredient {
            conditions::check(self, source, unit, view, sentence, &lower)?;
        }
        ensure!(
            Self::clear_scope(&lower),
            "unresolved negation or exception requires scope review"
        );
        let predicate = p.quote.to_ascii_lowercase();
        let words: Vec<_> = predicate
            .split(|c: char| !c.is_alphabetic())
            .filter(|w| !w.is_empty())
            .collect();
        ensure!(
            !words.is_empty() && !predicate.contains([';', '!', '?', '.']),
            "ambiguous predicate"
        );
        ensure!(
            !self
                .subject
                .iter()
                .any(|a| self.object.iter().any(|b| a.span.scan == b.span.scan
                    && a.span.start < b.span.end
                    && b.span.start < a.span.end)),
            "overlapping roles"
        );
        // In a treatment section the condition can be stated before several
        // separate recommendations. Require both its earlier occurrence and
        // a local treatment predicate; the heading alone supplies neither.
        let inherited_treatment = prospective
            && self.relation == Relation::TreatsCondition
            && unit.role == "text"
            && unit
                .path
                .last()
                .is_some_and(|name| name.eq_ignore_ascii_case("treatment"))
            && inherited.is_some_and(|q| q.target == Target::Object && q.evidence == self.object)
            && self
                .object
                .iter()
                .all(|e| (e.span.scan, e.span.end) <= (sentence.scan, sentence.start))
            && self.object.iter().any(|e| {
                unit.path
                    .iter()
                    .skip(1)
                    .any(|name| name.eq_ignore_ascii_case(&e.quote))
            })
            && self.subject.iter().all(local)
            && ((self.subject.iter().all(|e| e.span.start >= p.span.end)
                && (matches!(words.last(), Some(&"give" | &"administer" | &"apply"))
                    || (words.contains(&"medicines")
                        && words.contains(&"useful")
                        && words.ends_with(&["are"]))))
                || (self.subject.iter().all(|e| e.span.end <= p.span.start)
                    && (words.ends_with(&["be", "administered"])
                        || words.ends_with(&["be", "given"]))));
        if !inherited_treatment
            && matches!(
                self.relation,
                Relation::TreatsCondition | Relation::RelievesSymptom
            )
        {
            ensure!(
                unit.role == "text"
                    && ((prospective
                        && self.relation == Relation::TreatsCondition
                        && ((words.ends_with(&["in", "the", "treatment", "of"])
                            && (words.contains(&"employed") || words.contains(&"remedy")))
                            || matches!(
                                words.as_slice(),
                                ["is" | "are", "employed" | "valuable", "in"]
                                    | [
                                        "is" | "are",
                                        "also" | "often" | "sometimes",
                                        "employed" | "valuable",
                                        "in"
                                    ]
                            )))
                        || (prospective
                            && self.relation == Relation::RelievesSymptom
                            && (matches!(
                                words.as_slice(),
                                ["will", "diminish"] | ["diminishes"]
                            ) || words.ends_with(&["to", "quiet"])
                                || words.ends_with(&["to", "loosen"])
                                || words.ends_with(&["for", "the", "relief", "of"])))
                        || (prospective
                            && words.contains(&"in")
                            && words.iter().any(|w| matches!(*w, "employed" | "valuable")))
                        || (prospective
                            && self.relation == Relation::RelievesSymptom
                            && words.as_slice() == ["relieving"]
                            && lower.trim_start().starts_with("in relieving "))
                        || words.iter().any(|w| matches!(
                            *w,
                            "treats"
                                | "treat"
                                | "treated"
                                | "relieve"
                                | "relieves"
                                | "relieved"
                                | "quiets"
                                | "applicable"
                                | "use"
                                | "used"
                                | "give"
                                | "given"
                                | "apply"
                                | "recommended"
                                | "cures"
                                | "administer"
                        ))),
                "a heading alone cannot establish treatment or relief"
            );
            let passive = words.ends_with(&["by"])
                && words.iter().any(|w| matches!(*w, "treated" | "relieved"));
            let introductory = prospective
                && self.relation == Relation::RelievesSymptom
                && words.as_slice() == ["relieving"]
                && lower.trim_start().starts_with("in relieving ");
            if introductory {
                let comma = lower.find(',').context("missing purpose clause boundary")?;
                let boundary = sentence.start + lower[..comma].chars().count();
                ensure!(
                    self.object
                        .iter()
                        .all(|e| local(e) && e.span.start >= p.span.end && e.span.end <= boundary)
                        && self
                            .subject
                            .iter()
                            .all(|e| local(e) && e.span.start > boundary
                                || inherited.is_some_and(|q| q
                                    .evidence
                                    .iter()
                                    .any(|x| covers(x, &e.unit, e.span)))),
                    "reversed or ambiguous introductory care roles"
                );
                let remedy = self
                    .subject
                    .iter()
                    .find(|e| local(e) && e.span.start > boundary)
                    .context("missing remedy in the value assertion")?;
                ensure!(
                    self.qualifiers.iter().any(|q| {
                        let [value] = q.evidence.as_slice() else {
                            return false;
                        };
                        if q.target != Target::Relation
                            || q.detail != Detail::Degree
                            || !local(value)
                            || value.span.start < remedy.span.end
                        {
                            return false;
                        }
                        let bridge: String = lower
                            .chars()
                            .skip(remedy.span.end - sentence.start)
                            .take(value.span.start - remedy.span.end)
                            .collect();
                        let suffix: String = lower
                            .chars()
                            .skip(value.span.end - sentence.start)
                            .collect();
                        let wording = value.quote.to_ascii_lowercase();
                        let mut tokens = wording
                            .split(|c: char| !c.is_alphabetic())
                            .filter(|w| !w.is_empty());
                        matches!(bridge.trim(), "is" | "are")
                            && tokens.clone().any(|w| matches!(w, "valuable" | "useful"))
                            && !tokens
                                .any(|w| matches!(w, "not" | "no" | "little" | "useless" | "fails"))
                            && suffix.trim_matches(|c: char| !c.is_alphabetic()).is_empty()
                    }),
                    "introductory purpose requires a cited affirmative value assertion"
                );
            } else {
                let (first, second) = if passive {
                    (&self.object, &self.subject)
                } else {
                    (&self.subject, &self.object)
                };
                ensure!(
                    first
                        .iter()
                        .all(|e| (local(e) && e.span.end <= p.span.start)
                            || inherited.is_some_and(|q| q
                                .evidence
                                .iter()
                                .any(|x| covers(x, &e.unit, e.span))))
                        && second
                            .iter()
                            .all(|e| local(e) && e.span.start >= p.span.end),
                    "reversed or ambiguous care roles"
                );
            }
        }
        if words.windows(2).any(|w| {
            matches!(
                w,
                ["caused", "by"] | ["result", "in"] | ["results", "in"] | ["due", "to"]
            )
        }) {
            let effect_first = words.contains(&"by") || words.contains(&"due");
            let outcome = self.relation == Relation::Outcome;
            ensure!(
                outcome || self.relation == Relation::AttributedCause,
                "incompatible causal predicate"
            );
            let (left, right) = if outcome == effect_first {
                (&self.object, &self.subject)
            } else {
                (&self.subject, &self.object)
            };
            ensure!(
                left.iter().all(|e| local(e) && e.span.end <= p.span.start)
                    && right.iter().all(|e| local(e) && e.span.start >= p.span.end),
                "reversed causal roles"
            );
        }
        if self.relation == Relation::Sign {
            let inverse = words
                .windows(2)
                .any(|w| matches!(w, ["symptom" | "sign" | "manifestation", "of"]))
                || words.contains(&"absent") && words.contains(&"in");
            let forward = words.windows(2).any(|w| {
                matches!(
                    w,
                    ["present" | "presents", "with"] | ["characterized", "by"]
                )
            }) || words
                .iter()
                .any(|w| matches!(*w, "shows" | "exhibits" | "lacks" | "causes" | "has"))
                || prospective
                    && !inverse
                    && (words.ends_with(&["developed", "with"])
                        || words.ends_with(&["accompanied", "by"])
                        || words.ends_with(&["indicated", "by"])
                        || words.as_slice() == ["without"]
                        || inherited.is_some()
                            && (words.iter().any(|w| {
                                matches!(
                                    *w,
                                    "feel"
                                        | "feels"
                                        | "felt"
                                        | "experience"
                                        | "experiences"
                                        | "have"
                                )
                            }) || matches!(
                                words.first(),
                                Some(&"is" | &"are" | &"was" | &"were")
                            ) && self.qualifiers.iter().any(|q| {
                                q.detail == Detail::Degree
                                    && q.target == Target::Object
                                    && q.evidence.iter().all(|e| covers(p, &e.unit, e.span))
                            })));
            // “A characteristic sign of Y is X” has both roles after the connector.
            if inverse
                && self
                    .subject
                    .iter()
                    .chain(&self.object)
                    .all(|e| local(e) && e.span.start >= p.span.end)
            {
                let a = self.subject.last().unwrap();
                let b = &self.object[0];
                ensure!(!forward && a.span.end < b.span.start, "reversed sign roles");
                let bridge = source.quote(Slice {
                    scan: p.span.scan,
                    start: a.span.end,
                    end: b.span.start,
                })?;
                ensure!(
                    matches!(
                        bridge.trim_matches(|c: char| !c.is_alphabetic()),
                        "is" | "are" | "was" | "were"
                    ),
                    "missing sign copula"
                );
            } else if prospective && !inverse && self.conditional_observation(sentence, &phrase) {
                ensure!(
                    text.chars().nth(right) != Some(';')
                        && (left == 0 || text.chars().nth(left - 1) != Some(';')),
                    "conditional sign requires review of the adjoining clause"
                );
                // The antecedent supplies the direction. Cue and continuation
                // checks below still apply to the entire sentence.
            } else if inverse || forward {
                ensure!(inverse != forward, "ambiguous sign direction");
                let (a, b) = if inverse {
                    (&self.object, &self.subject)
                } else {
                    (&self.subject, &self.object)
                };
                ensure!(
                    a.iter()
                        .all(|e| (e.span.scan, e.span.end) <= (p.span.scan, p.span.start))
                        && b.iter()
                            .all(|e| (e.span.scan, e.span.start) >= (p.span.scan, p.span.end)
                                && local(e)),
                    "reversed sign roles or misplaced predicate"
                );
                ensure!(
                    a.iter().all(|e| local(e)
                        || inherited.is_some_and(|q| q
                            .evidence
                            .iter()
                            .any(|x| covers(x, &e.unit, e.span)))),
                    "sign needs local or inherited governing evidence"
                );
            } else {
                bail!("unrecognized sign construction needs review");
            }
        }
        // A matching token elsewhere in the article is not the governing occurrence.
        let boundaries: Vec<_> = [", except", ", whatever ", ", and ", " but ", " whereas "]
            .into_iter()
            .chain(
                [", in just the same way ", ", just as "]
                    .into_iter()
                    .filter(|_| prospective && self.relation != Relation::Resembles),
            )
            .flat_map(|pattern| {
                lower
                    .match_indices(pattern)
                    .map(|(idx, _)| sentence.start + lower[..idx].chars().count())
            })
            .collect();
        let governed = |span: Slice| {
            let from = span.end.min(p.span.end);
            let to = span.start.max(p.span.start);
            !phrase
                .chars()
                .skip(from - sentence.start)
                .take(to.saturating_sub(from))
                .collect::<String>()
                .split(|c: char| !c.is_alphabetic())
                .any(|w| matches!(w, "but" | "whereas" | "and" | "or"))
        };
        // A sentence-initial quantifier over cases, not the intensity of
        // a finding. Keep the full phrase as one occurrence. Historic reader
        // receipts use the earlier token-only grammar.
        let leading = lower.trim_start();
        let (prefix, rate) = if leading.starts_with("in many cases") {
            ("in many cases", Frequency::Frequent)
        } else {
            ("in most cases", Frequency::Usual)
        };
        let frequency = if prospective
            && leading
                .strip_prefix(prefix)
                .is_some_and(|tail| tail.starts_with([',', ' ', '\n', '\t']))
        {
            let start = sentence.start + lower[..lower.len() - leading.len()].chars().count();
            (start + prefix.len() <= p.span.start).then_some(start)
        } else {
            None
        };
        let mut at = sentence.start;
        let mut byte = 0;
        let mut matched = vec![false; self.qualifiers.len()];
        for part in phrase.split_inclusive(|c: char| !c.is_alphabetic()) {
            let preceding = &lower[..byte];
            byte += part.len();
            let token = part.trim_end_matches(|c: char| !c.is_alphabetic());
            let span = Slice {
                scan: sentence.scan,
                start: at,
                end: at + token.chars().count(),
            };
            at += part.chars().count();
            // Process a hedge and its comparison together at the rank.
            if (token.eq_ignore_ascii_case("probably") || token.eq_ignore_ascii_case("possibly"))
                && let Some((before, after)) = lower[preceding.len()..].split_once("frequent")
                && !after.starts_with(char::is_alphabetic)
                && ranking::prefix(before)
                    .is_some_and(|r| r.hedge.is_some_and(|(at, _, _)| at == 0))
            {
                continue;
            }
            let (span, detail) = if frequency == Some(span.start) {
                (
                    Slice {
                        end: span.start + prefix.len(),
                        ..span
                    },
                    Detail::Frequency(rate),
                )
            } else if token.eq_ignore_ascii_case("frequent")
                && let Some(rank) = ranking::prefix(preceding)
            {
                (
                    Slice {
                        start: sentence.start + preceding[..rank.start].chars().count(),
                        ..span
                    },
                    Detail::Degree,
                )
            } else if prospective
                && token.eq_ignore_ascii_case("can")
                && lower[byte..].split_whitespace().next() == Some("be")
                && covers(p, &p.unit, span)
                && matches!(
                    self.relation,
                    Relation::Formulation
                        | Relation::Ingredient
                        | Relation::PreparationStep
                        | Relation::Administration
                        | Relation::Examines
                )
            {
                (span, Detail::Modality(Modality::Possible))
            } else if let Some(detail) = cue(&token.to_ascii_lowercase()) {
                (span, detail)
            } else {
                continue;
            };
            // Choosing a step is optional; its stated consequence need not be.
            // Require the complete step in the benefit's subject and a checked
            // companion that owns this exact auxiliary.
            let step = self.subject.iter().find(|step| {
                local(step) && step.span.end <= p.span.start && covers(step, &p.unit, span)
            });
            let relative_step = matches!(detail, Detail::Modality(_))
                && span.end <= p.span.start
                && lower[byte..].find(", which").is_some_and(|offset| {
                    lower[..byte + offset].chars().count() < p.span.start - sentence.start
                });
            if prospective
                && self.relation == Relation::ExpectedBenefit
                && matches!(detail, Detail::Modality(_))
                && span.end <= p.span.start
                && (step.is_some() || relative_step)
            {
                ensure!(
                    !self
                        .qualifiers
                        .iter()
                        .any(|q| q.evidence.iter().any(|e| covers(e, &p.unit, span))),
                    "step modality cannot qualify its stated consequence"
                );
                let step = step.context("benefit requires the complete governing step")?;
                ensure!(
                    group.values().any(|preparation| {
                        preparation.relation == Relation::PreparationStep
                            && preparation
                                .predicate
                                .iter()
                                .any(|verb| covers(verb, &p.unit, span))
                            && preparation
                                .predicate
                                .iter()
                                .chain(&preparation.object)
                                .all(|e| covers(step, &e.unit, e.span))
                            && preparation.qualifiers.iter().any(|q| {
                                q.detail == detail
                                    && q.target == Target::Relation
                                    && matches!(&q.evidence[..], [e] if local(e) && e.span == span)
                            })
                    }),
                    "step modality requires a separately checked preparation"
                );
                continue;
            }
            // In "a paste made of X is sometimes used for Y", the frequency
            // belongs to use, not composition. Require a second checked claim
            // covering the whole formulation and that exact use occurrence.
            let use_predicate = lower[byte..]
                .split(|c: char| !c.is_alphabetic())
                .find(|word| {
                    matches!(
                        *word,
                        "used"
                            | "employed"
                            | "given"
                            | "applied"
                            | "made"
                            | "prepared"
                            | "mixed"
                            | "boiled"
                    )
                });
            if prospective
                && matches!(self.relation, Relation::Ingredient | Relation::Formulation)
                && matches!(detail, Detail::Frequency(_) | Detail::Modality(_))
                && !covers(p, &p.unit, span)
                && (matches!(
                    use_predicate,
                    Some("used" | "employed" | "given" | "applied")
                ) || p.span.end <= span.start && matches!(detail, Detail::Frequency(_)))
            {
                ensure!(
                    !self
                        .qualifiers
                        .iter()
                        .any(|q| q.evidence.iter().any(|e| covers(e, &p.unit, span))),
                    "use frequency cannot modify composition"
                );
                ensure!(
                    group.values().any(|usage| {
                        let [verb] = usage.predicate.as_slice() else {
                            return false;
                        };
                        matches!(
                            usage.relation,
                            Relation::ExpectedBenefit
                                | Relation::TreatsCondition
                                | Relation::RelievesSymptom
                                | Relation::Administration
                        ) && local(verb)
                            && covers(verb, &p.unit, span)
                            && usage.subject.iter().any(|form| {
                                local(form)
                                    && self
                                        .subject
                                        .iter()
                                        .chain(
                                            self.object
                                                .iter()
                                                .filter(|_| self.relation == Relation::Formulation),
                                        )
                                        .any(|e| {
                                            local(e)
                                                && (covers(form, &e.unit, e.span)
                                                    || covers(e, &form.unit, form.span))
                                        })
                            })
                            && usage.qualifiers.iter().any(|q| {
                                q.detail == detail
                                    && q.target == Target::Relation
                                    && matches!(&q.evidence[..], [e] if local(e) && e.span == span)
                            })
                    }),
                    "use frequency requires a separately checked usage"
                );
                continue;
            }
            // A care aim can quote the qualified outcome it seeks to avoid.
            // Keep that rate on the separately validated outcome only. The
            // same words elsewhere or a bare degree cannot discharge the cue.
            if matches!(detail, Detail::Frequency(_))
                && self.relation.care_target()
                && span.end <= p.span.start
                && let Some(object) = group.values().find_map(|result| {
                    let ([object], [predicate]) = (&result.object[..], &result.predicate[..])
                    else {
                        return None;
                    };
                    (result.relation == Relation::Outcome
                        && result.subject == self.subject
                        && local(object)
                        && local(predicate)
                        && object.span.start >= span.end
                        && predicate.span.start >= object.span.start
                        && predicate.span.start < object.span.end
                        && predicate.span.end <= p.span.start
                        && result.qualifiers.iter().any(|rate| {
                            rate.detail == detail
                                && rate.target == Target::Relation
                                && matches!(&rate.evidence[..], [e] if local(e) && e.span == span)
                        }))
                    .then_some(object)
                })
            {
                ensure!(
                    self.qualifiers.iter().any(|q| {
                        let [scope] = &q.evidence[..] else {
                            return false;
                        };
                        q.detail == Detail::Degree
                            && q.target == Target::Relation
                            && local(scope)
                            && scope.span.end <= p.span.start
                            && covers(scope, &p.unit, span)
                            && covers(scope, &object.unit, object.span)
                    }),
                    "preserve the qualified outcome within the care aim, not as care frequency"
                );
                continue;
            }
            // An exact frequency citation cannot also license a second
            // interpretation, even under another target or a wider quote.
            if matches!(detail, Detail::Frequency(_)) {
                for q in &self.qualifiers {
                    if matches!(
                        q.detail,
                        Detail::Degree | Detail::Modality(_) | Detail::Polarity(_)
                    ) {
                        ensure!(
                            !q.evidence.iter().any(|e| {
                                e.unit == p.unit
                                    && e.span.scan == span.scan
                                    && e.span.start < span.end
                                    && span.start < e.span.end
                            }),
                            "cite frequency separately from degree, modality and polarity"
                        );
                    }
                }
            }
            let sentence_rate = prospective
                && matches!(self.relation, Relation::Sign | Relation::Progression)
                && frequency == Some(span.start)
                && inherited.is_some()
                && !lower.contains(" but ")
                && !lower.contains(" whereas ")
                && !lower.contains(" or ");
            if detail != Detail::Exception && !sentence_rate {
                let endpoints = if words.ends_with(&["by"])
                    && words
                        .iter()
                        .any(|w| matches!(*w, "treated" | "relieved" | "caused"))
                {
                    &self.subject
                } else {
                    &self.object
                };
                if boundaries.iter().any(|&cut| {
                    endpoints
                        .iter()
                        .any(|e| local(e) && (e.span.start < cut) != (span.start < cut))
                }) {
                    continue;
                }
                ensure!(
                    !boundaries
                        .iter()
                        .any(|&cut| (span.start < cut) != (p.span.start < cut))
                        || covers(p, &p.unit, span),
                    "shared predicate must cite the target's governing qualifier"
                );
            }
            // A new auxiliary or negative preposition can open a second
            // assertion. Do not transfer it back onto a completed first one.
            // An explicit sentence-wide case frequency still governs both.
            let coordinated =
                prospective && matches!(self.relation, Relation::Sign | Relation::Progression);
            if coordinated
                && span.start > p.span.end
                && matches!(
                    detail,
                    Detail::Modality(_) | Detail::Polarity(Polarity::Negative)
                )
                && self
                    .object
                    .iter()
                    .all(|e| local(e) && e.span.end <= span.start)
                && preceding.ends_with(" and ")
                && matches!(token, "may" | "might" | "must" | "without")
            {
                continue;
            }
            let shared = coordinated
                && frequency == Some(span.start)
                && !lower.contains(" but ")
                && !lower.contains(" whereas ")
                && !lower.contains(" or ")
                && inherited.is_some();
            let within_subject = prospective
                && self.relation == Relation::Resembles
                && matches!(detail, Detail::Modality(_))
                && self
                    .subject
                    .iter()
                    .any(|e| local(e) && covers(e, &p.unit, span));
            ensure!(
                detail == Detail::Exception || shared || within_subject || governed(span),
                "ambiguous qualifier attachment needs review"
            );
            if detail == Detail::Degree {
                ranking::check(self, sentence, &lower, preceding, span, &mut matched)?;
                continue;
            }
            let mut hit = false;
            for (idx, q) in self.qualifiers.iter().enumerate() {
                if q.detail != detail
                    || !q
                        .evidence
                        .iter()
                        .any(|e| local(e) && covers(e, &p.unit, span))
                {
                    continue;
                }
                if matches!(detail, Detail::Frequency(_)) {
                    ensure!(
                        !hit && matches!(&q.evidence[..], [e] if e.span == span),
                        "frequency needs one distinct cue"
                    );
                }
                match detail {
                    Detail::Characteristic => ensure!(
                        self.relation == Relation::Sign
                            && matches!(
                                q.target,
                                Target::Object | Target::Relation | Target::Claim
                            ),
                        "characteristic must describe the sign"
                    ),
                    Detail::Frequency(_) | Detail::Modality(_) => ensure!(
                        matches!(q.target, Target::Claim | Target::Relation)
                            || within_subject && q.target == Target::Subject,
                        "cue must govern the asserted link"
                    ),
                    Detail::Polarity(_) => ensure!(
                        matches!(q.target, Target::Claim | Target::Relation)
                            || (self.relation == Relation::Sign && q.target == Target::Object),
                        "wrong polarity target"
                    ),
                    _ => (),
                }
                ensure!(!matched[idx], "ambiguous repeated cue");
                matched[idx] = true;
                hit = true;
            }
            ensure!(
                hit,
                "missing or misplaced {detail:?} cue at {}:{}",
                span.scan,
                span.start
            );
        }
        let comparison = prospective
            && self.relation == Relation::ExpectedBenefit
            && comparison::check(self, text, piece.span, sentence, p)?;
        for (q, hit) in self.qualifiers.iter().zip(matched) {
            if q.target == Target::Degree || (hit && q.detail == Detail::Degree) {
                ensure!(hit, "modality lacks its stated rank");
                continue;
            }
            match q.detail {
                Detail::Characteristic
                | Detail::Frequency(_)
                | Detail::Polarity(Polarity::Negative)
                | Detail::Exception
                | Detail::Modality(Modality::Possible | Modality::Probable | Modality::Required) => {
                    ensure!(hit, "unsupported {:?} for this predicate", q.detail)
                }
                Detail::InheritedScope => ensure!(
                    q.evidence
                        .iter()
                        .all(|e| (e.span.scan, e.span.end) <= (p.span.scan, p.span.start))
                        && q.evidence.iter().any(|e| self
                            .subject
                            .iter()
                            .chain(&self.object)
                            .any(|a| covers(e, &a.unit, a.span))),
                    "inherited scope must cite the governing role"
                ),
                Detail::Alternative if comparison => (),
                Detail::AppliesTo(_) => (),
                _ => ensure!(
                    q.evidence.iter().all(local),
                    "qualifier outside governing sentence"
                ),
            }
        }
        if continued_sign {
            // The shadow parser has to account for every sibling unaided.
            // Independent review instead checks a disposition for each piece.
            // A complete, locally re-stated assertion need not make unrelated
            // siblings parse as signs of the same article title.
            let closed_left = left > 0
                || index == 0
                || source
                    .quote(unit.pieces[index - 1].span)?
                    .trim_end()
                    .ends_with(['.', '!', '?']);
            let closed_right = text.chars().nth(right) == Some('.');
            let self_contained = prospective
                && closed_left
                && closed_right
                && self.object.iter().all(local)
                && self.subject.iter().all(|e| {
                    local(e)
                        || (e.unit == p.unit
                            && e.span.scan == piece.span.scan
                            && e.span.start >= piece.span.start
                            && e.span.end <= sentence.start
                            && inherited.is_some_and(|q| {
                                q.evidence
                                    .iter()
                                    .any(|proof| covers(proof, &e.unit, e.span))
                            }))
                })
                && {
                    let suffix: String = text.chars().skip(right + 1).collect();
                    let next = if suffix.trim().is_empty() {
                        unit.pieces
                            .get(view.last + 1)
                            .map(|piece| source.quote(piece.span))
                            .transpose()?
                            .unwrap_or_default()
                    } else {
                        suffix
                    };
                    let next = next.trim_start().to_ascii_lowercase();
                    // Standalone modifiers are not independent assertions.
                    next.is_empty()
                        || next.split(['.', '!', '?']).next().is_some_and(|first| {
                            Self::clear_scope(first)
                                && first.split_whitespace().count() > 1
                                && !first
                                    .split(|c: char| !c.is_alphabetic())
                                    .next()
                                    .is_some_and(|word| {
                                        cue(word).is_some()
                                            || matches!(word, "only" | "if" | "when" | "but")
                                    })
                        })
                };
            if !self_contained {
                crate::graph::shadow::check_continuation(source, unit, self)?;
            }
        }
        Ok(())
    }
}
