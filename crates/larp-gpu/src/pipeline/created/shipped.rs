//! A release may supply render state and hashes only. Reconstruct the
//! containers during the existing offline scan, never from the archive.
//! Adapted from VGLALALA/vodka-rdna's pipeline list for #263.
use super::*;
use std::fs::{self, File};
use std::path::PathBuf;

const LIST_LIMIT: u64 = 128 << 20;
const QUAD_LIMIT: u64 = 8 << 20;

fn bounded(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err(io::Error::other("invalid shipped pipeline file"));
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != metadata.len() {
        return Err(io::Error::other("shipped pipeline file changed"));
    }
    Ok(bytes)
}

// Publish only complete entries. A concurrent writer always keeps its files.
struct Staging(PathBuf);

impl Staging {
    fn new(dir: &Path, name: &str) -> io::Result<(Self, BufWriter<File>)> {
        let path = dir.join(format!(".{name}.{}.tmp", std::process::id()));
        let file = File::create_new(&path)?;
        Ok((Self(path), BufWriter::with_capacity(IO_BUFFER, file)))
    }

    fn publish(dir: &Path, name: &str, data: &[u8]) -> io::Result<()> {
        let (temp, mut out) = Self::new(dir, name)?;
        out.write_all(data)?;
        out.flush()?;
        drop(out);
        fs::hard_link(&temp.0, dir.join(name))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub struct ShippedPipelines {
    dir: PathBuf,
    records: Vec<u8>,
    quads: Option<Vec<u8>>,
    wanted: HashSet<String>,
    containers: BufWriter<File>,
    temp: Staging,
    count: usize,
}

impl ShippedPipelines {
    pub fn begin() -> Option<Self> {
        let exe = std::env::current_exe().ok()?;
        let source = exe.parent()?.join("pipelines-list");
        let dir = super::super::blobs::dir()?;
        match Self::open(&source, dir) {
            Ok(list) => list,
            Err(error) => {
                tracing::warn!(%error, "skipping shipped pipelines, keeping local cache");
                None
            }
        }
    }

    fn open(source: &Path, dir: &Path) -> io::Result<Option<Self>> {
        if !source.join(FILE).is_file() || dir.join(FILE).try_exists()? || dir.join(SHADERS_FILE).try_exists()? {
            return Ok(None);
        }
        let records = bounded(&source.join(FILE), LIST_LIMIT)?;
        let mut wanted = HashSet::new();
        let whole = read_records(records.as_slice(), TAG, |body| {
            let Some((shaders, stream)) = header(body) else { return false };
            if shaders.is_empty() || shaders.len() > STAGES.len() || stream.is_some_and(|s| Stream::decode(s).is_none()) {
                return false;
            }
            wanted.extend(shaders.into_iter().map(|(_, hash)| hash));
            wanted.len() <= 131_072
        })?;
        if whole != records.len() as u64 || wanted.is_empty() {
            return Err(io::Error::other("invalid shipped pipeline records"));
        }
        let quads = if source.join(QUADS_FILE).is_file() && !dir.join(QUADS_FILE).try_exists()? {
            let data = bounded(&source.join(QUADS_FILE), QUAD_LIMIT)?;
            let keys = std::str::from_utf8(&data).map_err(io::Error::other)?;
            if !keys.lines().all(|key| key.len() == 32 && key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))) {
                return Err(io::Error::other("invalid shipped quad keys"));
            }
            Some(data)
        } else {
            None
        };
        fs::create_dir_all(dir)?;
        let (temp, mut containers) = Staging::new(dir, SHADERS_FILE)?;
        containers.write_all(SHADERS_TAG)?;
        Ok(Some(Self { dir: dir.into(), records, quads, wanted, containers, temp, count: 0 }))
    }

    pub fn collect(&mut self, hash: blake3::Hash, bytes: &[u8]) -> io::Result<()> {
        if self.wanted.remove(&hash.to_hex()[..16]) {
            let len = u32::try_from(bytes.len()).map_err(io::Error::other)?;
            self.containers.write_all(&len.to_le_bytes())?;
            self.containers.write_all(bytes)?;
            self.count += 1;
        }
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<()> {
        if self.count == 0 || self.dir.join(FILE).try_exists()? {
            return Ok(());
        }
        self.containers.flush()?;
        drop(self.containers);
        fs::hard_link(&self.temp.0, self.dir.join(SHADERS_FILE))?;
        Staging::publish(&self.dir, FILE, &self.records)?;
        if let Some(keys) = self.quads {
            Staging::publish(&self.dir, QUADS_FILE, &keys)?;
        }
        tracing::info!(local = self.count, missing = self.wanted.len(), "adopted shipped pipeline list");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adopt_only_valid_lists_from_local_containers_and_never_clobber() -> io::Result<()> {
        let home = std::env::temp_dir().join(format!("absidian-shipped-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&home)?;
        let cache = home.join("cache");
        let from = home.join("pipelines-list");
        fs::create_dir(&from)?;
        let local = b"local shader";
        let hash = blake3::hash(local);
        let mut record = Record::new(false);
        record.count = 1;
        record.shaders.push(5);
        record.shaders.extend_from_slice(&u64::from_str_radix(&hash.to_hex()[..16], 16).unwrap().to_le_bytes());
        let mut bytes = TAG.to_vec();
        bytes.extend_from_slice(&(record.body().len() as u32).to_le_bytes());
        bytes.extend_from_slice(&record.body());
        fs::write(from.join(FILE), &bytes[..bytes.len() - 1])?;
        assert!(ShippedPipelines::open(&from, &cache).is_err());
        fs::write(from.join(FILE), &bytes)?;
        fs::write(from.join(SHADERS_FILE), b"foreign")?;
        fs::write(from.join(QUADS_FILE), b"not a key")?;
        assert!(ShippedPipelines::open(&from, &cache).is_err());
        let key = "a".repeat(32);
        fs::write(from.join(QUADS_FILE), &key)?;
        drop(ShippedPipelines::open(&from, &cache)?.unwrap());
        assert_eq!(fs::read_dir(&cache)?.count(), 0, "interrupted scan publishes nothing");
        let mut list = ShippedPipelines::open(&from, &cache)?.unwrap();
        list.collect(blake3::hash(b"unrelated"), b"unrelated")?;
        list.collect(hash, local)?;
        list.collect(hash, local)?;
        list.finish()?;
        assert_eq!(fs::read(cache.join(FILE))?, bytes);
        assert!(read_keys(&cache.join(QUADS_FILE)).contains(&key));
        let stored = fs::read(cache.join(SHADERS_FILE))?;
        assert_eq!(stored.len(), SHADERS_TAG.len() + 4 + local.len());
        assert!(stored.ends_with(local));
        fs::write(cache.join(FILE), b"learned")?;
        assert!(ShippedPipelines::open(&from, &cache)?.is_none());
        assert_eq!(fs::read(cache.join(FILE))?, b"learned");
        fs::remove_dir_all(home)
    }
}
