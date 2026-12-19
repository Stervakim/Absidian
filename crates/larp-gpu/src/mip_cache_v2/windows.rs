//! Handle-relative, per-user cache storage. No legacy discovery or migration.
use super::{LIMIT, NAMESPACE, OWNER, Stop};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    mem::{size_of, zeroed},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    ptr::{null, null_mut},
};
use windows_sys::{
    Wdk::{Foundation::OBJECT_ATTRIBUTES, Storage::FileSystem as nt},
    Win32::{
        Foundation::*,
        Security::{Authorization::*, *},
        Storage::FileSystem::*,
        System::{
            IO::IO_STATUS_BLOCK,
            SystemServices::{ACCESS_ALLOWED_ACE_TYPE, FILE_PERSISTENT_ACLS},
            Threading::*,
            WindowsProgramming::{FILE_CREATED, FILE_OPENED},
        },
    },
};

type Check<T> = Result<T, Stop>;
const NO_FOLLOW: u32 = FILE_ATTRIBUTE_REPARSE_POINT
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_RECALL_ON_OPEN
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
const DIR_ACCESS: u32 = FILE_TRAVERSE | FILE_READ_ATTRIBUTES | READ_CONTROL | SYNCHRONIZE;
const SHARE: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE;

fn yes(ok: i32) -> Check<()> {
    if ok != 0 { Ok(()) } else { Err(Stop::Unsafe) }
}
struct Local(*mut core::ffi::c_void);
impl Drop for Local {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}
struct Owned(HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn token() -> Result<(Owned, Vec<usize>), Stop> {
    let mut thread_token = null_mut();
    if unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut thread_token) } != 0 {
        drop(Owned(thread_token));
        return Err(Stop::Unsafe);
    }
    if unsafe { GetLastError() } != ERROR_NO_TOKEN {
        return Err(Stop::Unsafe);
    }
    let mut t = null_mut();
    yes(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t) })?;
    let t = Owned(t);
    let mut len = 0u32;
    let mut elevation: TOKEN_ELEVATION = unsafe { zeroed() };
    yes(unsafe {
        GetTokenInformation(
            t.0,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
    })?;
    if elevation.TokenIsElevated != 0 {
        return Err(Stop::Unsafe);
    }
    let mut needed = 0u32;
    if unsafe { GetTokenInformation(t.0, TokenUser, null_mut(), 0, &mut needed) } != 0
        || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER
        || needed < size_of::<TOKEN_USER>() as u32
        || needed > 65536
    {
        return Err(Stop::Unsafe);
    }
    let mut b = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
    yes(unsafe {
        GetTokenInformation(t.0, TokenUser, b.as_mut_ptr().cast(), needed, &mut needed)
    })?;
    Ok((t, b))
}
fn owner_only(f: &File, sid: PSID) -> Result<(), Stop> {
    let mut owner = null_mut();
    let mut acl = null_mut();
    let mut sd = null_mut();
    let rc = unsafe {
        GetSecurityInfo(
            f.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut acl,
            null_mut(),
            &mut sd,
        )
    };
    let storage = Local(sd);
    if rc != 0
        || storage.0.is_null()
        || owner.is_null()
        || acl.is_null()
        || unsafe { IsValidAcl(acl) } == 0
        || unsafe { IsValidSid(owner) } == 0
        || unsafe { EqualSid(owner, sid) } == 0
    {
        return Err(Stop::Unsafe);
    }
    let mut flags = 0;
    let mut rev = 0;
    yes(unsafe { GetSecurityDescriptorControl(sd, &mut flags, &mut rev) })?;
    if flags & SE_DACL_PROTECTED == 0 || unsafe { (*acl).AceCount } != 1 {
        return Err(Stop::Unsafe);
    }
    let mut ace = null_mut();
    yes(unsafe { GetAce(acl, 0, &mut ace) })?;
    if ace.is_null()
        || unsafe { (*ace.cast::<ACE_HEADER>()).AceType } != ACCESS_ALLOWED_ACE_TYPE as u8
        || unsafe { (*ace.cast::<ACE_HEADER>()).AceFlags }
            & !((OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE) as u8)
            != 0
        || (unsafe { (*ace.cast::<ACE_HEADER>()).AceSize } as usize)
            < size_of::<ACCESS_ALLOWED_ACE>()
    {
        return Err(Stop::Unsafe);
    }
    let allow = ace.cast::<ACCESS_ALLOWED_ACE>();
    let who = unsafe { (&raw mut (*allow).SidStart).cast() };
    let sid_len = unsafe { GetLengthSid(sid) } as usize;
    if sid_len < 8
        || unsafe { (*allow).Header.AceSize } as usize
            != std::mem::offset_of!(ACCESS_ALLOWED_ACE, SidStart) + sid_len
        || unsafe { IsValidSid(who) } == 0
        || unsafe { EqualSid(who, sid) } == 0
        || unsafe { (*allow).Mask } != FILE_ALL_ACCESS
    {
        return Err(Stop::Unsafe);
    }
    Ok(())
}
fn private_descriptor(sid: PSID) -> Check<Local> {
    let mut raw = null_mut();
    yes(unsafe { ConvertSidToStringSidW(sid, &mut raw) })?;
    let sid_guard = Local(raw.cast());
    if sid_guard.0.is_null() {
        return Err(Stop::Unsafe);
    }
    let mut len = 0;
    while len < 184 && unsafe { *raw.add(len) } != 0 {
        len += 1
    }
    if len == 184 {
        return Err(Stop::Unsafe);
    }
    let sid_str = String::from_utf16(unsafe { std::slice::from_raw_parts(raw, len) })
        .map_err(|_| Stop::Unsafe)?;
    if !sid_str.starts_with("S-")
        || !sid_str[2..]
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'-')
    {
        return Err(Stop::Unsafe);
    }
    let s: Vec<u16> = format!("O:{sid_str}D:P(A;;FA;;;{sid_str})")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut sd = null_mut();
    yes(unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            s.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        )
    })?;
    if sd.is_null() {
        return Err(Stop::Unsafe);
    }
    Ok(Local(sd))
}

