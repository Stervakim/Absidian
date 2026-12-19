use super::super::{Used, Writer, prepare_rows};
use super::*;
use larp_formats::texture::{Desc, Dimension, Swizzle};
use std::sync::mpsc;

#[test]
fn legacy_keys_and_fast_matches_cover_only_authored_bytes() {
    for (width, height, mips, el, format, swizzle) in [
        (128, 64, 3, 16, 77, Swizzle::SW_64KB_S),
        (33, 21, 5, 8, 71, Swizzle::LINEAR),
        (256, 256, 1, 16, 77, Swizzle::SW_64KB_S),
        (257, 193, 7, 8, 71, Swizzle::SW_64KB_S),
    ] {
        let layout = Layout::new(&Desc {
            width,
            height,
            depth: 1,
            mips,
            element_bytes: el,
            block: 4,
            samples: 1,
            swizzle,
            dimension: Dimension::Tex2d,
        })
        .unwrap();
        let mut input: Vec<u8> = (0..layout.size).map(|p| (p % 251) as u8).collect();
        let (p, packed) = prepare_rows(&layout, &input, format, [3; 32]).unwrap();
        let mut old = blake3::Hasher::new_derive_key(
            "Absidian CAV2 canonical loaded BCn results 2026-12-16 v1",
        );
        old.update(&[3; 32]);
        for v in [format, width, height, mips, el, swizzle.0] {
            old.update(&v.to_le_bytes());
        }
        let mut expected = Vec::new();
        let mut active = vec![false; input.len()];
        for (i, m) in layout.mips.iter().enumerate() {
            for v in [i as u32, m.width, m.height] {
                old.update(&v.to_le_bytes());
            }
            for y in 0..m.height {
                for x in 0..m.width {
                    let at = layout.offset(i as u32, x, y, 0).unwrap() as usize;
                    let range = at..at + el as usize;
                    old.update(&input[range.clone()]);
                    expected.extend_from_slice(&input[range.clone()]);
                    active[range].fill(true);
                }
            }
        }
        assert_eq!(p.key, *old.finalize().as_bytes());
        assert_eq!(packed, expected);
        let ram = Resident::default();
        ram.install(p.key, packed, false);
        ram.remember(&p, &layout, &input, format);
        assert_eq!(ram.fast(&layout, &input, format), Some(expected.as_slice()));
        assert!(ram.fast(&layout, &input, format + 1).is_none());
        assert!(ram.fast(&layout, &input[..7], format).is_none());
        for (i, used) in active.iter().enumerate() {
            if !used {
                input[i] ^= 7;
            }
        }
        assert_eq!(ram.fast(&layout, &input, format), Some(expected.as_slice()));
        for i in 0..mips {
            let at = layout.offset(i, 0, 0, 0).unwrap() as usize + el as usize - 1;
            input[at] ^= 1;
            assert!(ram.fast(&layout, &input, format).is_none());
            input[at] ^= 1;
        }
        let mut other = p;
        other.key[1] ^= 1;
        assert_eq!(ram.lookup(&other), Err(Stop::Occupied));
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    for _ in 0..50 {
                        assert_eq!(ram.fast(&layout, &input, format), Some(expected.as_slice()));
                    }
                });
            }
        });
    }
}

#[test]
fn restored_evidence_is_exact_and_once_not_a_live_publication() {
    let ram = Resident::default();
    let restored = TexturePlan { key: [17; 32], len: 4 };
    let fresh = TexturePlan { key: [18; 32], len: 4 };
    ram.install(restored.key, vec![1; 4], true);
    ram.install(fresh.key, vec![2; 4], false);
    assert!(!ram.take_restored_hit(&fresh));
    let mut wrong = restored;
    wrong.key[1] ^= 1;
    assert!(!ram.take_restored_hit(&wrong));
    wrong = restored;
    wrong.len += 1;
    assert!(!ram.take_restored_hit(&wrong));
    assert!(ram.take_restored_hit(&restored));
    assert!(!ram.take_restored_hit(&restored));
}

