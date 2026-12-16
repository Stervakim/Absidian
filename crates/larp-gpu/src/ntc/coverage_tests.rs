use super::*;

#[test]
fn respects_hud_preference_and_bcn_fallback() {
    assert_eq!(requested(None, Some("off")), None);
    assert_eq!(requested(None, Some("collect")), Some(true));
    assert_eq!(requested(Some("0"), Some("on")), Some(false));
    assert_eq!(requested(Some("1"), Some("off")), Some(true));
}

fn sample() -> Catalog {
    let mut c = Catalog::default();
    c.add(archive_table::Table {
        chunks: (0..4)
            .map(|i| archive_table::Chunk {
                offset: 512 + i * 256,
                pad: 0,
                page: i as u32,
                codec: 6,
            })
            .collect(),
        records: vec![(0, 0, 0, 0, 0), (2, 0, 0, 0, 0)],
    })
    .unwrap();
    c.dst.insert((1, 2, 3), 0);
    c
}

fn fixture(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "coverage-{}-{name}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    root
}

#[test]
fn seed_requires_local_sources_and_deduplicates_mips() -> Result<()> {
    let root = fixture("seed");
    let inbox = root.join("bulk/incoming");
    fs::create_dir_all(&inbox)?;
    let names = HashMap::from([("a.ttpf".to_owned(), 0)]);
    let id = blake3::hash(b"one");
    let missing = blake3::hash(b"two");
    let src = inbox.join(format!("{id}.bc"));
    fs::write(&src, b"one")?;
    fs::write(
        root.join("textures-v1.tsv"),
        format!(
            "ANTCINDEX1\tgame\tv1\n{id}\t{id}\tA.ttpf\t512\t256\n{missing}\t{id}\ta.ttpf\t1024\t256\n"
        ),
    )?;
    let mut c = sample();
    c.seed(&root, "other", &names)?;
    c.mark(0, 512, 255, None);
    c.mark(0, 513, 256, None);
    assert_eq!(c.counts.covered, 0);
    c.seed(&root, "game", &names)?;
    c.mark(0, 512, 256, None);
    assert_eq!((c.counts.covered, c.counts.complete), (1, 0));
    c.counts.publish(&root)?;
    c.mark(0, 768, 256, None);
    c.mark(0, 1024, 256, None);
    assert_eq!(
        c.counts,
        Counts {
            total: 2,
            covered: 2,
            complete: 2,
            archives: 1
        }
    );
    c.counts.publish(&root)?;
    assert_eq!(fs::read_to_string(root.join(SNAPSHOT))?, c.counts.json());
    fs::remove_file(src)?;
    fs::remove_file(root.join(SNAPSHOT))?;
    fs::remove_file(root.join("textures-v1.tsv"))?;
    fs::remove_dir(inbox)?;
    fs::remove_dir(root.join("bulk"))?;
    fs::remove_dir(root)?;
    Ok(())
}

#[test]
fn tail_retries_partial_records_and_rejects_bad_metadata() -> Result<()> {
    let root = fixture("tail");
    let mut c = sample();
    let mut row = [0; RECORD];
    for (at, value) in [
        (0, 1u32),
        (8, 2),
        (16, 3),
        (24, 512),
        (32, 256),
        (40, 64),
        (44, 12),
        (48, 48),
        (56, 1),
        (60, 64),
    ] {
        row[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    let crc = zlib_rs::crc32::crc32(0, &row[..68]);
    c.record(&row, 169);
    row[68..].copy_from_slice(&crc.to_le_bytes());
    c.record(&row, 168);
    let mut stale = row;
    stale[44] = 2;
    let checksum = zlib_rs::crc32::crc32(0, &stale[..68]);
    stale[68..].copy_from_slice(&checksum.to_le_bytes());
    c.record(&stale, 169);
    c.dst.clear();
    c.record(&row, 169);
    c.dst.insert((1, 2, 3), 0);
    let mut tail = Tail::default();
    let mut data = [0; 169];
    data[..16].copy_from_slice(MAGIC);
    let index = root.join("index.bin");
    fs::write(root.join("data.bin"), data)?;
    fs::write(&index, [&data[..48], &row[..60]].concat())?;
    tail.poll(&root, &mut c)?;
    assert_eq!(c.counts.covered, 0);
    fs::OpenOptions::new()
        .append(true)
        .open(&index)?
        .write_all(&row[60..])?;
    tail.poll(&root, &mut c)?;
    tail.poll(&root, &mut c)?;
    assert_eq!((c.counts.covered, c.counts.complete), (1, 0));
    fs::write(&index, &data[..48])?;
    assert!(tail.poll(&root, &mut c).is_err());
    fs::remove_file(index)?;
    fs::remove_file(root.join("data.bin"))?;
    fs::remove_dir(root)?;
    Ok(())
}