fn exact(f: &File, path: &str) -> Check<()> {
    let mut buf = [0u16; 300];
    let len = unsafe {
        GetFinalPathNameByHandleW(f.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, 0)
    } as usize;
    let want = format!("\\\\?\\{path}");
    if len == 0 || len >= buf.len() || !buf[..len].iter().copied().eq(want.encode_utf16()) {
        return Err(Stop::Unsafe);
    }
    Ok(())
}
fn identity(f: &File, dir: bool, volume: u64, sid: Option<PSID>) -> Check<ObservedId> {
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
    yes(unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) })?;
    let id = observe_id(f)?;
    let flags = info.dwFileAttributes;
    if unsafe { GetFileType(f.as_raw_handle()) } != FILE_TYPE_DISK
        || id.volume != volume
        || id.volume == 0
        || flags & NO_FOLLOW != 0
        || (flags & FILE_ATTRIBUTE_DIRECTORY != 0) != dir
        || (!dir && (info.nNumberOfLinks != 1 || flags & FILE_ATTRIBUTE_SPARSE_FILE != 0))
    {
        return Err(Stop::Unsafe);
    }
    if let Some(user) = sid {
        owner_only(f, user)?;
    }
    Ok(id)
}

#[derive(Debug, Clone, Copy)]
enum Mode {
    Parent,
    Root,
    Directory,
    NewOwner,
    ExistingOwner,
    Stage,
    Read,
}

