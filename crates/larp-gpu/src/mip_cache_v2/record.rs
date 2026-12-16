//! Same checked CAV2+ABDSV2 envelope; new scoped key domain.
use super::{Digest, LIMIT, Stop};
const OUTER: &[u8; 8] = b"CAV2\x01\0\0\0";
const INNER: &[u8; 8] = b"ABDSV2\x01\0";
pub(super) const INDEX: usize = 132;

pub(super) fn checked_index(bytes: &[u8], key: &Digest, len: usize) -> Result<Digest, Stop> {
    if bytes.len() != INDEX
        || &bytes[..8] != OUTER
        || &bytes[8..16] != INNER
        || bytes[16..48] == [0; 32]
        || bytes[48..56] != [0; 8]
        || sha(&bytes[8..100]).is_none_or(|d| bytes[100..] != d)
    {
        return Err(Stop::Corrupt);
    }
    let extent = u64::from_le_bytes(bytes[56..64].try_into().map_err(|_| Stop::Corrupt)?);
    let digest = bytes[64..96].try_into().map_err(|_| Stop::Corrupt)?;
    if digest == [0; 32] || !(1..=LIMIT as u64).contains(&extent) {
        return Err(Stop::Corrupt);
    }
    if bytes[16..48] != *key {
        return Err(Stop::Occupied);
    }
    if len as u64 != extent {
        return Err(Stop::Corrupt);
    }
    Ok(digest)
}
pub(super) fn checked_payload(index: &[u8], bytes: &[u8], digest: Digest) -> Result<(), Stop> {
    if index.len() != INDEX
        || index[96..100] != crc(bytes).to_le_bytes()
        || sha(bytes) != Some(digest)
    {
        Err(Stop::Corrupt)
    } else {
        Ok(())
    }
}
pub(super) fn encode(key: &Digest, data: &[u8]) -> Option<[u8; INDEX]> {
    if !(1..=LIMIT).contains(&data.len()) || key == &[0; 32] {
        return None;
    }
    let mut r = [0; INDEX];
    r[..8].copy_from_slice(OUTER);
    r[8..16].copy_from_slice(INNER);
    r[16..48].copy_from_slice(key);
    r[56..64].copy_from_slice(&(data.len() as u64).to_le_bytes());
    r[64..96].copy_from_slice(&sha(data)?);
    r[96..100].copy_from_slice(&crc(data).to_le_bytes());
    let hash = sha(&r[8..100])?;
    r[100..].copy_from_slice(&hash);
    Some(r)
}
fn crc(data: &[u8]) -> u32 {
    zlib_rs::crc32::crc32(0, data)
}

#[cfg(windows)]
fn sha(bytes: &[u8]) -> Option<Digest> {
    use std::{
        ffi::c_void,
        ptr::{null, null_mut},
    };
    type Handle = *mut c_void;
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptCreateHash(
            a: Handle,
            h: *mut Handle,
            obj: *mut u8,
            n: u32,
            secret: *const u8,
            s: u32,
            f: u32,
        ) -> i32;
        fn BCryptHashData(h: Handle, p: *const u8, n: u32, f: u32) -> i32;
        fn BCryptFinishHash(h: Handle, p: *mut u8, n: u32, f: u32) -> i32;
        fn BCryptDestroyHash(h: Handle) -> i32;
    }
    struct Hash(Handle);
    impl Drop for Hash {
        fn drop(&mut self) {
            unsafe { BCryptDestroyHash(self.0) };
        }
    }
    let mut h = null_mut();
    let n = u32::try_from(bytes.len()).ok()?;
    // The pinned Win32 lab's BCrypt SHA-256 pseudo-handle (bcrypt.h).
    if unsafe { BCryptCreateHash(65 as Handle, &mut h, null_mut(), 0, null(), 0, 0) } < 0
        || h.is_null()
    {
        return None;
    }
    let h = Hash(h);
    let mut out = [0; 32];
    if unsafe { BCryptHashData(h.0, bytes.as_ptr(), n, 0) } < 0
        || unsafe { BCryptFinishHash(h.0, out.as_mut_ptr(), 32, 0) } < 0
    {
        return None;
    }
    Some(out)
}
