// SPDX-License-Identifier: GPL-3.0-or-later
use std::{fs, io::Read, path::{Component, Path}};

// RTXNTC-Library a8dca629c51708273560c08e9df771a496e49011; only build input pins.
const PINS: [(&str, u64, &str); 4] = [
    ("libntc/ntc.h", 57629, "667eb07ef8c44fbbdffe41b5fdb2dfd88de79b02f1f6cc441c81dd8b66eb53d9"),
    ("libntc/wrappers.h", 4905, "4f49e1d4f8ee23f87acf74678ac2074c2e75d95cc0e4766388f7f71a2973cafa"),
    ("libntc/shaders/Bindings.h", 2193, "b7a3cbf62b0707c3814670ce3d3fc216e4cbddd585d074b7638101d6a00f7e77"),
    ("libntc/shaders/InferenceConstants.h", 3025, "568649e770f2d1a001830c191f6131d044457ab7b57f571bfdf012fa7bdcbc02"),
];

pub fn selected(feature: bool, os: &str, abi: &str, arch: &str) -> Result<bool, &'static str> {
    if !feature { return Ok(false); }
    if (os, abi, arch) != ("windows", "msvc", "x86_64") {
        return Err("NTC620 private ABI needs x86_64-pc-windows-msvc");
    }
    Ok(true)
}

fn ordinary(p: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(p) else { return false; };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 { return false; }
    }
    !meta.file_type().is_symlink()
}

pub fn checked_headers(root: &Path) -> Result<Vec<(&'static str, Vec<u8>)>, &'static str> {
    if !root.is_absolute() || root.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("NTC620 headers need an absolute private root");
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        if !matches!(root.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))) {
            return Err("NTC620 headers need a local drive");
        }
    }
    let mut checked = Vec::new();
    for (name, len, digest) in PINS {
        let path = root.join(name);
        if !path.ancestors().all(ordinary) { return Err("NTC620 headers missing or redirected"); }
        let file = fs::File::open(&path).map_err(|_| "NTC620 header unavailable")?;
        if !file.metadata().is_ok_and(|m| m.is_file() && m.len() == len) {
            return Err("NTC620 header size");
        }
        let mut bytes = Vec::new();
        file.take(len + 1).read_to_end(&mut bytes).map_err(|_| "NTC620 header read")?;
        if bytes.len() as u64 != len || blake3::hash(&bytes).to_hex().as_str() != digest {
            return Err("NTC620 header hash mismatch");
        }
        checked.push((name, bytes));
    }
    Ok(checked)
}