// All names here are one component. No traversal, Win32 fallback, alternate
// stream, junction, overwrite disposition, asynchronous or inheritable handle.
fn relative(dir: &File, name: &str, mode: Mode, sd: Option<&Local>) -> Check<Option<File>> {
    let (access, share, create, is_dir) = match mode {
        Mode::Parent => (DIR_ACCESS, SHARE, false, true),
        Mode::Root => (DIR_ACCESS | FILE_ADD_FILE, SHARE, false, true),
        Mode::Directory => (DIR_ACCESS | FILE_ADD_FILE, SHARE, true, true),
        Mode::NewOwner => (FILE_GENERIC_READ | FILE_GENERIC_WRITE, SHARE, true, false),
        Mode::ExistingOwner => (FILE_GENERIC_READ | FILE_GENERIC_WRITE, SHARE, false, false),
        Mode::Stage => (
            FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE,
            0,
            true,
            false,
        ),
        Mode::Read => (FILE_GENERIC_READ, FILE_SHARE_READ, false, false),
    };
    if create != sd.is_some()
        || name.is_empty()
        || name.len() > 80
        || name == "."
        || name == ".."
        || name.ends_with('.')
        || name.ends_with(' ')
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '<' | '>' | '|' | '"')
        })
    {
        return Err(Stop::Unsafe);
    }
    let mut utf: Vec<u16> = name.encode_utf16().collect();
    let len = (utf.len() * 2) as u16;
    let object = UNICODE_STRING {
        Length: len,
        MaximumLength: len,
        Buffer: utf.as_mut_ptr(),
    };
    let oa = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: dir.as_raw_handle(),
        ObjectName: &object,
        Attributes: OBJ_DONT_REPARSE | OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: sd.map_or(null(), |s| s.0.cast()),
        SecurityQualityOfService: null(),
    };
    let mut io: IO_STATUS_BLOCK = unsafe { zeroed() };
    let mut handle = null_mut();
    let disposition = if create {
        nt::FILE_CREATE
    } else {
        nt::FILE_OPEN
    };
    let mut options = nt::FILE_OPEN_REPARSE_POINT
        | nt::FILE_SYNCHRONOUS_IO_NONALERT
        | if is_dir {
            nt::FILE_DIRECTORY_FILE
        } else {
            nt::FILE_NON_DIRECTORY_FILE
        };
    if create && !is_dir {
        options |= nt::FILE_WRITE_THROUGH;
    }
    let status = unsafe {
        nt::NtCreateFile(
            &mut handle,
            access,
            &oa,
            &mut io,
            null(),
            FILE_ATTRIBUTE_NORMAL,
            share,
            disposition,
            options,
            null(),
            0,
        )
    };
    if status == STATUS_OBJECT_NAME_NOT_FOUND && matches!(mode, Mode::Read | Mode::Root) {
        return Ok(None);
    }
    if status == STATUS_OBJECT_NAME_COLLISION {
        return Err(Stop::Occupied);
    }
    if status != STATUS_SUCCESS || handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(Stop::Io);
    }
    // SAFETY: success transferred this new, synchronous, exclusive Rust ownership.
    let f = unsafe { File::from_raw_handle(handle) };
    if io.Information != (if create { FILE_CREATED } else { FILE_OPENED }) as usize {
        return Err(Stop::Unsafe);
    }
    let mut flags = 0;
    yes(unsafe { GetHandleInformation(handle, &mut flags) })?;
    if flags & HANDLE_FLAG_INHERIT != 0 {
        return Err(Stop::Unsafe);
    }
    Ok(Some(f))
}

use std::path::{Component, Path, PathBuf, Prefix};
use windows_sys::Win32::{
    System::{Com::CoTaskMemFree, IO::OVERLAPPED},
    UI::Shell::{FOLDERID_LocalAppData, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath},
};

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct ObservedId {
    volume: u64,
    file: [u8; 16],
}
fn observe_id(f: &File) -> Check<ObservedId> {
    let mut id = ObservedId {
        volume: 0,
        file: [0; 16],
    };
    yes(unsafe {
        GetFileInformationByHandleEx(
            f.as_raw_handle(),
            FileIdInfo,
            (&mut id as *mut ObservedId).cast(),
            size_of::<ObservedId>() as u32,
        )
    })?;
    if id.volume == 0 || id.file == [0; 16] {
        return Err(Stop::Unsafe);
    }
    Ok(id)
}

pub(crate) fn local_base() -> Option<PathBuf> {
    let (_token, _sid) = token().ok()?;
    let mut path = null_mut();
    let result = unsafe {
        SHGetKnownFolderPath(
            &FOLDERID_LocalAppData,
            KF_FLAG_DONT_VERIFY as u32,
            null_mut(),
            &mut path,
        )
    };
    let out = (|| {
        if result < 0 || path.is_null() {
            return None;
        }
        let n = (0..=260).find(|&n| unsafe { *path.add(n) } == 0)?;
        if n == 0 || n == 260 {
            return None;
        }
        Some(PathBuf::from(
            String::from_utf16(unsafe { std::slice::from_raw_parts(path, n) }).ok()?,
        ))
    })();
    if !path.is_null() {
        unsafe {
            CoTaskMemFree(path.cast());
        }
    }
    out
}

