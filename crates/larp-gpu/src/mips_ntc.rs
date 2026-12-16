//! Ready BCn rows for a single streamed subresource. No upload pointer
//! escapes the caller. A miss takes the normal GPU or CPU detile path.
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::sync::Arc;

use larp_formats::texture::{Dimension, Layout};
use windows::Win32::Graphics::Direct3D12::D3D12_SUBRESOURCE_FOOTPRINT;
use windows::Win32::Graphics::Dxgi::Common::*;

#[derive(Clone, Copy)]
struct Rows {
    row_bytes: usize,
    pitch: usize,
    len: usize,
}

impl Rows {
    fn check(
        layout: &Layout,
        mip: u32,
        source_len: usize,
        f: D3D12_SUBRESOURCE_FOOTPRINT,
        n: u64,
    ) -> Option<Self> {
        let d = layout.desc;
        let m = layout.mips.get(mip as usize)?;
        if d.dimension != Dimension::Tex2d
            || d.depth != 1
            || d.samples != 1
            || d.block != 4
            || layout.slices != 1
            || layout.thick
            || !layout.addressable()
            || m.tail.is_some()
            || m.depth != 1
            || f.Depth != 1
            || m.width == 0
            || m.height == 0
            || f.Width.div_ceil(4) != m.width
            || f.Height.div_ceil(4) != m.height
            || m.pitch < m.width
            || m.rows < m.height
        {
            return None;
        }
        let block_bytes = match f.Format {
            DXGI_FORMAT_BC1_TYPELESS
            | DXGI_FORMAT_BC1_UNORM
            | DXGI_FORMAT_BC1_UNORM_SRGB
            | DXGI_FORMAT_BC4_TYPELESS
            | DXGI_FORMAT_BC4_UNORM => 8,
            DXGI_FORMAT_BC3_TYPELESS
            | DXGI_FORMAT_BC3_UNORM
            | DXGI_FORMAT_BC3_UNORM_SRGB
            | DXGI_FORMAT_BC5_TYPELESS
            | DXGI_FORMAT_BC5_UNORM
            | DXGI_FORMAT_BC7_TYPELESS
            | DXGI_FORMAT_BC7_UNORM
            | DXGI_FORMAT_BC7_UNORM_SRGB => 16,
            _ => return None,
        };
        let tiled = u64::from(m.pitch)
            .checked_mul(u64::from(m.rows))?
            .checked_mul(u64::from(block_bytes))?;
        let row_bytes = (m.width as usize).checked_mul(block_bytes as usize)?;
        let rows = m.height as usize;
        let pitch = f.RowPitch as usize;
        // GetCopyableFootprints can omit the padding after the last row.
        let end = (rows - 1).checked_mul(pitch)?.checked_add(row_bytes)?;
        if block_bytes != d.element_bytes
            || tiled != source_len as u64
            || row_bytes > pitch
            || end > isize::MAX as usize
            || end as u64 > n
        {
            return None;
        }
        Some(Self {
            row_bytes,
            pitch,
            len: rows.checked_mul(row_bytes)?,
        })
    }

    fn capture(&self, layout: &Layout, mip: u32, source: &[u8], dst: &mut [u8]) -> bool {
        if dst.len() != self.len {
            return false;
        }
        // source starts at this level, even for an offset read from a
        // shifted layout. Retain the original swizzle and padded geometry.
        let mut local = layout.clone();
        local.mips[mip as usize].offset = 0;
        local.size = source.len() as u64;
        local.slice_size = local.size;
        local
            .detile(source, mip, 0, dst, self.row_bytes, self.len)
            .is_ok()
    }

    fn ready(self, blocks: Arc<[u8]>) -> Option<Ready> {
        (blocks.len() == self.len).then_some(Ready { rows: self, blocks })
    }
}

pub(super) struct Ready {
    rows: Rows,
    blocks: Arc<[u8]>,
}

impl Ready {
    pub(super) fn len(&self) -> usize {
        self.blocks.len()
    }

    /// # Safety
    /// dst points at the beginning of the checked D3D12 subresource
    /// footprint, writable for its reserved byte count and not aliasing blocks.
    pub(super) unsafe fn copy_into(&self, dst: *mut u8) {
        for (i, row) in self.blocks.chunks_exact(self.rows.row_bytes).enumerate() {
            // SAFETY: Rows::check proved the last row fits, and ready
            // requires exactly the expected number of complete rows.
            unsafe {
                std::ptr::copy_nonoverlapping(row.as_ptr(), dst.add(i * self.rows.pitch), row.len())
            };
        }
    }
}

