use super::regular;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Counts {
    pub uncompressed: usize,
    pub packed: usize,
}

fn digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// The packer writes this marker only after successful decode and quality
// checks, and publishes it last. Count published pairs, not runtime hits.
fn has_pack(pack: &Path, key: &str) -> bool {
    let payload = pack.join(format!("{key}.ntc"));
    let marker = pack.join(format!("{key}.meta"));
    if !regular(&payload, false) || !regular(&marker, false)
        || !fs::metadata(payload).is_ok_and(|m| (1..=8 << 20).contains(&m.len()))
    {
        return false;
    }
    let mut meta = String::new();
    if !File::open(marker)
        .and_then(|f| f.take(4097).read_to_string(&mut meta))
        .is_ok_and(|n| n <= 4096)
    {
        return false;
    }
    let fields = meta.split_ascii_whitespace().collect::<Vec<_>>();
    matches!(fields.as_slice(), ["ANTC1", format, width, height, encoded, decoded, quality]
        if [format, width, height].iter().all(|s| s.parse::<u32>().is_ok_and(|v| v > 0))
            && digest(encoded) && digest(decoded)
            && quality.parse::<f32>().is_ok_and(|v| (35.0..=100.0).contains(&v)))
}

pub(super) fn scan(root: &Path) -> Option<Counts> {
    let mut incoming = HashSet::new();
    let mut packed = HashSet::new();
    for dir in [root.to_owned(), root.join("bulk")] {
        if !regular(&dir, true) {
            continue;
        }
        let inbox = dir.join("incoming");
        let pack = dir.join("pack");
        if regular(&inbox, true) {
            for entry in fs::read_dir(inbox).ok()? {
                let entry = entry.ok()?;
                let name = entry.file_name();
                if let Some(key) = name.to_str().and_then(|n| n.strip_suffix(".bc"))
                    && digest(key) && regular(&entry.path(), false)
                    && entry.metadata().is_ok_and(|m| m.len() > 0)
                {
                    incoming.insert(key.to_owned());
                }
            }
        }
        if regular(&pack, true) {
            for entry in fs::read_dir(&pack).ok()? {
                let name = entry.ok()?.file_name();
                if let Some(key) = name.to_str().and_then(|n| n.strip_suffix(".meta"))
                    && digest(key) && has_pack(&pack, key)
                {
                    packed.insert(key.to_owned());
                }
            }
        }
    }
    Some(Counts {
        uncompressed: incoming.difference(&packed).count(),
        packed: packed.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_distinct_captures_and_only_complete_packs() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for dir in ["incoming", "pack", "bulk/incoming", "bulk/pack"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let c = "c".repeat(64);
        for (dir, key) in [("incoming", &a), ("bulk/incoming", &a), ("incoming", &b)] {
            fs::write(root.join(dir).join(format!("{key}.bc")), b"sample").unwrap();
        }
        fs::write(root.join(format!("pack/{b}.ntc")), b"unpublished").unwrap();
        fs::write(root.join(format!("pack/{b}.meta")), b"torn").unwrap();
        let marker = format!("ANTC1 71 512 512 {a} {b} 45.0");
        for (dir, key) in [("bulk/pack", &a), ("pack", &a), ("pack", &c)] {
            fs::write(root.join(dir).join(format!("{key}.ntc")), b"encoded").unwrap();
            fs::write(root.join(dir).join(format!("{key}.meta")), &marker).unwrap();
        }
        assert_eq!(scan(root), Some(Counts { uncompressed: 1, packed: 2 }));
    }
}