fn owned(f: &File, sid: PSID) -> Check<()> {
    let mut user = null_mut();
    let mut sd = null_mut();
    let rc = unsafe {
        GetSecurityInfo(
            f.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut user,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut sd,
        )
    };
    let _hold = Local(sd);
    if rc != 0 || user.is_null() || sd.is_null() || unsafe { EqualSid(user, sid) } == 0 {
        return Err(Stop::Unsafe);
    }
    Ok(())
}

pub(crate) struct Disk {
    marker: File,
    root: File,
    chain: Vec<File>,
    root_id: ObservedId,
    marker_id: ObservedId,
    user: Vec<usize>,
    root_path: Vec<u16>,
}
impl Drop for Disk {
    fn drop(&mut self) {
        let mut ov: OVERLAPPED = unsafe { zeroed() };
        unsafe {
            UnlockFileEx(self.marker.as_raw_handle(), 0, 1, 0, &mut ov);
        }
    }
}

const ROOT_OVERRIDE: &str = "ABSIDIAN_TEXTURE_CACHE_V2_DIR";

fn checked_override(root: &Path) -> Check<&Path> {
    let source = root.to_str().ok_or(Stop::Unsafe)?;
    if source.len() > 260 || source.contains('/') {
        return Err(Stop::Unsafe);
    }
    let mut parts = root.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return Err(Stop::Unsafe);
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return Err(Stop::Unsafe);
    };
    if parts.next() != Some(Component::RootDir) {
        return Err(Stop::Unsafe);
    }
    // Path::components normalizes some spellings; only accept the exact
    // canonical DOS spelling that our handle-based walk will verify.
    let mut exact_path = format!("{}:", char::from(letter));
    let mut count = 0;
    for part in parts {
        let Component::Normal(name) = part else {
            return Err(Stop::Unsafe);
        };
        let name = name.to_str().ok_or(Stop::Unsafe)?;
        if name.ends_with(['.', ' ']) || name.contains(':') || name.chars().any(char::is_control) {
            return Err(Stop::Unsafe);
        }
        exact_path.push('\\');
        exact_path.push_str(name);
        count += 1;
    }
    if count < 1 || exact_path != source {
        return Err(Stop::Unsafe);
    }
    Ok(root)
}

// Only a derived, fixed-width hexadecimal suffix is used as a path
// component. The full digest remains part of every verified texture key.
pub(super) fn namespace_for(recipe: super::Digest) -> String {
    let digest = blake3::Hash::from(recipe).to_hex();
    format!("{NAMESPACE}-{}", &digest[..32])
}

pub(crate) fn open_configured(recipe: super::Digest) -> Check<Disk> {
    let base = match std::env::var_os(ROOT_OVERRIDE) {
        None => local_base().ok_or(Stop::Unsafe)?,
        Some(value) => {
            let path = PathBuf::from(value);
            checked_override(&path)?;
            path
        }
    };
    open_scoped(&base, &namespace_for(recipe))
}

pub(super) fn open_scoped(parent: &Path, namespace: &str) -> Check<Disk> {
    open_private(parent, namespace, true)
}