pub(super) fn request(
    layout: &Layout,
    mip: u32,
    source: &[u8],
    f: D3D12_SUBRESOURCE_FOOTPRINT,
    n: u64,
) -> Option<Ready> {
    let rows = Rows::check(layout, mip, source.len(), f, n)?;
    let d = layout.desc;
    let m = &layout.mips[mip as usize];
    // Only the addressing of this single, non-tail slice matters. Neither
    // the file offset nor the upload destination pitch is part of its key.
    let layout_id = [
        u64::from(d.swizzle.0),
        u64::from(d.element_bytes),
        u64::from(d.block),
        layout.alignment,
        u64::from(layout.block[0]),
        u64::from(layout.block[1]),
        u64::from(layout.block[2]),
        u64::from(m.width),
        u64::from(m.height),
        u64::from(m.pitch),
        u64::from(m.rows),
        u64::from(m.depth_pitch),
    ];
    let blocks = crate::ntc::request(f.Format.0, f.Width, f.Height, source, &layout_id, || {
        let local = layout.clone();
        move |bytes: &[u8], dst: &mut [u8]| rows.capture(&local, mip, bytes, dst)
    })?;
    rows.ready(blocks)
}

/// Run the streaming route against a 1024x1024 BC4 ramp without reading game
/// data. The upload models D3D12's last row without any trailing padding.
pub(crate) fn exercise(collect: bool) -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    use larp_formats::texture::{Desc, Swizzle};

    const WIDTH: usize = 256;
    const ROW: usize = WIDTH * 8;
    const PITCH: usize = ROW + 256;
    const N: usize = (WIDTH - 1) * PITCH + ROW;
    let layout = Layout::new(&Desc {
        dimension: Dimension::Tex2d,
        width: 1024,
        height: 1024,
        depth: 1,
        mips: 1,
        element_bytes: 8,
        block: 4,
        samples: 1,
        swizzle: Swizzle::SW_64KB_S,
    })
    .map_err(|e| anyhow::anyhow!("BC4 fixture layout: {e:?}"))?;
    let f = D3D12_SUBRESOURCE_FOOTPRINT {
        Format: DXGI_FORMAT_BC4_UNORM,
        Width: 1024,
        Height: 1024,
        Depth: 1,
        RowPitch: PITCH as u32,
    };
    let mut tight = vec![0; ROW * WIDTH];
    for (i, block) in tight.chunks_exact_mut(8).enumerate() {
        // Indices are zero, so every pixel in a BC4 block uses endpoint 0.
        block[0] = ((i / WIDTH + i % WIDTH) / 2) as u8;
    }
    let mut tiled = vec![0; layout.size as usize];
    layout
        .tile(&mut tiled, 0, 0, &tight, ROW, tight.len())
        .map_err(|e| anyhow::anyhow!("BC4 fixture tiling: {e:?}"))?;
    let (begin, end) = super::place(&layout, 0, 0);
    let source = &mut tiled[begin as usize..end as usize];
    let rows = Rows::check(&layout, 0, source.len(), f, N as u64).context("BC4 footprint")?;
    let mut original = vec![0; tight.len()];
    ensure!(
        rows.capture(&layout, 0, source, &mut original) && original == tight,
        "BC4 source changed"
    );
    let result = request(&layout, 0, source, f, N as u64);
    if collect {
        ensure!(result.is_none(), "collection replaced the original");
        return Ok(());
    }
    let ready = result.context("no validated BC4 ramp, retaining original")?;
    let mut upload = vec![0xad; N + 2];
    // SAFETY: N checked bytes strictly between the two guard bytes.
    unsafe { ready.copy_into(upload.as_mut_ptr().add(1)) };
    ensure!(upload[0] == 0xad && upload[N + 1] == 0xad, "upload overrun");
    for (dst, src) in upload[1..=N]
        .chunks(PITCH)
        .zip(ready.blocks.chunks_exact(ROW))
    {
        ensure!(&dst[..ROW] == src, "decoded row mismatch");
        ensure!(
            dst[ROW..].iter().all(|&b| b == 0xad),
            "upload padding changed"
        );
    }
    ensure!(ready.len() == tight.len(), "wrong output size");
    crate::ntc::published(ready.len());
    let wrong = D3D12_SUBRESOURCE_FOOTPRINT {
        Format: DXGI_FORMAT_BC1_UNORM,
        ..f
    };
    ensure!(
        request(&layout, 0, source, wrong, N as u64).is_none(),
        "format collision"
    );
    source[0] ^= 1;
    ensure!(
        request(&layout, 0, source, f, N as u64).is_none(),
        "source collision"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use larp_formats::texture::{Desc, Swizzle};

    fn image() -> Layout {
        Layout::new(&Desc {
            dimension: Dimension::Tex2d,
            width: 1040,
            height: 1028,
            depth: 1,
            mips: 4,
            element_bytes: 16,
            block: 4,
            samples: 1,
            swizzle: Swizzle::SW_64KB_S,
        })
        .unwrap()
    }

    fn footprint() -> D3D12_SUBRESOURCE_FOOTPRINT {
        D3D12_SUBRESOURCE_FOOTPRINT {
            Format: DXGI_FORMAT_BC7_UNORM_SRGB,
            Width: 520,
            Height: 514,
            Depth: 1,
            RowPitch: 2304,
        }
    }

    #[test]
    fn capture_rebases_the_selected_mip_and_keeps_upload_padding_untouched() {
        let layout = image();
        let f = footprint();
        let (start, end) = super::super::place(&layout, 1, 0);
        assert!(start > 0);
        let mut all = vec![0; layout.size as usize];
        let stride = 130 * 16;
        let tight: Vec<u8> = (0..129 * stride).map(|i| (i % 251) as u8).collect();
        layout
            .tile(&mut all, 1, 0, &tight, stride, tight.len())
            .unwrap();
        let source = &all[start as usize..end as usize];
        let n = 128 * f.RowPitch as usize + stride;
        let rows = Rows::check(&layout, 1, source.len(), f, n as u64).unwrap();
        let mut got = vec![0; tight.len()];
        assert!(!rows.capture(&layout, 1, source, &mut got[1..]));
        assert!(rows.capture(&layout, 1, source, &mut got));
        assert_eq!(got, tight);
        let ready = rows.ready(got.into()).unwrap();
        let mut upload = vec![0xff; n + 2];
        // SAFETY: n validated bytes between the sentinels.
        unsafe { ready.copy_into(upload.as_mut_ptr().add(1)) };
        assert_eq!((upload[0], upload[n + 1]), (0xff, 0xff));
        for (row, want) in upload[1..=n]
            .chunks(f.RowPitch as usize)
            .zip(tight.chunks_exact(stride))
        {
            assert_eq!(&row[..stride], want);
            assert!(row[stride..].iter().all(|&b| b == 0xff));
        }
    }

    #[test]
    fn invalid_source_output_or_footprint_leaves_the_original_route() {
        let layout = image();
        let f = footprint();
        let (start, end) = super::super::place(&layout, 1, 0);
        let size = (end - start) as usize;
        let n = 128 * u64::from(f.RowPitch) + 130 * 16;
        assert!(Rows::check(&layout, 1, size, f, n - 1).is_none());
        assert!(Rows::check(&layout, 1, size - 1, f, n).is_none());
        for invalid in [
            D3D12_SUBRESOURCE_FOOTPRINT {
                Format: DXGI_FORMAT_BC1_UNORM,
                ..f
            },
            D3D12_SUBRESOURCE_FOOTPRINT {
                Format: DXGI_FORMAT_BC5_SNORM,
                ..f
            },
            D3D12_SUBRESOURCE_FOOTPRINT { Width: 516, ..f },
            D3D12_SUBRESOURCE_FOOTPRINT { Depth: 2, ..f },
            D3D12_SUBRESOURCE_FOOTPRINT {
                RowPitch: 2048,
                ..f
            },
        ] {
            assert!(Rows::check(&layout, 1, size, invalid, n).is_none());
        }
        let array = Layout::new(&Desc {
            depth: 2,
            ..layout.desc
        })
        .unwrap();
        assert!(Rows::check(&array, 1, size, f, n).is_none());
        for wrong in [129 * 130 * 16 - 1, 129 * 130 * 16 + 1] {
            let rows = Rows::check(&layout, 1, size, f, n).unwrap();
            assert!(rows.ready(vec![0; wrong].into()).is_none());
        }
    }
}
