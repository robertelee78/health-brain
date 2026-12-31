use super::*;
mod desk;

impl Comparison {
    fn inspect_partial(&self, selector: &str, w: &Window) -> Result<Value> {
        let (family, index) = selector.split_once(':').context("expected FAMILY:INDEX")?;
        let reader = MODELS
            .iter()
            .position(|m| m.2 == family)
            .context("unknown reader family")?;
        let row = self.readings[reader].inspect(index.parse()?)?;
        let mut spans = vec![];
        cards::collect(&row["claim"], &mut spans)?;
        spans.sort_by_key(|e| (e.span.scan, e.span.start, e.span.end));
        spans.dedup();
        Ok(json!({
            "status":"incomplete", "unit":self.unit, "revision":self.revision,
            "family":family, "receipt":self.inputs[reader], "candidate":row,
            "instruction":"Inspection only. Check the author's words and governing restrictions. Unresolved omissions block publication.",
            "highlights":cards::highlights(w.source,&spans)?, "context":w.context()
        }))
    }

    fn display(&self, id: &str, w: &Window) -> Result<Value> {
        let card = &self.cards[id];
        let pair = self.disputed.get(id);
        let mut spans = vec![];
        cards::collect(&json!([pair, card.reasons, card.proposal]), &mut spans)?;
        if spans.is_empty() {
            spans = w.source.evidence(&self.unit)?;
        }
        spans.sort_by_key(|e| (e.span.scan, e.span.start, e.span.end));
        spans.dedup();
        let alternatives: BTreeMap<_, _> = self
            .disputed
            .iter()
            .filter(|(other, _)| {
                if id == other.as_str() || !id.starts_with("claim:") {
                    return false;
                }
                let (Some(a), Some(b)) = (self.candidate(id), self.candidate(other)) else {
                    return false;
                };
                a["relation"] == b["relation"]
                    && (a["subject"] == b["subject"]
                        || a["predicate"] == b["predicate"]
                        || a["object"] == b["object"])
            })
            .collect();
        let selectable = card.selectable()
            && pair.is_some()
            && self.candidate(id).is_some_and(|v| {
                v["members"].as_array().is_none_or(|members| {
                    members.iter().all(|m| {
                        m.as_str().is_some_and(|k| {
                            self.verified.contains_key(k) || self.human_adjudicated.contains_key(k)
                        })
                    })
                })
            });
        let mut choices = BTreeMap::new();
        for &(action, consequence) in cards::CONSEQUENCES {
            if !card.blocked()
                && (action != "select" || selectable)
                && (action != "correct" || self.blind.is_none())
            {
                choices.insert(action, consequence);
            }
        }
        Ok(
            json!({"unit":self.unit,"card":id,"proof":card.proof,"status":if card.blocked(){"vocabulary_blocked"}else if card.proposal.is_some(){"blind_mismatch"}else{"pending_review"},
            "instruction":"Judge the cited historical source, not modern medicine. Each related reading receives its own decision.",
            "reasons":card.reasons,"readings":self.readings,"candidate":pair,"proposal":card.proposal,"related":alternatives,"choices":choices,
            "highlights":cards::highlights(w.source,&spans)?,"context":w.context(),"addition_proof":self.addition_proof}),
        )
    }

    fn record(&mut self, w: &Window, dir: &Path, id: &str, d: Decision) -> Result<Value> {
        let resolution = self
            .cards
            .get(id)
            .is_some_and(|c| c.reproduced == Some(false));
        self.apply(w, id, d, resolution)?;
        self.check_members()?;
        let card = &self.cards[id];
        let decision = card.decision.as_ref().or(card.proposal.as_ref()).unwrap();
        let status = match decision.disposition {
            Disposition::Correct { .. } => "blind_reread_required",
            Disposition::Select { .. } => "human_adjudicated",
            Disposition::Rejected => "rejected",
            Disposition::SourceIndeterminate => "source_indeterminate",
        };
        let folder = dir.join(if resolution { "resolutions" } else { "reviews" });
        fs::create_dir_all(&folder)?;
        store(
            &folder.join(digest(id.as_bytes())),
            &json!({"card":id,"decision":decision}),
        )?;
        Ok(json!({"card":id,"status":status,"decision":decision}))
    }
}

