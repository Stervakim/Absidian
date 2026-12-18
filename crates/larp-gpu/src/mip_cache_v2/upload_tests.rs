use super::super::{Store, os};
use super::*;
use larp_formats::texture::{Desc, Dimension, Swizzle};
use std::sync::{Mutex, mpsc};
use std::time::Duration;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT, D3D12_SUBRESOURCE_FOOTPRINT,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_BC3_UNORM;

const FORMAT: u32 = DXGI_FORMAT_BC3_UNORM.0 as u32;

fn fixture() -> (Layout, Vec<u8>, Vec<Part>, usize) {
    let layout = Layout::new(&Desc {
        width: 128,
        height: 64,
        depth: 1,
        mips: 3,
        element_bytes: 16,
        block: 4,
        samples: 1,
        swizzle: Swizzle::SW_64KB_S,
        dimension: Dimension::Tex2d,
    })
    .unwrap();
    let tiled = (0..layout.size).map(|p| (p % 251) as u8).collect();
    let mut parts = vec![];
    let mut offset = 512;
    for (i, m) in layout.mips.iter().enumerate() {
        let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
            Offset: offset,
            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                Format: DXGI_FORMAT_BC3_UNORM,
                Width: 128 >> i,
                Height: 64 >> i,
                Depth: 1,
                RowPitch: 768,
            },
        };
        parts.push(Part {
            mip: i as u32,
            slice: 0,
            footprint,
            rows: m.height,
        });
        offset += 768 * u64::from(m.height) + 512;
    }
    (layout, tiled, parts, offset as usize)
}

#[test]
fn ignores_padding_but_keys_every_mip_and_recipe() {
    let (layout, mut input, parts, extent) = fixture();
    let key = qualify(&layout, &input, FORMAT, [1; 32]).unwrap().key;
    assert_ne!(key, qualify(&layout, &input, FORMAT, [2; 32]).unwrap().key);
    assert!(qualify(&layout, &input[..10], FORMAT, [1; 32]).is_none());
    assert!(qualify(&layout, &input, 28, [1; 32]).is_none());
    assert!(qualify(&layout, &input, FORMAT, [0; 32]).is_none());
    let last = layout.offset(2, 0, 0, 0).unwrap() as usize;
    input[last] ^= 1;
    assert_ne!(key, qualify(&layout, &input, FORMAT, [1; 32]).unwrap().key);
    let mut padded = input.clone();
    padded.extend_from_slice(&[42; 10]);
    assert_eq!(
        qualify(&layout, &input, FORMAT, [1; 32]).unwrap().key,
        qualify(&layout, &padded, FORMAT, [1; 32]).unwrap().key
    );
    assert!(layout_rows(&layout, FORMAT, &parts, extent).is_some());
}

#[test]
fn invalid_or_partial_footprints_are_never_copied() {
    let (layout, _, mut parts, extent) = fixture();
    assert!(layout_rows(&layout, FORMAT, &parts[1..], extent).is_none());
    assert!(layout_rows(&layout, FORMAT, &parts, 512).is_none());
    assert!(layout_rows(&layout, FORMAT + 1, &parts, extent).is_none());
    parts[2].footprint.Offset = u64::MAX;
    assert!(layout_rows(&layout, FORMAT, &parts, extent).is_none());
    parts[2].footprint.Offset = parts[1].footprint.Offset;
    assert!(layout_rows(&layout, FORMAT, &parts, extent).is_none());
}

