//! Owned private CAV2 for exact original-BCn detiler results, not an NTC decoder.
//! Adapted from Stervakim/Absidian 4810969 experiments/texture-cache-v2, 0009 and 0010.
//! SPDX-License-Identifier: GPL-3.0-or-later
use larp_formats::texture::{Dimension, Layout};
use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
};
pub(super) mod host_fill;
pub mod warm;
#[cfg(windows)]
#[path = "windows.rs"]
mod os;
mod record;
mod resident;

#[cfg(test)]
mod tests;

pub(super) const NAMESPACE: &str = "Absidian-TextureCache-v2";
pub(super) const OWNER: &[u8] = b"Absidian CAV2/owned detiled BCn/1\n";
pub(super) const LIMIT: usize = 4 * 1024 * 1024;
type Digest = [u8; 32];
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub(super) enum Stop {
    Off,
    Busy,
    Io,
    Unsafe,
    Corrupt,
    Occupied,
    Pressure,
}
impl Stop {
    #[cfg(windows)]
    pub(super) fn code(self) -> &'static str {
        match self {
            Self::Off => "disabled",
            Self::Busy => "busy",
            Self::Io => "io-failed",
            Self::Unsafe => "unsafe",
            Self::Corrupt => "invalid-entry",
            Self::Occupied => "slot-occupied",
            Self::Pressure => "budget-refused",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Used {
    Hit,
    Original,
    Rejected(Stop),
    Queued,
}
pub(super) struct Store {
    disk: os::Disk,
    serial: Mutex<()>,
    ram: resident::Resident,
}
#[derive(Clone, Copy)]
pub(super) struct TexturePlan {
    pub len: usize,
    pub key: Digest,
}

fn element(format: u32) -> Option<u32> {
    match format {
        70..=72 | 79..=81 => Some(8),
        73..=78 | 82..=84 | 94..=99 => Some(16),
        _ => None,
    }
}

/// Hash only initialized authored BC blocks in canonical level/row/column
/// order. No title addresses, padding, GPU handles or timestamps.
#[cfg(test)]
fn qualify(layout: &Layout, source: &[u8], format: u32, recipe: Digest) -> Option<TexturePlan> {
    prepare_rows(layout, source, format, recipe).map(|(plan, _)| plan)
}

pub(super) fn prepare_rows(
    layout: &Layout,
    source: &[u8],
    format: u32,
    recipe: Digest,
) -> Option<(TexturePlan, Vec<u8>)> {
    let d = layout.desc;
    if recipe == [0; 32]
        || element(format)? != d.element_bytes
        || d.block != 4
        || d.dimension != Dimension::Tex2d
        || d.depth != 1
        || d.samples != 1
        || layout.slices != 1
        || layout.thick
        || !(1..=16_384).contains(&d.width)
        || !(1..=16_384).contains(&d.height)
        || !(1..=32 - d.width.max(d.height).leading_zeros()).contains(&d.mips)
        || d.mips as usize != layout.mips.len()
        || layout.size > source.len() as u64
        || !layout.addressable()
    {
        return None;
    }
    let mut total = 0usize;
    for (i, m) in layout.mips.iter().enumerate() {
        if m.depth != 1
            || m.width != (d.width >> i).max(1).div_ceil(4)
            || m.height != (d.height >> i).max(1).div_ceil(4)
        {
            return None;
        }
        total = total.checked_add(
            (m.width as usize)
                .checked_mul(m.height as usize)?
                .checked_mul(d.element_bytes as usize)?,
        )?;
    }
    if !(1..=LIMIT).contains(&total) {
        return None;
    }
    let mut packed = Vec::new();
    packed.try_reserve_exact(total).ok()?;
    packed.resize(total, 0);
    let mut at = 0;
    let mut h =
        blake3::Hasher::new_derive_key("Absidian CAV2 canonical loaded BCn results 2026-12-16 v1");
    h.update(&recipe);
    for v in [
        format,
        d.width,
        d.height,
        d.mips,
        d.element_bytes,
        d.swizzle.0,
    ] {
        h.update(&v.to_le_bytes());
    }
    for (i, m) in layout.mips.iter().enumerate() {
        h.update(&(i as u32).to_le_bytes());
        h.update(&m.width.to_le_bytes());
        h.update(&m.height.to_le_bytes());
        // A single BLAKE3 update over the same active row-major bytes
        // preserves v1 keys and uses the existing vectorized detiler.
        let pitch = m.width as usize * d.element_bytes as usize;
        let size = pitch * m.height as usize;
        let mip = &mut packed[at..at + size];
        layout.detile(source, i as u32, 0, mip, pitch, size).ok()?;
        h.update(mip);
        at += size;
    }
    Some((
        TexturePlan {
            len: total,
            key: *h.finalize().as_bytes(),
        },
        packed,
    ))
}

pub(super) fn start(opt_in: bool, open: impl FnOnce() -> Result<os::Disk, Stop>) -> Result<Store, Stop> {
    if !opt_in {
        return Err(Stop::Off);
    }
    Ok(Store {
        disk: open()?,
        serial: Mutex::new(()),
        ram: Default::default(),
    })
}
impl Store {
    fn fetch_locked(&self, plan: &TexturePlan) -> Result<Option<Vec<u8>>, Stop> {
        let id = format!("{:02x}", plan.key[0]);
        let Some(index) = self.disk.read(&format!("{id}.idx"), record::INDEX)? else {
            return Ok(None);
        };
        let digest = record::checked_index(&index, &plan.key, plan.len)?;
        let bytes = self
            .disk
            .read(&format!("{id}.seg"), plan.len)?
            .ok_or(Stop::Corrupt)?;
        record::checked_payload(&index, &bytes, digest)?;
        Ok(Some(bytes))
    }
    fn lookup(&self, plan: &TexturePlan) -> Result<Option<Vec<u8>>, Stop> {
        let _in_process = self.serial.try_lock().map_err(|_| Stop::Busy)?;
        self.fetch_locked(plan)
    }
    fn put(&self, plan: &TexturePlan, bytes: &[u8]) -> Result<(), Stop> {
        // Only the background publisher (or an isolated contract test) calls this.
        let _in_process = self.serial.lock().map_err(|_| Stop::Io)?;
        if !self.disk.headroom() {
            return Err(Stop::Pressure);
        }
        if self.fetch_locked(plan)?.is_some() {
            return Err(Stop::Occupied);
        }
        let record = record::encode(&plan.key, bytes).ok_or(Stop::Corrupt)?;
        if bytes.len() != plan.len {
            return Err(Stop::Corrupt);
        }
        let id = format!("{:02x}", plan.key[0]);
        // Fixed slots cap our own data across restarts. No eviction or repair.
        self.disk
            .publish(&format!("{id}.seg.stage"), &format!("{id}.seg"), bytes)?;
        self.disk
            .publish(&format!("{id}.idx.stage"), &format!("{id}.idx"), &record)?;
        if self.fetch_locked(plan)?.as_deref() != Some(bytes) {
            return Err(Stop::Corrupt);
        }
        Ok(())
    }
}

/// No path, plan, or cache access when OFF. On a miss use the freshly
/// detiled rows from key generation, never a conflicting resident payload.
pub(super) fn render_with(
    cache: Option<&Store>,
    plan: impl FnOnce() -> Option<TexturePlan>,
    scatter: impl FnOnce(&[u8]) -> bool,
    origin: impl FnOnce() -> bool,
    prepared: impl FnOnce() -> Vec<u8>,
    commit: impl FnOnce(&Store, TexturePlan, Vec<u8>) -> Result<Used, Stop>,
) -> (bool, Used) {
    let Some(c) = cache else {
        return (origin(), Used::Original);
    };
    let Some(p) = plan() else {
        return (origin(), Used::Original);
    };
    match c.ram.lookup(&p) {
        Ok(Some(bytes)) => {
            if scatter(bytes) {
                (true, Used::Hit)
            } else {
                (origin(), Used::Rejected(Stop::Corrupt))
            }
        }
        miss @ (Ok(None) | Err(Stop::Busy | Stop::Occupied | Stop::Pressure)) => {
            let bytes = prepared();
            if bytes.len() != p.len || !scatter(&bytes) {
                return (origin(), Used::Rejected(Stop::Corrupt));
            }
            // The upload is complete even if the bounded writer is full.
            let status = match miss {
                Err(why) => Used::Rejected(why),
                Ok(_) => commit(c, p, bytes).unwrap_or_else(Used::Rejected),
            };
            (true, status)
        }
        Err(why) => (origin(), Used::Rejected(why)),
    }
}

pub(super) struct Writer(mpsc::SyncSender<(TexturePlan, Vec<u8>)>);
impl Writer {
    pub(super) fn try_submit(&self, plan: TexturePlan, bytes: Vec<u8>) -> Result<Used, Stop> {
        if bytes.len() != plan.len || !(1..=LIMIT).contains(&plan.len) {
            return Err(Stop::Corrupt);
        }
        self.0
            .try_send((plan, bytes))
            .map(|()| Used::Queued)
            .map_err(|e| match e {
                mpsc::TrySendError::Full(_) => Stop::Busy,
                mpsc::TrySendError::Disconnected(_) => Stop::Io,
            })
    }
}

/// At most 16 waiting payloads, with an 8 MiB total byte budget including the active write;
/// no title upload/GPU allocation, command, or fence retained by the writer.
pub(super) fn spawn_writer(
    store: Arc<Store>,
    receipt: impl Fn(Result<(), Stop>) + Send + 'static,
) -> Result<(Writer, thread::JoinHandle<()>), Stop> {
    let (request, input) = mpsc::sync_channel::<(TexturePlan, Vec<u8>)>(16);
    let worker = thread::Builder::new()
        .name("abcent-cav2-write".into())
        .spawn(move || {
            store.restore();
            while let Ok((plan, bytes)) = input.recv() {
                let result = store.publish(&plan, bytes);
                store.ram.finish(&plan);
                receipt(result);
            }
        })
        .map_err(|_| Stop::Io)?;
    Ok((Writer(request), worker))
}

#[cfg(windows)]
pub(super) fn local_cache(recipe: Digest) -> Result<Store, Stop> {
    start(true, || os::open_configured(recipe))
}

fn recipe(title: Digest) -> Digest {
    // Version the canonical, tightly packed 2D BCn row contract, not the
    // renderer sources. Bump this domain for an incompatible layout or
    // detiler change. prepare_rows also keys every active byte and mip.
    blake3::derive_key("Absidian CAV2 original BCn detile recipe 2", &title)
}