#[test]
fn memory_and_backlog_remain_bounded() {
    let ram = Resident::default();
    assert!(ram.reserve(BUDGET));
    assert!(!ram.reserve(1));
    let mut p = TexturePlan {
        key: [1; 32],
        len: 4,
    };
    ram.install(p.key, vec![1; 4], false);
    assert_eq!(ram.lookup(&p), Err(Stop::Pressure));
    let (tx, rx) = mpsc::sync_channel(2);
    let w = Writer(tx);
    p.key[0] = 2;
    assert_eq!(ram.submit(&w, p, vec![1; 4]), Ok(Used::Queued));
    assert_eq!(ram.lookup(&p), Err(Stop::Busy));
    assert_eq!(ram.submit(&w, p, vec![1; 4]), Err(Stop::Busy));
    let (first, _) = rx.recv().unwrap();
    ram.finish(&first);
    assert_eq!(ram.lookup(&p), Ok(None));
    drop(rx);
    assert_eq!(ram.submit(&w, p, vec![1; 4]), Err(Stop::Io));
    assert_eq!(ram.queued_bytes.load(Ordering::Relaxed), 0);
    ram.queued_bytes.store(8 << 20, Ordering::Relaxed);
    assert_eq!(ram.submit(&w, p, vec![1; 4]), Err(Stop::Busy));
    assert_eq!(ram.lookup(&p), Ok(None));
}

#[test]
fn restore_favours_small_valid_entries_and_leaves_room_for_direct_hits() {
    use super::super::{os, start};
    let root = std::env::temp_dir().join(format!(
        "Absidian-CAV2-test-budget-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let open = || start(true, || os::open_scoped(&root, "bounded")).unwrap();
    let layout = Layout::new(&Desc {
        width: 16, height: 16, depth: 1, mips: 1, element_bytes: 8, block: 4,
        samples: 1, swizzle: Swizzle::LINEAR, dimension: Dimension::Tex2d,
    }).unwrap();
    let source = vec![9; layout.size as usize];
    let (mut plan, pixels) = prepare_rows(&layout, &source, 71, [1; 32]).unwrap();
    // Fix bucket order so the largest item would otherwise consume the budget first.
    plan.key[0] = 4;
    let large = TexturePlan { key: [1; 32], len: plan.len * 2 };
    let other = TexturePlan { key: [2; 32], len: plan.len };
    let bad = TexturePlan { key: [3; 32], len: 8 };
    let dir = root.join("bounded");
    {
        let store = open();
        for p in [large, other, bad] {
            store.put(&p, &vec![7; p.len]).unwrap();
        }
        store.put(&plan, &pixels).unwrap();
    }
    std::fs::write(dir.join("03.seg"), [4; 8]).unwrap();
    {
        let store = open();
        store.restore_bounded(large.len);
        let ram = &store.ram;
        assert!(ram.ready.load(Ordering::Acquire));
        assert_eq!(ram.lookup(&large), Err(Stop::Pressure));
        assert_eq!(ram.lookup(&bad), Err(Stop::Corrupt));
        assert_eq!(ram.lookup(&other).unwrap().unwrap().len(), plan.len);
        assert_eq!(ram.lookup(&plan), Ok(Some(pixels.as_slice())));
        assert_eq!(ram.used.load(Ordering::Relaxed), large.len);
        ram.remember(&plan, &layout, &source, 71);
        assert_eq!(ram.fast(&layout, &source, 71), Some(pixels.as_slice()));
        assert!(ram.used.load(Ordering::Relaxed) <= BUDGET);
    }
    for id in 1..=4 {
        for ext in ["idx", "seg"] {
            std::fs::remove_file(dir.join(format!("{id:02x}.{ext}"))).unwrap();
        }
    }
    std::fs::remove_file(dir.join(".owner")).unwrap();
    std::fs::remove_dir(dir).unwrap();
    std::fs::remove_dir(root).unwrap();
}