fn open_private(parent: &Path, namespace: &str, recover: bool) -> Check<Disk> {
    let (_token, user) = token()?;
    let sid = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    if sid.is_null() || unsafe { IsValidSid(sid) } == 0 {
        return Err(Stop::Unsafe);
    }
    let mut parts = parent.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return Err(Stop::Unsafe);
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return Err(Stop::Unsafe);
    };
    if parts.next() != Some(Component::RootDir) {
        return Err(Stop::Unsafe);
    }
    let mut path = format!("{}:\\", char::from(letter));
    let drive_name = [u16::from(letter), 58, 92, 0];
    if unsafe { GetDriveTypeW(drive_name.as_ptr()) } != 3 {
        return Err(Stop::Unsafe);
    }
    // Reject SUBST and providers before using the root. The held disk path
    // must independently map to this exact current NT volume, not a subtree.
    let mut nt_name = [0u16; 300];
    let drive_link = [u16::from(letter), 58, 0];
    if unsafe { QueryDosDeviceW(drive_link.as_ptr(), nt_name.as_mut_ptr(), 300) } == 0 {
        return Err(Stop::Unsafe);
    }
    let end = nt_name.iter().position(|&w| w == 0).ok_or(Stop::Unsafe)?;
    let nt_prefix: Vec<u16> = "\\Device\\HarddiskVolume".encode_utf16().collect();
    if end <= nt_prefix.len()
        || !nt_name[..end].starts_with(&nt_prefix)
        || !nt_name[nt_prefix.len()..end]
            .iter()
            .all(|n| (48..=57).contains(n))
    {
        return Err(Stop::Unsafe);
    }
    let drive = OpenOptions::new()
        .access_mode(DIR_ACCESS)
        .share_mode(SHARE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)
        .map_err(|_| Stop::Io)?;
    let mut actual = [0u16; 300];
    let n = unsafe {
        GetFinalPathNameByHandleW(
            drive.as_raw_handle(),
            actual.as_mut_ptr(),
            300,
            VOLUME_NAME_NT,
        )
    } as usize;
    if n == 0
        || n >= 300
        || actual[..n].strip_suffix(&[92]).unwrap_or(&actual[..n]) != &nt_name[..end]
    {
        return Err(Stop::Unsafe);
    }
    let mut fs = [0u16; 16];
    let mut flags = 0;
    yes(unsafe {
        GetVolumeInformationByHandleW(
            drive.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            &mut flags,
            fs.as_mut_ptr(),
            16,
        )
    })?;
    if fs[..5] != [78, 84, 70, 83, 0] || flags & FILE_PERSISTENT_ACLS == 0 {
        return Err(Stop::Unsafe);
    }
    let volume = observe_id(&drive)?.volume;
    identity(&drive, true, volume, None)?;
    let mut chain = vec![drive];
    for component in parts {
        let Component::Normal(name) = component else {
            return Err(Stop::Unsafe);
        };
        let name = name.to_str().ok_or(Stop::Unsafe)?;
        let dir = relative(chain.last().ok_or(Stop::Unsafe)?, name, Mode::Parent, None)?
            .ok_or(Stop::Unsafe)?;
        if !path.ends_with('\\') {
            path.push('\\');
        }
        path.push_str(name);
        exact(&dir, &path)?;
        identity(&dir, true, volume, None)?;
        chain.push(dir);
        if chain.len() > 32 {
            return Err(Stop::Unsafe);
        }
    }
    if chain.len() < 2 || !Path::new(&path).eq(parent) {
        return Err(Stop::Unsafe);
    }
    let parent = chain.last().ok_or(Stop::Unsafe)?;
    owned(parent, sid)?;
    let mut root_path: Vec<u16> = format!("\\\\?\\{path}\\{namespace}")
        .encode_utf16()
        .chain([0])
        .collect();
    // Require free disk before creating the first directory or marker.
    let parent_path: Vec<u16> = format!("\\\\?\\{path}").encode_utf16().chain([0]).collect();
    if !space(&parent_path) {
        return Err(Stop::Pressure);
    }
    let sd = private_descriptor(sid)?;
    let (root, fresh) = match relative(parent, namespace, Mode::Root, None)? {
        Some(f) => (f, false),
        None => match relative(parent, namespace, Mode::Directory, Some(&sd)) {
            Ok(Some(f)) => (f, true),
            Err(Stop::Occupied) => (
                relative(parent, namespace, Mode::Root, None)?.ok_or(Stop::Unsafe)?,
                false,
            ),
            Err(e) => return Err(e),
            _ => return Err(Stop::Unsafe),
        },
    };
    // A copied directory can inherit the parent's ACL and lose its ownership
    // marker. Never claim it, import its contents or change its permissions.
    // Only a confirmed missing name permits a single, fully checked sibling.
    if !fresh && recover {
        identity(&root, true, volume, None)?;
        exact(&root, &format!("{path}\\{namespace}"))?;
        owned(&root, sid)?;
        let missing = || matches!(relative(&root, ".owner", Mode::Read, None), Ok(None));
        if missing() {
            // Another process may still be creating its marker.
            std::thread::sleep(std::time::Duration::from_millis(50));
            if missing() {
                return open_private(Path::new(&path), &format!("{namespace}-recovered"), false);
            }
        }
    }
    let root_id = identity(&root, true, volume, Some(sid))?;
    exact(&root, &format!("{path}\\{namespace}"))?;
    let mut marker = relative(
        &root,
        ".owner",
        if fresh {
            Mode::NewOwner
        } else {
            Mode::ExistingOwner
        },
        fresh.then_some(&sd),
    )?
    .ok_or(Stop::Unsafe)?;
    let marker_id = identity(&marker, false, volume, Some(sid))?;
    let mut ov: OVERLAPPED = unsafe { zeroed() };
    if unsafe { LockFileEx(marker.as_raw_handle(), 3, 0, 1, 0, &mut ov) } == 0 {
        return Err(if unsafe { GetLastError() } == ERROR_LOCK_VIOLATION {
            Stop::Busy
        } else {
            Stop::Io
        });
    }
    if fresh {
        if marker.metadata().map_err(|_| Stop::Io)?.len() != 0 {
            return Err(Stop::Unsafe);
        }
        marker.write_all(OWNER).map_err(|_| Stop::Io)?;
        marker.sync_all().map_err(|_| Stop::Io)?;
    }
    use std::io::Seek;
    marker.rewind().map_err(|_| Stop::Io)?;
    if read_exact(marker.try_clone().map_err(|_| Stop::Io)?, OWNER.len())? != OWNER {
        return Err(Stop::Unsafe);
    }
    root_path.shrink_to_fit();
    Ok(Disk {
        marker,
        root,
        chain,
        root_id,
        marker_id,
        user,
        root_path,
    })
}

