// SPDX-License-Identifier: GPL-3.0-or-later
#[path = "build_gate.rs"]
mod gate;
use std::path::Path;

#[test]
fn build_gate_is_off_by_default_and_msabi_win64_only() {
    assert_eq!(gate::selected(false, "linux", "gnu", "x86_64"), Ok(false));
    assert_eq!(gate::selected(false, "windows", "msvc", "x86_64"), Ok(false));
    assert_eq!(gate::selected(true, "windows", "msvc", "x86_64"), Ok(true));
    for (os,abi,cpu) in [("linux","gnu","x86_64"),("windows","gnu","x86_64"),("windows","msvc","aarch64")] {
       assert!(gate::selected(true,os,abi,cpu).is_err());
    }
}

#[test]
fn build_gate_accepts_exact_reviewed_headers_never_redirects_or_unknown_bytes() {
    let source=Path::new(env!("ABCENT_TEST_OWNED_NTC_HEADERS"));
    let headers=gate::checked_headers(source).unwrap();
    assert_eq!(headers.len(),4);
    assert!(headers.iter().any(|(name,_)|*name=="libntc/shaders/Bindings.h"));
    assert!(gate::checked_headers(Path::new(".")).is_err());
    let root=std::env::temp_dir().join(format!("abcent-build-gate-tests-{}",std::process::id()));
    std::fs::create_dir(&root).unwrap();
    std::fs::create_dir(root.join("libntc")).unwrap();
    let mut edited=headers[0].1.clone();
    edited[100]^=1;
    std::fs::write(root.join("libntc/ntc.h"),edited).unwrap();
    assert_eq!(gate::checked_headers(&root).unwrap_err(),"NTC620 header hash mismatch");
    #[cfg(unix)]
    {
        std::fs::remove_file(root.join("libntc/ntc.h")).unwrap();
        std::os::unix::fs::symlink(source.join("libntc/ntc.h"),root.join("libntc/ntc.h")).unwrap();
        assert_eq!(gate::checked_headers(&root).unwrap_err(),"NTC620 headers missing or redirected");
    }
    std::fs::remove_dir_all(&root).unwrap();
}
