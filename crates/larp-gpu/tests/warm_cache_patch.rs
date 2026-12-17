//! Build-time pipeline key and read-only coverage contract tested on CPU.
use std::{fs, path::Path};
#[path = "../src/pipeline/coverage.rs"] mod coverage;
#[allow(dead_code)]
#[path = "../warm_sources.rs"] mod warm_sources;
fn temp() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("abs-warm-{}-{}",std::process::id(),std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()));
    fs::create_dir(&dir).unwrap();dir
}
#[test]
fn route_counts_are_bounded_ordered_and_never_treat_presence_as_integrity() {
    let dir=temp();let id="0123456789abcdef0123456789abcdef";
    fs::create_dir(dir.join("01")).unwrap();
    let fp=dir.join("01").join(&id[2..]);
    fn blob(payload:&[u8])->Vec<u8> { [b"VICBLOB1".as_slice(),&(payload.len() as u64).to_le_bytes(), &blake3::hash(payload).as_bytes()[..16],payload].concat() }
    let good=blob(b"pso");fs::write(&fp,&good).unwrap();
    let probe=||coverage::probe(&dir,id,&mut 4096);
    assert_eq!(probe(),coverage::Status::Verified);
    let mut budget=1;assert_eq!(coverage::probe(&dir,id,&mut budget),coverage::Status::Deferred);
    let before=fs::read(&fp).unwrap();assert_eq!(before,good);
    let mut bad=good.clone();*bad.last_mut().unwrap()^=1;fs::write(&fp,&bad).unwrap();
    assert_eq!(probe(),coverage::Status::Damaged);assert_eq!(fs::read(&fp).unwrap(),bad);
    fs::remove_file(fp).unwrap();assert_eq!(probe(),coverage::Status::Missing);
    assert_eq!(coverage::probe(&dir,"../escape",&mut 4096),coverage::Status::Damaged);
    fs::remove_dir_all(dir).unwrap();
}
#[test]
fn source_identity_includes_new_files_contents_and_relative_names_but_not_absolute_paths() {
    let a=temp();let b=temp();
    fn feed(dir:&Path)->[u8;32] { let mut h=blake3::Hasher::new();warm_sources::inputs(&mut h,dir, &["src"]).unwrap(); *h.finalize().as_bytes() }
    for root in [&a,&b] {fs::create_dir(root.join("src")).unwrap();fs::write(root.join("src/x.rs"),b"abc").unwrap();}
    let initial=feed(&a);assert_eq!(initial,feed(&b));
    fs::write(a.join("src/y.rs"),b"d").unwrap();assert_ne!(initial,feed(&a));
    fs::remove_file(a.join("src/y.rs")).unwrap();fs::rename(a.join("src/x.rs"),a.join("src/z.rs")).unwrap();assert_ne!(initial,feed(&a));
    fs::rename(a.join("src/z.rs"),a.join("src/x.rs")).unwrap();fs::write(a.join("src/x.rs"),b"abd").unwrap();assert_ne!(initial,feed(&a));
    fs::remove_dir_all(a).unwrap();fs::remove_dir_all(b).unwrap();
}

#[test]
fn build_recipe_rejects_unreviewed_flags_and_partial_search_paths() {
    let a="-C\u{1f}target-cpu=x86-64-v3";
    assert!(warm_sources::released_flags(a));
    assert!(warm_sources::released_flags(&format!("{a}\u{1f}-L\u{1f}native=/verified/dir")));
    for extra in ["\u{1f}-L","\u{1f}-L\u{1f}native=", "\u{1f}--cfg\u{1f}unknown", "\u{1f}-C\u{1f}link-arg=x"] {
        assert!(!warm_sources::released_flags(&format!("{a}{extra}")));
    }
}