fn space(path: &[u16]) -> bool {
    let mut free = 0u64;
    (unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, null_mut(), null_mut()) }) != 0
        && free >= (64 * 1024 * 1024 + LIMIT) as u64
}
fn read_exact(mut f: File, n: usize) -> Check<Vec<u8>> {
    if n == 0 || n > LIMIT || f.metadata().map_err(|_| Stop::Io)?.len() != n as u64 {
        return Err(Stop::Corrupt);
    }
    let mut out = Vec::new();
    out.try_reserve_exact(n).map_err(|_| Stop::Pressure)?;
    out.resize(n, 0);
    f.read_exact(&mut out).map_err(|_| Stop::Corrupt)?;
    if f.read(&mut [0]).map_err(|_| Stop::Io)? != 0 {
        return Err(Stop::Corrupt);
    }
    Ok(out)
}

fn entry(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 6
        && b[..2]
            .iter()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        && matches!(&b[2..], b".seg" | b".idx")
}

impl Disk {
    fn sid(&self) -> PSID {
        unsafe { (*self.user.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }
    fn check(&self) -> Check<()> {
        if self.chain.len() < 2
            || identity(&self.root, true, self.root_id.volume, Some(self.sid()))? != self.root_id
            || identity(&self.marker, false, self.root_id.volume, Some(self.sid()))?
                != self.marker_id
        {
            return Err(Stop::Unsafe);
        }
        Ok(())
    }
    pub(crate) fn headroom(&self) -> bool {
        self.check().is_ok() && space(&self.root_path)
    }
    pub(crate) fn read(&self, name: &str, expected: usize) -> Check<Option<Vec<u8>>> {
        if !entry(name) || expected == 0 || expected > LIMIT {
            return Err(Stop::Unsafe);
        }
        self.check()?;
        let Some(f) = relative(&self.root, name, Mode::Read, None)? else {
            return Ok(None);
        };
        identity(&f, false, self.root_id.volume, Some(self.sid()))?;
        Ok(Some(read_exact(f, expected)?))
    }
    pub(crate) fn publish(&self, staged: &str, name: &str, data: &[u8]) -> Check<()> {
        if !entry(name)
            || staged.strip_suffix(".stage") != Some(name)
            || data.is_empty()
            || data.len() > LIMIT
        {
            return Err(Stop::Unsafe);
        }
        self.check()?;
        if !space(&self.root_path) {
            return Err(Stop::Pressure);
        }
        if relative(&self.root, name, Mode::Read, None)?.is_some() {
            return Err(Stop::Occupied);
        }
        let sd = private_descriptor(self.sid())?;
        let mut f = relative(&self.root, staged, Mode::Stage, Some(&sd))?.ok_or(Stop::Unsafe)?;
        let before = identity(&f, false, self.root_id.volume, Some(self.sid()))?;
        if f.metadata().map_err(|_| Stop::Io)?.len() != 0 {
            return Err(Stop::Unsafe);
        }
        f.write_all(data).map_err(|_| Stop::Io)?;
        f.sync_all().map_err(|_| Stop::Io)?;
        self.check()?;
        let wide: Vec<_> = name.encode_utf16().collect();
        let start = std::mem::offset_of!(nt::FILE_RENAME_INFORMATION, FileName);
        let len = (start + wide.len() * 2).max(size_of::<nt::FILE_RENAME_INFORMATION>());
        let mut storage = vec![0usize; len.div_ceil(size_of::<usize>())];
        let r = storage.as_mut_ptr().cast::<nt::FILE_RENAME_INFORMATION>();
        unsafe {
            (*r).RootDirectory = self.root.as_raw_handle();
            (*r).FileNameLength = (wide.len() * 2) as u32;
            std::ptr::copy_nonoverlapping(
                wide.as_ptr(),
                r.cast::<u8>().add(start).cast(),
                wide.len(),
            );
            // Keep the destination relative to the validated handle, just like
            // NtCreateFile above. SetFileInformationByHandle rejected this form
            // with ERROR_INVALID_PARAMETER. The zeroed flags forbid replacement.
            let mut io: IO_STATUS_BLOCK = zeroed();
            match nt::NtSetInformationFile(
                f.as_raw_handle(),
                &mut io,
                r.cast(),
                len as u32,
                nt::FileRenameInformation,
            ) {
                STATUS_SUCCESS => {}
                STATUS_OBJECT_NAME_COLLISION => return Err(Stop::Occupied),
                _ => return Err(Stop::Io),
            }
        }
        f.sync_all().map_err(|_| Stop::Io)?;
        if identity(&f, false, self.root_id.volume, Some(self.sid()))? != before {
            return Err(Stop::Unsafe);
        }
        Ok(())
    }
}

#[cfg(test)]
pub(super) fn scratch(name: &str) -> Check<Disk> {
    assert!(name.starts_with("Absidian-CAV2-test-"));
    open_private(&local_base().ok_or(Stop::Unsafe)?, name, false)
}

#[cfg(test)]
mod override_tests {
    use super::*;

    #[test]
    fn copied_cache_uses_one_private_sibling_only_when_marker_is_absent() {
        use std::fs;
        let base = local_base().unwrap().join(format!(
            "Absidian-CAV2-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&base).unwrap();
        let namespace = namespace_for([3; 32]);
        let original = base.join(&namespace);
        let recovered = base.join(format!("{namespace}-recovered"));
        let marker = original.join(".owner");
        let backup_marker = recovered.join(".owner");
        let open = || open_scoped(&base, &namespace);
        let first = open().unwrap();
        assert!(matches!(open(), Err(Stop::Busy)));
        drop(first);
        fs::write(&marker, b"wrong").unwrap();
        assert!(open().is_err());
        assert!(!recovered.exists());
        fs::remove_file(&marker).unwrap();
        fs::create_dir(&marker).unwrap();
        assert!(open().is_err());
        assert!(!recovered.exists());
        fs::remove_dir(&marker).unwrap();
        fs::remove_dir(&original).unwrap();
        fs::create_dir(&original).unwrap();
        let legacy = original.join("old.idx");
        fs::write(&legacy, b"untouched").unwrap();
        let disk = open().unwrap();
        assert!(matches!(open(), Err(Stop::Busy)));
        drop(disk);
        assert_eq!(fs::read(&backup_marker).unwrap(), OWNER);
        drop(open().unwrap());
        fs::remove_file(&backup_marker).unwrap();
        assert!(open().is_err());
        assert!(!marker.exists() && !backup_marker.exists());
        assert_eq!(fs::read(&legacy).unwrap(), b"untouched");
        fs::remove_file(legacy).unwrap();
        fs::remove_dir(original).unwrap();
        fs::remove_dir(recovered).unwrap();
        fs::remove_dir(base).unwrap();
    }

    #[test]
    fn override_accepts_an_exact_absolute_dos_parent_only() {
        let good = Path::new(r"D:\Games\Absidian Data");
        assert_eq!(checked_override(good).unwrap(), good);
        for bad in [
            "",
            "Games",
            r"D:",
            r"D:Games",
            r"D:\",
            r"D:\Games\",
            r"D:\Games\.\Absidian",
            r"D:\Games\..\Absidian",
            r"D:\Games\\Absidian",
            r"D:/Games/Absidian",
            r"D:\Games\Absidian:stream",
            r"D:\Games\Absidian.",
            r"\\server\share\Absidian",
            r"\\?\D:\Games\Absidian",
        ] {
            assert!(matches!(checked_override(Path::new(bad)), Err(Stop::Unsafe)), "{bad}");
        }
    }
}
