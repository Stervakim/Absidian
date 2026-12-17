//! Rank undrawn graphics PSOs using only the original catalog and past draws.
//! State IDs are local to one catalog. No title, scene or shader constants.
use std::collections::{HashMap, HashSet};

pub(super) struct Record<'a> {
    pub key: String,
    pub state: usize,
    pub stages: &'a [(&'a str, String)],
}

#[derive(Default)]
struct Count {
    total: usize,
    drawn: usize,
}

impl Count {
    fn observe(&mut self, drawn: bool) {
        self.total += 1;
        self.drawn += usize::from(drawn);
    }
}

// Limit the work of comparing states for very common shader sets.
pub(super) const MAX_STATES: usize = 32;
pub(super) const PRIOR: usize = 8;

/// A costly mesh shader may have many depth-only permutations. Pick at
/// most one per program, in its most active state. Use container length
/// as a cost proxy, never a key. Only count available mesh-only shaders.
pub(super) fn reserve_shadows(
    ranked: &mut Vec<String>,
    records: &[Record<'_>],
    history: &HashSet<String>,
    limit: usize,
    mut bytes: impl FnMut(&Record<'_>) -> Option<usize>,
) -> usize {
    let reserve = limit / 2;
    if reserve == 0 || history.is_empty() {
        return 0;
    }
    let mut seen = HashSet::new();
    let mut variants = HashMap::new();
    let mut coverage = HashMap::<_, Count>::new();
    let mut rows = Vec::new();
    for r in records {
        let Some((_, mesh)) = r.stages.iter().find(|s| s.0 == "mesh") else {
            continue;
        };
        if mesh.is_empty() || !seen.insert(&r.key) {
            continue;
        }
        *variants.entry(mesh).or_insert(0usize) += 1;
        if r.stages.len() != 1 {
            continue;
        }
        if let Some(size) = bytes(r).filter(|&n| n > 0) {
            let used = history.contains(&r.key);
            coverage.entry(r.state).or_default().observe(used);
            rows.push((mesh, r, size, used));
        }
    }
    let mut hits = HashMap::new();
    let mut best = HashMap::new();
    let mut repeated = HashSet::new();
    for (mesh, r, size, used) in rows {
        let c = &coverage[&r.state];
        if c.drawn < PRIOR {
            continue;
        }
        if used {
            *hits.entry((r.state, variants[mesh])).or_insert(0usize) += 1;
            continue;
        }
        let weight = c.drawn as f64 / (c.total + PRIOR) as f64;
        let entry = best.entry(mesh).or_insert((weight, r, size));
        if entry.1.state != r.state {
            repeated.insert(mesh);
        }
        if weight > entry.0 || (weight == entry.0 && r.key < entry.1.key) {
            *entry = (weight, r, size);
        }
    }
    let mut picks = Vec::new();
    for mesh in repeated {
        let (weight, r, size) = best[mesh];
        let count = variants[mesh];
        // Require evidence for this degree of reuse. Spread the credit
        // over all variants, including those outside the depth pass.
        if let Some(&n) = hits.get(&(r.state, count)) {
            let score = weight * size as f64 * n as f64 / count as f64;
            picks.push((score, &r.key));
        }
    }
    picks.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    picks.truncate(reserve);
    let selected: HashSet<_> = picks.iter().map(|p| p.1).collect();
    ranked.retain(|key| !selected.contains(key));
    ranked.truncate(limit - picks.len());
    ranked.extend(picks.iter().map(|p| p.1.clone()));
    picks.len()
}

/// Two sources of evidence. A frequently drawn state can use another
/// permutation sharing a stage. Conversely an entire shader set can move
/// between states that often occur together for other shader sets.
pub(super) fn rank(records: &[Record<'_>], history: &HashSet<String>, limit: usize) -> Vec<String> {
    if limit == 0 || history.is_empty() {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut by_state = HashMap::<_, Count>::new();
    let mut by_stage = HashMap::<_, Count>::new();
    let mut states = HashMap::<_, Vec<usize>>::new();
    let mut candidates = Vec::new();
    for r in records {
        if r.stages.is_empty() || r.stages.iter().any(|s| s.0 == "compute") || !seen.insert(&r.key)
        {
            continue;
        }
        let drawn = history.contains(&r.key);
        by_state.entry(r.state).or_default().observe(drawn);
        for stage in r.stages {
            by_stage.entry((r.state, stage)).or_default().observe(drawn);
        }
        if drawn {
            let group = states.entry(r.stages).or_default();
            if group.len() <= MAX_STATES {
                group.push(r.state);
            }
        } else {
            candidates.push(r);
        }
    }

    let mut pairs = HashMap::<_, usize>::new();
    states.retain(|_, group| group.len() <= MAX_STATES);
    for group in states.values() {
        for &a in group {
            for &b in group {
                if a != b {
                    *pairs.entry((a, b)).or_default() += 1;
                }
            }
        }
    }

    let mut ranked = Vec::new();
    for r in candidates {
        let group = &by_state[&r.state];
        let coverage = group.drawn as f64 / (group.total + PRIOR) as f64;
        let mut score = 0.0_f64;
        for stage in r.stages {
            let hits = &by_stage[&(r.state, stage)];
            score = score.max(coverage * hits.drawn as f64 / hits.total as f64);
        }
        if let Some(sources) = states.get(r.stages) {
            for &src in sources {
                if let Some(&n) = pairs.get(&(src, r.state)) {
                    // Cross-state evidence is indirect. Require corroboration.
                    if n >= 2 {
                        score = score.max(0.5 * n as f64 / (by_state[&src].drawn + PRIOR) as f64);
                    }
                }
            }
        }
        if score > 0.0 {
            ranked.push((score, &r.key));
        }
    }
    ranked.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, key)| key.clone())
        .collect()
}

/// Where history covers a substantial part of a depth pass, extrapolate
/// across mesh families even when neither shader has been drawn yet.
/// A pair reused in another state and a mesh with alternate materials
/// provide independent evidence. Count distinct keys, not repeated rows.
pub(super) fn depth_families(
    records: &[Record<'_>],
    history: &HashSet<String>,
    planned: &mut HashSet<String>,
    limit: usize,
    depth: impl Fn(usize) -> bool,
    available: impl Fn(&str) -> bool,
) -> usize {
    let mut seen = HashSet::new();
    let mut coverage = HashMap::<_, Count>::new();
    let mut pairs = HashMap::new();
    let mut meshes = HashMap::new();
    let mut candidates = Vec::new();
    for r in records {
        let [("mesh", m), ("pixel", p)] = r.stages else {
            continue;
        };
        if m.is_empty() || p.is_empty() || !seen.insert(&r.key) {
            continue;
        }
        *pairs.entry((m, p)).or_insert(0usize) += 1;
        *meshes.entry(m).or_insert(0usize) += 1;
        if depth(r.state) {
            let used = history.contains(&r.key);
            coverage.entry(r.state).or_default().observe(used);
            if !used && !planned.contains(&r.key) && available(m) && available(p) {
                candidates.push((r, m, p));
            }
        }
    }
    let mut ranked = Vec::new();
    for (r, m, p) in candidates {
        let c = &coverage[&r.state];
        let repeats = pairs[&(m, p)];
        if c.drawn >= PRIOR && c.drawn * PRIOR >= c.total && repeats > 1 && meshes[m] > repeats {
            let score = c.drawn * 1024 / (c.total + PRIOR);
            ranked.push((std::cmp::Reverse((score, repeats)), &r.key));
        }
    }
    ranked.sort_unstable();
    let before = planned.len();
    planned.extend(ranked.into_iter().take(limit).map(|(_, key)| key.clone()));
    planned.len() - before
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec<'a>(key: &str, state: usize, stages: &'a [(&'a str, String)]) -> Record<'a> {
        Record {
            key: key.to_owned(),
            state,
            stages,
        }
    }

    #[test]
    fn mesh_prediction_selects_one_active_state_and_respects_the_reserve() {
        let meshes: Vec<_> = (0..PRIOR + 2).map(|i| [("mesh", i.to_string())]).collect();
        let mut rows = Vec::new();
        let mut history = HashSet::new();
        for (i, m) in meshes.iter().enumerate() {
            for state in [1, 2] {
                let key = format!("{i}-{state}");
                if i < PRIOR {
                    history.insert(key.clone());
                }
                rows.push(rec(&key, state, m));
            }
        }
        let mut ranked = vec![String::from("keep"), String::from("replace")];
        let size = |r: &Record<'_>| r.stages[0].1.parse::<usize>().ok().map(|n| n + 1);
        assert_eq!(reserve_shadows(&mut ranked, &rows, &history, 2, size), 1);
        assert_eq!(ranked, ["keep".to_owned(), format!("{}-1", PRIOR + 1)]);
        rows.reverse();
        let mut repeated = vec![];
        assert_eq!(reserve_shadows(&mut repeated, &rows, &history, 8, size), 2);
        assert!(repeated.iter().all(|k| k.ends_with("-1")));
        assert_eq!(
            reserve_shadows(&mut repeated, &rows, &history, 8, |_| None),
            0
        );
        history.remove("0-2");
        assert_eq!(reserve_shadows(&mut repeated, &rows, &history, 8, size), 0);
    }

    #[test]
    fn state_and_stage_must_both_match() {
        let a = [("mesh", "x".into()), ("pixel", "a".into())];
        let b = [("mesh", "x".into()), ("pixel", "b".into())];
        let c = [("vertex", "x".into()), ("pixel", "c".into())];
        let records = [
            rec("b", 1, &b),
            rec("a", 1, &a),
            rec("c", 2, &b),
            rec("d", 1, &c),
            rec("b", 1, &b),
        ];
        let prior = HashSet::from(["a".into()]);
        assert_eq!(rank(&records, &prior, 128), ["b"]);
        assert!(rank(&records, &prior, 0).is_empty());
        assert!(rank(&records, &HashSet::new(), 128).is_empty());
    }

    #[test]
    fn two_distinct_shader_sets_can_predict_another_state() {
        let a = [("mesh", "1".into())];
        let b = [("vertex", "2".into())];
        let c = [("mesh", "3".into())];
        let records = [
            rec("a1", 1, &a),
            rec("a2", 2, &a),
            rec("b1", 1, &b),
            rec("b2", 2, &b),
            rec("c1", 1, &c),
            rec("c2", 2, &c),
        ];
        let mut prior: HashSet<_> = ["a1", "a2", "b1", "c1"].map(String::from).into();
        assert!(rank(&records, &prior, 128).is_empty());
        prior.insert("b2".into());
        assert_eq!(rank(&records, &prior, 128), ["c2"]);
    }

    #[test]
    fn budget_is_independent_of_order_and_ignores_compute() {
        let a = [("vertex", "1".into()), ("pixel", "2".into())];
        let b = [("vertex", "1".into()), ("pixel", "3".into())];
        let c = [("vertex", "1".into()), ("pixel", "4".into())];
        let compute = [("compute", "1".into())];
        let prior = HashSet::from(["a".into(), "d".into()]);
        let mut records = [
            rec("c", 3, &c),
            rec("a", 3, &a),
            rec("b", 3, &b),
            rec("d", 4, &compute),
            rec("e", 4, &compute),
        ];
        assert_eq!(rank(&records, &prior, 1), ["b"]);
        records.reverse();
        assert_eq!(rank(&records, &prior, 1), ["b"]);
        assert_eq!(rank(&records, &prior, 100), ["b", "c"]);
    }

    #[test]
    fn depth_families_require_activity_reuse_and_alternate_materials() {
        let anchors: Vec<_> = (0..PRIOR)
            .map(|i| [("mesh", format!("a{i}")), ("pixel", "p".into())])
            .collect();
        let pair = [("mesh", "new".into()), ("pixel", "base".into())];
        let alternate = [("mesh", "new".into()), ("pixel", "other".into())];
        let mut rows: Vec<_> = anchors
            .iter()
            .enumerate()
            .map(|(i, s)| rec(&i.to_string(), 1, s))
            .collect();
        let history: HashSet<_> = rows.iter().map(|r| r.key.clone()).collect();
        rows.extend([
            rec("candidate", 1, &pair),
            rec("candidate", 1, &pair),
            rec("other", 2, &pair),
        ]);
        let mut chosen = HashSet::new();
        let depth = |s| s == 1;
        assert_eq!(
            depth_families(&rows, &history, &mut chosen, 1, depth, |_| true),
            0
        );
        rows.push(rec("alternate", 1, &alternate));
        let mut sparse = history.clone();
        sparse.remove("0");
        assert_eq!(
            depth_families(&rows, &history, &mut chosen, 1, depth, |hash| hash
                != "base"),
            0
        );
        assert_eq!(
            depth_families(&rows, &sparse, &mut chosen, 1, depth, |_| true),
            0
        );
        assert_eq!(
            depth_families(&rows, &history, &mut chosen, 1, |_| false, |_| true),
            0
        );
        assert_eq!(
            depth_families(&rows, &history, &mut chosen, 0, depth, |_| true),
            0
        );
        assert_eq!(
            depth_families(&rows, &history, &mut chosen, 1, depth, |_| true),
            1
        );
        assert_eq!(chosen, HashSet::from(["candidate".to_owned()]));
        assert_eq!(
            depth_families(&rows, &history, &mut chosen, 1, depth, |_| true),
            0
        );
    }
}
