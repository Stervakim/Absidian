//! Ordinary replay only. Rank the original shadow queue after resolving all
//! containers in catalog order. No new jobs, tier changes or synthetic draws.
use super::*;

// Keep at least half the normal lookahead available for unrelated shaders.
const LIMIT: usize = GRAPHICS_SCAN / 2;

pub(super) struct Order(HashMap<String, usize>);

impl Order {
    fn learn(list: &[Arc<Pending>], drawn: &HashSet<String>, quads: &HashSet<String>) -> Self {
        let mut seen = HashSet::new();
        let mut stages = HashMap::new();
        let mut candidates = Vec::new();
        for p in list {
            if p.computes() || p.base.is_some() || !seen.insert(p.key()) {
                continue;
            }
            // Count distinct real variants, not repeated creations, bake
            // flags or earlier predictions. A quad history names its base.
            let used = drawn.contains(p.key()) || quads.contains(p.key());
            for s in &p.shaders {
                let (hits, total) = stages.entry((s.stage, s.hash.as_str())).or_insert((0usize, 0usize));
                *hits += usize::from(used);
                *total += 1;
            }
            if !drawn.contains(p.key()) && p.preload_tier() == TIER_NO_DEPTH_SHADOW {
                candidates.push((p, used));
            }
        }
        // A stage seen in almost every PSO is weak evidence. Smooth rare
        // variants the same way as forecast::rank. Prefer exact quad history.
        let mut scored = Vec::new();
        for (p, quad) in candidates {
            let score = p.shaders.iter().map(|s| {
                let (hits, total) = stages[&(s.stage, s.hash.as_str())];
                hits as f64 / (total + super::super::forecast::PRIOR) as f64
            }).fold(0.0_f64, f64::max);
            if score > 0.0 {
                scored.push((quad, score, p.key()));
            }
        }
        scored.sort_unstable_by(|a, b| {
            b.0.cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)).then_with(|| a.2.cmp(b.2))
        });
        Self(scored.into_iter().take(LIMIT).enumerate()
            .map(|(i, (_, _, k))| (k.to_owned(), i)).collect())
    }

    fn rank(&self, p: &Pending) -> usize {
        self.0.get(p.key()).copied().unwrap_or(usize::MAX)
    }

    pub(super) fn push(&self, lane: &mut VecDeque<Arc<Pending>>, p: &Arc<Pending>) {
        let rank = self.rank(p);
        if rank == usize::MAX {
            lane.push_back(p.clone());
        } else {
            let slot = lane.partition_point(|other| self.rank(other) <= rank);
            lane.insert(slot, p.clone());
        }
    }

    fn apply(self, queue: &mut Queue) {
        // Live creation can enqueue jobs while the listing thread learns.
        // Stable partition keeps the original FIFO for unranked shadows.
        queue.preload_shadows.make_contiguous().sort_by_cached_key(|p| self.rank(p));
        queue.shadow_order = Some(self);
    }
}

pub(super) fn install(list: &[Arc<Pending>], drawn: &HashSet<String>, quads: &HashSet<String>) {
    let start = Instant::now();
    let order = Order::learn(list, drawn, quads);
    let selected = order.0.len();
    if selected != 0 {
        order.apply(&mut QUEUE.lock().unwrap_or_else(|e| e.into_inner()));
    }
    tracing::info!(
        selected, limit = LIMIT, us = start.elapsed().as_micros() as u64,
        "pipelines: historical shadow preload priority"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::tests::test_shader;

    fn shadow(mesh: Arc<Shader>, pixel: &str) -> Arc<Pending> {
        Arc::new(Pending::new(
            vec![mesh, test_shader("pixel", pixel)],
            Some(Arc::new(GraphicsState::default())),
        ))
    }

    #[test]
    fn history_ranks_existing_and_late_shadows_without_promoting_them_to_drawn() {
        let mesh = test_shader("mesh", "feed");
        let known = shadow(mesh.clone(), "a");
        let hot = shadow(mesh, "b");
        let cold = shadow(test_shader("mesh", "c"), "feed"); // wrong stage
        let quad = shadow(test_shader("mesh", "d"), "e");
        let list = [cold.clone(), hot.clone(), quad.clone(), known.clone(), known.clone()];
        let empty = HashSet::new();
        assert!(Order::learn(&list, &empty, &empty).0.is_empty());
        let drawn = HashSet::from([known.key().to_owned()]);
        let quads = HashSet::from([quad.key().to_owned()]);
        let order = Order::learn(&list, &drawn, &quads);
        assert_eq!(order.0.len(), 2);
        assert_eq!(order.rank(&quad), 0);
        assert_eq!(order.rank(&hot), 1);
        let mut q = Queue::new();
        q.push(&cold, QUEUED);
        q.push(&hot, QUEUED);
        order.apply(&mut q);
        q.push(&quad, QUEUED);
        known.mark_preload_drawn();
        q.push(&known, QUEUED);
        for expected in [&known, &quad, &hot, &cold] {
            assert!(Arc::ptr_eq(&q.pop(0).unwrap(), expected));
        }
        assert!(q.pop(0).is_none());
        assert_eq!(hot.preload_tier(), TIER_NO_DEPTH_SHADOW);
        assert_eq!(quad.preload_tier(), TIER_NO_DEPTH_SHADOW);
    }

    #[test]
    fn priority_still_checks_memory_and_conflicts_and_allows_urgent_promotion() {
        let mut large = test_shader("mesh", "aaaa");
        Arc::get_mut(&mut large).unwrap().container.resize(192 << 10, 0);
        let hot = shadow(large.clone(), "b");
        let shared = shadow(large, "c");
        let cold = shadow(test_shader("mesh", "other"), "d");
        let small = shadow(test_shader("mesh", "small"), "e");
        let mut q = Queue::new();
        Order(HashMap::from([(hot.key().to_owned(), 0)])).apply(&mut q);
        for p in [&cold, &hot, &small, &shared] {
            q.push(p, QUEUED);
        }
        assert!(Arc::ptr_eq(&q.pop_admitted(0, 0).unwrap().0, &cold));
        q.push(&shared, REQUESTED);
        let (got, admission) = q.pop_admitted(0, 0).unwrap();
        assert_eq!(admission, Admission::Requested);
        assert!(Arc::ptr_eq(&got, &shared));
        // The ranked job conflicts with worker 0's new mesh, so skip it.
        assert!(Arc::ptr_eq(&q.pop(1).unwrap(), &small));
        assert!(Arc::ptr_eq(&q.pop(0).unwrap(), &hot));
        assert!(q.pop(0).is_none());
    }

    #[test]
    fn rank_is_bounded_and_independent_of_catalog_order() {
        let mesh = test_shader("mesh", "1234");
        let mut list: Vec<_> = (0..LIMIT + 8)
            .map(|i| shadow(mesh.clone(), &format!("{i:016x}")))
            .collect();
        let drawn = HashSet::from([list[0].key().to_owned()]);
        let order = Order::learn(&list, &drawn, &HashSet::new());
        assert_eq!(order.0.len(), LIMIT);
        list.reverse();
        assert_eq!(order.0, Order::learn(&list, &drawn, &HashSet::new()).0);
    }
}
