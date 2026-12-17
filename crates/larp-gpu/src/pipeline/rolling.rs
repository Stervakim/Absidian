//! Incremental state transitions for previously unseen shader sets.
//! A complete ordered shader set is one vote. Observed uses are the only
//! training signal. Queueing a speculative job never counts as a draw.
use super::forecast::{MAX_STATES, PRIOR, Record};
use std::collections::{HashMap, HashSet, VecDeque};

struct Item {
    key: String,
    state: usize,
    family: usize,
    drawn: bool,
    excluded: bool,
}

pub(super) enum Submission {
    Queued,
    Busy,
    Ineligible,
}

pub(super) struct Model {
    index: HashMap<String, usize>,
    items: Vec<Item>,
    families: Vec<Vec<usize>>,
    usage: HashMap<usize, usize>,
    pairs: HashMap<(usize, usize), usize>,
    candidates: HashMap<usize, f64>,
    // Only states absent from the original history can trigger this queue.
    unseen: HashMap<usize, Vec<usize>>,
    expansion: VecDeque<usize>,
    expansion_left: usize,
}

impl Model {
    pub(super) fn new(
        records: &[Record<'_>],
        prior: &HashSet<String>,
        planned: &HashSet<String>,
    ) -> Self {
        let mut groups = HashMap::new();
        let mut model = Self {
            index: HashMap::new(),
            items: Vec::new(),
            families: Vec::new(),
            usage: HashMap::new(),
            pairs: HashMap::new(),
            candidates: HashMap::new(),
            unseen: HashMap::new(),
            expansion: VecDeque::new(),
            expansion_left: 0,
        };
        for r in records {
            if r.stages.is_empty()
                || r.stages.iter().any(|s| s.0 == "compute")
                || model.index.contains_key(&r.key)
            {
                continue;
            }
            let family = *groups.entry(r.stages).or_insert_with(|| {
                model.families.push(Vec::new());
                model.families.len() - 1
            });
            let i = model.items.len();
            model.index.insert(r.key.clone(), i);
            model.families[family].push(i);
            model.items.push(Item {
                key: r.key.clone(),
                state: r.state,
                family,
                drawn: false,
                excluded: planned.contains(&r.key),
            });
        }
        for key in prior {
            model.observe(key, false);
        }
        model
    }

    /// When a new state first appears, try other well-established shader
    /// families supporting it. Index once, then touch a bounded list per trigger.
    pub(super) fn enable_expansion(&mut self, limit: usize) {
        let known: HashSet<_> = self
            .items
            .iter()
            .filter(|x| x.drawn)
            .map(|x| x.state)
            .collect();
        let mut groups = HashMap::<usize, Vec<(usize, usize)>>::new();
        for family in &self.families {
            if family.len() > MAX_STATES {
                continue;
            }
            let evidence = family.iter().filter(|&&i| self.items[i].drawn).count();
            if evidence < 2 {
                continue;
            }
            for &i in family {
                let item = &self.items[i];
                if !item.excluded && !known.contains(&item.state) {
                    groups.entry(item.state).or_default().push((evidence, i));
                }
            }
        }
        for (state, mut members) in groups {
            members.sort_unstable_by(|(n, i), (m, j)| {
                m.cmp(n)
                    .then_with(|| self.items[*i].key.cmp(&self.items[*j].key))
            });
            self.unseen.insert(
                state,
                members
                    .into_iter()
                    .take(limit.saturating_add(1))
                    .map(|(_, i)| i)
                    .collect(),
            );
        }
        self.expansion_left = limit;
    }

    pub(super) fn observe(&mut self, key: &str, suggest: bool) {
        let Some(&i) = self.index.get(key) else {
            return;
        };
        if suggest
            && self.expansion_left > 0
            && let Some(variants) = self.unseen.remove(&self.items[i].state)
        {
            let room = self.expansion_left.saturating_sub(self.expansion.len());
            self.expansion.extend(
                variants
                    .into_iter()
                    .filter(|&j| j != i && !self.items[j].drawn && !self.items[j].excluded)
                    .take(room),
            );
        }
        let item = &mut self.items[i];
        if item.drawn {
            return;
        }
        item.drawn = true;
        self.candidates.remove(&i);
        let family = &self.families[item.family];
        if family.len() > MAX_STATES {
            return;
        }
        let src = item.state;
        let count = self.usage.entry(src).or_default();
        *count += 1;
        for &other in family {
            let dst = &self.items[other];
            if src == dst.state {
                continue;
            }
            if dst.drawn {
                *self.pairs.entry((src, dst.state)).or_default() += 1;
                *self.pairs.entry((dst.state, src)).or_default() += 1;
            } else if suggest && !dst.excluded {
                let support = self.pairs.get(&(src, dst.state)).copied().unwrap_or(0);
                // Shrink rare transitions and decline weak evidence.
                let score = support as f64 / (*count + PRIOR) as f64;
                if support >= 2 && score >= 0.25 {
                    self.candidates
                        .entry(other)
                        .and_modify(|v| *v = v.max(score))
                        .or_insert(score);
                }
            }
        }
    }

    pub(super) fn has_candidates(&self) -> bool {
        !self.candidates.is_empty() || !self.expansion.is_empty()
    }

    // Try a bounded number of stale predictions, but stop on contention.
    // Keep a busy candidate eligible until a later tick or an actual draw.
    pub(super) fn submit_one(
        &mut self,
        mut submit: impl FnMut(&str) -> Submission,
    ) -> Option<&str> {
        for _ in 0..8 {
            let expansion = self.expansion.front().copied();
            let i = if let Some(i) = expansion {
                if self.items[i].drawn || self.items[i].excluded {
                    self.expansion.pop_front();
                    continue;
                }
                i
            } else {
                *self
                    .candidates
                    .iter()
                    .max_by(|(a, x), (b, y)| {
                        x.total_cmp(y)
                            .then_with(|| self.items[**b].key.cmp(&self.items[**a].key))
                    })?
                    .0
            };
            let result = submit(&self.items[i].key);
            if matches!(result, Submission::Busy) {
                return None;
            }
            self.candidates.remove(&i);
            if expansion.is_some() {
                self.expansion.pop_front();
            }
            if matches!(result, Submission::Queued) {
                if expansion.is_some() {
                    self.expansion_left -= 1;
                }
                self.items[i].excluded = true;
                return Some(&self.items[i].key);
            }
            // An unregistered key can become eligible on new evidence.
        }
        None
    }

    #[cfg(test)]
    fn next_candidate(&mut self) -> Option<&str> {
        self.submit_one(|_| Submission::Queued)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn family<'a>(stages: &'a [(&'a str, String)], name: &str) -> [Record<'a>; 2] {
        [1, 2].map(|state| Record {
            key: format!("{name}{state}"),
            state,
            stages,
        })
    }
    #[test]
    fn only_request_evidence_can_enable_a_later_prediction() {
        let stages: Vec<_> = (0..6).map(|i| [("mesh", i.to_string())]).collect();
        let records: Vec<_> = stages
            .iter()
            .enumerate()
            .flat_map(|(i, s)| family(s, &i.to_string()))
            .collect();
        let history = ["01", "02", "11", "12"].map(String::from).into();
        let mut model = Model::new(&records, &history, &["42".to_owned()].into());
        for _ in 0..10 {
            model.observe("01", true);
        }
        model.observe("21", true);
        assert_eq!(model.next_candidate(), None);
        model.observe("22", true);
        model.observe("31", true);
        assert_eq!(model.next_candidate(), Some("32"));
        model.observe("31", true);
        model.observe("41", true);
        assert_eq!(model.next_candidate(), None);
        model.observe("52", true);
        model.observe("51", true);
        assert_eq!(model.next_candidate(), None);
    }

    #[test]
    fn rejects_compute_empty_and_oversized_families() {
        let compute = [("compute", "c".to_owned())];
        let graphics = [("mesh", "g".to_owned())];
        let records: Vec<_> = (0..=MAX_STATES)
            .map(|i| Record {
                stages: &graphics,
                state: i,
                key: i.to_string(),
            })
            .chain(family(&compute, "c"))
            .chain(family(&[], "x"))
            .collect();
        let mut model = Model::new(&records, &HashSet::new(), &HashSet::new());
        for row in &records {
            model.observe(&row.key, true);
        }
        assert_eq!(model.items.len(), MAX_STATES + 1);
        assert!(model.usage.is_empty());
        assert!(model.pairs.is_empty());
        assert!(!model.has_candidates());
    }

    #[test]
    fn prioritizes_exact_stage_sets_and_cancels_already_requested_jobs() {
        let stages: Vec<_> = (0..9).map(|i| [("pixel", i.to_string())]).collect();
        let records: Vec<_> = stages
            .iter()
            .enumerate()
            .flat_map(|(i, s)| family(s, &i.to_string()))
            .collect();
        let history = records.iter().take(10).map(|r| r.key.clone()).collect();
        let mut model = Model::new(&records, &history, &HashSet::new());
        assert!(!model.has_candidates());
        model.observe("51", true);
        model.observe("61", true);
        model.observe("71", true);
        model.observe("52", true);
        model.observe("unknown", true);
        assert!(
            model
                .submit_one(|k| {
                    assert_eq!(k, "62");
                    Submission::Busy
                })
                .is_none()
        );
        assert_eq!(model.next_candidate(), Some("62"));
        assert_eq!(model.next_candidate(), Some("72"));
        assert_eq!(model.next_candidate(), None);
    }

    #[test]
    fn new_state_expansion_is_bounded_and_waits_for_real_demand() {
        let stages: Vec<_> = (0..6).map(|n| [("mesh", n.to_string())]).collect();
        let rows: Vec<_> = stages
            .iter()
            .enumerate()
            .flat_map(|(n, stages)| {
                [1, 2, 3, 4].map(|state| Record {
                    key: format!("{n}{state}"),
                    state,
                    stages,
                })
            })
            .collect();
        let history = ["01", "02", "11", "12", "21", "22", "31"]
            .map(String::from)
            .into();
        let planned = ["13".to_string()].into();
        let mut model = Model::new(&rows, &history, &planned);
        model.enable_expansion(1);
        assert!(!model.has_candidates());
        model.observe("03", true);
        assert!(
            model
                .submit_one(|k| {
                    assert_eq!(k, "23");
                    Submission::Busy
                })
                .is_none()
        );
        assert_eq!(model.expansion_left, 1);
        assert_eq!(model.next_candidate(), Some("23"));
        assert_eq!(model.expansion_left, 0);
        model.observe("04", true);
        assert_eq!(model.next_candidate(), None);
        // With the default model the same trigger cannot expand the family.
        let mut plain = Model::new(&rows, &history, &planned);
        plain.observe("03", true);
        assert_eq!(plain.next_candidate(), None);
        // Cancel a choice if it was requested before the progress tick.
        let mut late = Model::new(&rows, &history, &planned);
        late.enable_expansion(3);
        late.observe("03", true);
        late.observe("23", true);
        assert_eq!(late.next_candidate(), None);
    }
}