pub(crate) fn adjudicate(args: cards::Args) -> Result<Value> {
    ensure!(
        args.inspect.is_none() || args.unit.len() == 1,
        "inspection requires one unit"
    );
    let source = Source::open(&args.file)?;
    let units = source.units()?;
    let deps = Dependencies::load(&args.ledger, &units)?;
    let mut wanted: BTreeSet<_> = args.unit.iter().collect();
    let mut batch = vec![];
    for (i, u) in units.iter().enumerate() {
        if !wanted.remove(&u.id) {
            continue;
        }
        let w = Window::bound(&source, &units, i, &deps)?;
        let dir = args.ledger.join(digest(u.id.as_bytes()));
        ensure!(
            args.queue || args.inspect.is_some() || !source_review::present(&dir)?,
            "source review is read-only here; use readings --source-plan"
        );
        let c = Pair::new(&w, None)?.review(&w, &dir)?;
        if let Some(selector) = &args.inspect {
            return c.inspect_partial(selector, &w);
        }
        if !args.queue {
            c.require(false)?;
        }
        batch.push((w, dir, c));
    }
    ensure!(wanted.is_empty(), "unknown review unit");
    if args.queue {
        return desk::show(&batch, args.after.as_deref(), args.context);
    }
    if let Some(file) = args.addition {
        ensure!(batch.len() == 1, "addition requires one unit");
        let (w, dir, c) = &mut batch[0];
        let d: Decision = load(&file)?;
        let Disposition::Correct { claim, .. } = &d.disposition else {
            anyhow::bail!("addition requires correct disposition")
        };
        let id = format!("addition:{}", claim.validate(&source)?);
        return c.record(w, dir, &id, d);
    }
    let total: usize = batch.iter().map(|(_, _, c)| c.cards.len()).sum();
    let mut queue = vec![];
    for (index, (_, _, c)) in batch.iter().enumerate() {
        for (id, card) in &c.cards {
            if !card.pending() || (card.proposal.is_some() && card.reproduced.is_none()) {
                continue;
            }
            let value = json!([c.disputed.get(id), card.reasons, card.proposal]);
            let mut spans = vec![];
            cards::collect(&value, &mut spans)?;
            if spans.is_empty() {
                spans = source.evidence(&c.unit)?;
            }
            queue.push((
                card.blocked(),
                id.starts_with("pattern:"),
                !cards::priority(&value, &spans),
                index,
                id.clone(),
            ));
        }
    }
    if let Some((_, _, _, index, id)) = queue.into_iter().min() {
        ensure!(
            args.capture.is_none(),
            "finish open reviews before freezing a blind round"
        );
        let (w, dir, c) = &mut batch[index];
        if let Some(file) = args.decision {
            return c.record(w, dir, &id, load(&file)?);
        }
        let mut out = c.display(&id, w)?;
        out["total_cards"] = json!(total);
        return Ok(out);
    }
    ensure!(args.decision.is_none(), "no open decision");
    for (w, dir, c) in &mut batch {
        if c.blind.is_some() {
            continue;
        }
        let Some(key) = c.batch()? else { continue };
        let blind = dir.join("blind");
        let pair = Pair::new(w, Some(&key))?;
        if let Some(confirm) = args.capture {
            ensure!(key == confirm, "wrong blind round");
            fs::create_dir(&blind).context("repeated blind attempt forbidden")?;
            pair.capture(&blind)?;
            let results = pair.compare(w, &blind)?;
            store(&blind.join("sealed.json"), &results.inputs)?;
            c.blind_round(w, &blind)?;
            return Ok(
                json!({"unit":c.unit,"blind":c.blind,"corroborated_corrections":c.corroborated_corrections}),
            );
        }
        return Ok(
            json!({"unit":c.unit,"status":"blind_reread_required","batch":key,"bindings":pair.bindings,"directory":blind,"total_cards":total}),
        );
    }
    ensure!(args.capture.is_none(), "no unattempted blind round");
    for (_, _, c) in &batch {
        c.require(true)?;
    }
    Ok(
        json!({"status":"complete","total_cards":total,"audits":batch.iter().map(|(_,_,c)|c).collect::<Vec<_>>()}),
    )
}

#[test]
fn inspect_only_anchored_partial_rows_without_opening_admission() -> Result<()> {
    use crate::graph::readings::{fixture, tests};
    let source = tests::fixture()?;
    let units = source.units()?;
    let ledger = tempfile::tempdir()?;
    let mut answer = tests::sign();
    answer["claims"]
        .as_array_mut()
        .unwrap()
        .insert(0, json!({}));
    assert!(fixture(&source, ledger.path(), 0, &answer, None).is_err());
    let deps = Dependencies::load(ledger.path(), &units)?;
    let w = Window::bound(&source, &units, 0, &deps)?;
    let dir = ledger.path().join(digest(b"u"));
    let comparison = Pair::new(&w, None)?.review(&w, &dir)?;
    let card = comparison.inspect_partial("glm:1", &w)?;
    assert_eq!(card["candidate"]["index"], 1);
    assert_eq!(card["candidate"]["claim"]["subject"][0]["quote"], "Y");
    assert_eq!(card["highlights"][0]["highlight"], "X");
    assert_eq!(card["status"], "incomplete");
    assert!(card.get("proof").is_none() && card.get("choices").is_none());
    for invalid in ["glm:0", "glm:2", "other:1", "glm", "glm:-1"] {
        assert!(comparison.inspect_partial(invalid, &w).is_err());
    }
    assert!(comparison.require(true).is_err());
    Ok(())
}
