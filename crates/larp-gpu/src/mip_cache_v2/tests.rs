use super::*;

#[test]
fn sha_and_crc_integrity() {
    let input = b"123456789";
    let header = record::encode(&[1; 32], input).unwrap();
    assert_eq!(header[96..100], 0xcbf43926u32.to_le_bytes());
    let digest = record::checked_index(&header, &[1; 32], input.len()).unwrap();
    assert_eq!(record::checked_payload(&header, input, digest), Ok(()));
    assert_eq!(
        record::checked_payload(&header, b"wrong", digest),
        Err(Stop::Corrupt)
    );
    assert_eq!(
        record::checked_index(&header, &[2; 32], input.len()),
        Err(Stop::Occupied)
    );
}

#[test]
fn windows_storage_reopens_and_refuses_corruption() {
    let name = format!(
        "Absidian-CAV2-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let root = os::local_base()
        .expect("requires non-elevated Windows account")
        .join(&name);
    assert!(!root.exists());
    let open = || Store {
        disk: os::scratch(&name).unwrap(),
        serial: Mutex::new(()),
        ram: Default::default(),
    };
    let plan = TexturePlan {
        key: [0xab; 32],
        len: 128,
    };
    let bytes = [0x2a; 128];
    {
        let s = open();
        assert!(matches!(os::scratch(&name), Err(Stop::Busy)));
        assert_eq!(s.lookup(&plan), Ok(None));
        s.put(&plan, &bytes).unwrap();
        s.restore();
        let mut other = plan;
        other.key[1] ^= 1;
        let fresh = vec![0x31; plan.len];
        let mut upload = Vec::new();
        let result = render_with(
            Some(&s),
            || Some(other),
            |src| {
                upload.extend_from_slice(src);
                true
            },
            || panic!("duplicate detile on collision"),
            || fresh.clone(),
            |_, _, _| panic!("overwriting occupied slot"),
        );
        assert_eq!(result, (true, Used::Rejected(Stop::Occupied)));
        assert_eq!(upload, fresh);
        let invalid = render_with(
            Some(&s),
            || Some(other),
            |_| panic!("short buffer reached upload"),
            || true,
            || vec![0; plan.len - 1],
            |_, _, _| panic!("queued invalid rows"),
        );
        assert_eq!(invalid, (true, Used::Rejected(Stop::Corrupt)));
    }
    {
        let s = open();
        assert_eq!(s.lookup(&plan).unwrap().unwrap(), bytes);
        let mut other = TexturePlan {
            key: plan.key,
            len: plan.len,
        };
        other.key[1] = 0;
        assert_eq!(s.lookup(&other), Err(Stop::Occupied));
        let guard = s.serial.lock().unwrap();
        assert_eq!(s.lookup(&plan), Err(Stop::Busy));
        drop(guard);
        std::fs::write(root.join("ab.seg"), [0x01; 128]).unwrap();
        assert_eq!(s.lookup(&plan), Err(Stop::Corrupt));
    }
    for f in [".owner", "ab.seg", "ab.idx"] {
        std::fs::remove_file(root.join(f)).unwrap();
    }
    std::fs::remove_dir(root).unwrap();
}

#[test]
fn disabled_never_opens_storage_and_never_qualifies() {
    assert!(matches!(
        start(false, || panic!("opened while disabled")),
        Err(Stop::Off)
    ));
    let (ok, status) = render_with(
        None,
        || panic!("hashed while disabled"),
        |_| panic!("scattered"),
        || true,
        || panic!("gathered"),
        |_, _, _| panic!("queued"),
    );
    assert!(ok);
    assert_eq!(status, Used::Original);
}

#[test]
fn saturated_or_closed_writer_never_waits() {
    let (tx, rx) = mpsc::sync_channel(2);
    let w = Writer(tx);
    let send = || {
        w.try_submit(
            TexturePlan {
                key: [2; 32],
                len: 3,
            },
            vec![1, 2, 3],
        )
    };
    assert_eq!(send(), Ok(Used::Queued));
    assert_eq!(send(), Ok(Used::Queued));
    assert_eq!(send(), Err(Stop::Busy));
    drop(rx);
    assert_eq!(send(), Err(Stop::Io));
}

#[test]
fn old_occupied_bucket_cannot_block_a_different_recipe_or_title() {
    let root = std::env::temp_dir().join(format!(
        "Absidian-CAV2-test-scope-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let a = os::namespace_for(recipe([1; 32]));
    let b = os::namespace_for(recipe([2; 32]));
    assert_ne!(a, b);
    assert_ne!(a, NAMESPACE);
    let open = |name| start(true, || os::open_scoped(&root, name)).unwrap();
    let old = TexturePlan { key: [7; 32], len: 8 };
    let mut new = old;
    new.key[1] = 9;
    open(NAMESPACE).put(&old, &[1; 8]).unwrap();
    assert_eq!(open(NAMESPACE).lookup(&new), Err(Stop::Occupied));
    {
        let store = open(&a);
        store.restore();
        assert_eq!(store.ram.lookup(&new), Ok(None));
        store.publish(&new, vec![2; 8]).unwrap();
        assert_eq!(store.ram.lookup(&new), Ok(Some([2; 8].as_slice())));
        assert!(matches!(os::open_scoped(&root, &a), Err(Stop::Busy)));
    }
    {
        let restored = open(&a);
        restored.restore();
        assert_eq!(restored.ram.lookup(&new), Ok(Some([2; 8].as_slice())));
        assert!(restored.ram.take_restored_hit(&new));
        assert_eq!(open(&b).lookup(&new), Ok(None));
    }
    assert_eq!(open(NAMESPACE).lookup(&old).unwrap(), Some(vec![1; 8]));
    for dir in [NAMESPACE, &a, &b] {
        let path = root.join(dir);
        if dir != b {
            std::fs::remove_file(path.join("07.idx")).unwrap();
            std::fs::remove_file(path.join("07.seg")).unwrap();
        }
        std::fs::remove_file(path.join(".owner")).unwrap();
        std::fs::remove_dir(path).unwrap();
    }
    std::fs::remove_dir(root).unwrap();
}