#[test]
fn deferred_write_then_reopen_matches_original_with_padding() {
    let name = format!(
        "Absidian-CAV2-test-upload-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let root = os::local_base().unwrap().join(&name);
    assert!(!root.exists());
    let (layout, input, parts, extent) = fixture();
    let recipe = [3; 32];
    let plan = qualify(&layout, &input, FORMAT, recipe).unwrap();
    let id = format!("{:02x}", plan.key[0]);
    let mut expected = vec![0xc7; extent];
    assert!(crate::texture::detile_into(
        &layout,
        &input,
        expected.as_mut_ptr(),
        &parts
    ));
    for pass in 0..3 {
        let store = Arc::new(Store {
            disk: os::scratch(&name).unwrap(),
            serial: Mutex::new(()),
            ram: Default::default(),
        });
        let (tx, rx) = mpsc::channel();
        let (writer, worker) =
            spawn_writer(Arc::clone(&store), move |r| tx.send(r).unwrap()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !store.ram.ready.load(std::sync::atomic::Ordering::Acquire) {
            assert!(
                std::time::Instant::now() < deadline,
                "cache restore timed out"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        let live = Live {
            store,
            writer,
            recipe,
        };
        let mut upload = vec![0xc7; extent];
        let ptr = upload.as_mut_ptr();
        let mut calls = 0;
        // SAFETY: all footprints fit the exclusive output with their row padding.
        let ok = unsafe {
            fill_with(&live, &layout, &input, FORMAT, &parts, ptr, extent, || {
                calls += 1;
                crate::texture::detile_into(&layout, &input, ptr, &parts)
            })
        };
        assert!(ok);
        // Both the cold fill and restored hit avoid a second detile.
        // A corrupt index still takes the independent original route.
        assert_eq!(calls, usize::from(pass == 2));
        assert!(
            upload == expected,
            "active blocks or padding changed on pass {pass}"
        );
        if pass == 0 {
            assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), Ok(()));
            assert_eq!(
                std::fs::metadata(root.join(format!("{id}.seg")))
                    .unwrap()
                    .len(),
                plan.len as u64
            );
        }
        drop(live);
        worker.join().unwrap();
        assert!(rx.try_recv().is_err());
        if pass == 1 {
            std::fs::write(root.join(format!("{id}.idx")), [0; 132]).unwrap();
        }
    }
    for f in [
        ".owner".to_string(),
        format!("{id}.seg"),
        format!("{id}.idx"),
    ] {
        std::fs::remove_file(root.join(f)).unwrap();
    }
    std::fs::remove_dir(root).unwrap();
}

// Deliberately isolated. This measures a CPU operation, not a game's frame time.
#[test]
#[ignore = "manual timing, run in release mode on a local NTFS volume"]
fn warm_cpu_probe() {
    use std::{hint::black_box, time::Instant};
    for width in [16u32, 32, 128, 512, 1024] {
        let name = format!("Absidian-CAV2-test-bench-{}-{width}", std::process::id());
        let root = os::local_base().unwrap().join(&name);
        assert!(!root.exists());
        let layout = Layout::new(&Desc {
            width,
            height: width,
            depth: 1,
            mips: 1,
            element_bytes: 16,
            block: 4,
            samples: 1,
            swizzle: Swizzle::SW_64KB_S,
            dimension: Dimension::Tex2d,
        })
        .unwrap();
        let input: Vec<u8> = (0..layout.size).map(|p| (p % 251) as u8).collect();
        let format = FORMAT;
        let pitch = width * 4;
        let extent = (width * width) as usize;
        let parts = [Part {
            mip: 0,
            slice: 0,
            rows: width / 4,
            footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: 0,
                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                    Format: DXGI_FORMAT_BC3_UNORM,
                    Width: width,
                    Height: width,
                    Depth: 1,
                    RowPitch: pitch,
                },
            },
        }];
        let recipe = [3; 32];
        let plan = qualify(&layout, &input, format, recipe).unwrap();
        let id = format!("{:02x}", plan.key[0]);
        let store = Arc::new(Store {
            disk: os::scratch(&name).unwrap(),
            serial: Mutex::new(()),
            ram: Default::default(),
        });
        let (tx, rx) = mpsc::channel();
        let (writer, worker) =
            spawn_writer(Arc::clone(&store), move |r| tx.send(r).unwrap()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !store.ram.ready.load(std::sync::atomic::Ordering::Acquire) {
            assert!(
                std::time::Instant::now() < deadline,
                "cache restore timed out"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        let live = Live {
            store,
            writer,
            recipe,
        };
        let mut baseline = vec![0; extent];
        let mut out = vec![0; extent];
        // SAFETY: single tightly packed mip; pitch * rows == extent.
        let ptr = baseline.as_mut_ptr();
        let miss = Instant::now();
        assert!(unsafe {
            fill_with(&live, &layout, &input, format, &parts, ptr, extent, || {
                layout
                    .detile(
                        &input,
                        0,
                        0,
                        std::slice::from_raw_parts_mut(ptr, extent),
                        pitch as usize,
                        extent,
                    )
                    .is_ok()
            })
        });
        let miss_ns = miss.elapsed().as_nanos();
        assert_eq!(rx.recv_timeout(Duration::from_secs(8)).unwrap(), Ok(()));
        let mut orig = vec![];
        let mut hit = vec![];
        for _ in 0..51 {
            let start = Instant::now();
            black_box(&layout)
                .detile(
                    black_box(&input),
                    0,
                    0,
                    black_box(&mut baseline),
                    pitch as usize,
                    extent,
                )
                .unwrap();
            orig.push(start.elapsed().as_nanos());
            let start = Instant::now();
            // SAFETY: single tightly packed mip; pitch * rows == extent.
            assert!(unsafe {
                fill_with(
                    &live,
                    &layout,
                    &input,
                    format,
                    &parts,
                    out.as_mut_ptr(),
                    extent,
                    || panic!("miss"),
                )
            });
            hit.push(start.elapsed().as_nanos());
            assert!(out == baseline);
        }
        let first_hit_ns = hit[0];
        orig.sort();
        hit.sort();
        println!(
            "BC3 {width} miss_ns={miss_ns} first_hit_ns={first_hit_ns} original_median_ns={} hit_median_ns={} original_p95_ns={} hit_p95_ns={}",
            orig[25], hit[25], orig[48], hit[48]
        );
        drop(live);
        worker.join().unwrap();
        for f in [
            ".owner".to_string(),
            format!("{id}.seg"),
            format!("{id}.idx"),
        ] {
            std::fs::remove_file(root.join(f)).unwrap();
        }
        std::fs::remove_dir(root).unwrap();
    }
}
