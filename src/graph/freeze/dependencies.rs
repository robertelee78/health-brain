//! External revision pins are invalidation inputs only. They can never add
//! claims, bless identity links, or resolve an unverified reference.
use super::*;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Context,
    Header,
    Reference,
    Identity,
    Rule,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    kind: Kind,
    revision: String,
    units: BTreeSet<String>,
    requires: BTreeSet<String>,
}

#[derive(Default, Serialize, Deserialize)]
pub(in crate::graph) struct Dependencies(BTreeMap<String, Input>);

impl Dependencies {
    pub(in crate::graph) fn load(ledger: &Path, units: &[Unit]) -> Result<Self> {
        let file = ledger.join("dependencies.json");
        if !file.try_exists()? {
            return Ok(Self::default());
        }
        let deps: Self = load(&file)?;
        let known: BTreeSet<_> = units.iter().map(|u| &u.id).collect();
        for (name, input) in &deps.0 {
            ensure!(
                !name.trim().is_empty() && !input.revision.trim().is_empty(),
                "missing dependency name or revision"
            );
            ensure!(
                input.units.iter().all(|u| known.contains(u)),
                "unknown dependent unit"
            );
            ensure!(
                input.requires.iter().all(|n| deps.0.contains_key(n)),
                "unknown prerequisite of {name}"
            );
        }
        Ok(deps)
    }

    // A scoped export must not depend on another review's private inputs.
    pub(super) fn scope(&mut self, reviews: &BTreeMap<String, Proof>) {
        let used: BTreeSet<_> = reviews
            .values()
            .flat_map(|p| p.dependencies.keys())
            .collect();
        self.0.retain(|key, input| {
            input.units.retain(|unit| reviews.contains_key(unit));
            used.contains(key)
        });
    }

    // Include the full transitive closure, even through a cycle of references.
    // Adding another consumer to a dependency does not change existing pins.
    pub(in crate::graph) fn for_unit(&self, unit: &str) -> BTreeMap<String, String> {
        let mut stack: Vec<_> = self
            .0
            .iter()
            .filter(|(_, i)| i.units.contains(unit))
            .map(|(id, _)| id)
            .collect();
        let mut pins = BTreeMap::new();
        while let Some(id) = stack.pop() {
            if pins.contains_key(id) {
                continue;
            }
            let input = &self.0[id];
            let binding = (
                &input.kind,
                &input.revision,
                &input.requires,
                input.units.contains(unit),
            );
            pins.insert(
                id.clone(),
                digest(&serde_json::to_vec(&binding).expect("dependency pin")),
            );
            stack.extend(&input.requires);
        }
        pins
    }
}
