//! One-shot synthetic lab. No arbitrary path entry. Direction of custody:
//! fixed drive -> exact staged parent -> fresh private root -> fresh case.
//! Parent owner/ACL checks adapted from the existing C1 lab, not its launcher.
use crate::{ledger::End,probe::{self,Case},win::{self,ObservedId}};
use std::{fs::{File,OpenOptions},io::Write,mem::{size_of,zeroed},os::windows::{
    fs::OpenOptionsExt,io::{AsRawHandle,FromRawHandle}},ptr::{null,null_mut}};
use windows_sys::{
    Wdk::{Foundation::OBJECT_ATTRIBUTES,Storage::FileSystem as nt},
    Win32::{Foundation::*,Security::{*,Authorization::*},Storage::FileSystem::*,
        System::{IO::IO_STATUS_BLOCK,Threading::*,SystemServices::{ACCESS_ALLOWED_ACE_TYPE,FILE_PERSISTENT_ACLS},
            WindowsProgramming::{FILE_CREATED,FILE_OPENED}}}
};

type Check<T>=Result<T,End>;
const NO_FOLLOW:u32=FILE_ATTRIBUTE_REPARSE_POINT|FILE_ATTRIBUTE_OFFLINE|
    FILE_ATTRIBUTE_RECALL_ON_OPEN|FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
const DIR_ACCESS:u32=FILE_TRAVERSE|FILE_READ_ATTRIBUTES|READ_CONTROL|SYNCHRONIZE;
const SHARE:u32=FILE_SHARE_READ|FILE_SHARE_WRITE;
pub(crate) const OWNER:&[u8]=b"Abcent-CAV2/private-synthetic-v1\n";

fn yes(ok:i32)->Check<()>{if ok!=0{Ok(())}else{Err(End::Admission)}}
struct Local(*mut core::ffi::c_void);
impl Drop for Local{fn drop(&mut self){if !self.0.is_null(){unsafe{LocalFree(self.0);}}}}
struct Owned(HANDLE);
impl Drop for Owned{fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
fn token()->Result<(Owned,Vec<usize>),End>{
    let mut thread_token=null_mut();
    if unsafe{OpenThreadToken(GetCurrentThread(),TOKEN_QUERY,1,&mut thread_token)}!=0{
        drop(Owned(thread_token));return Err(End::Admission)
    }
    if unsafe{GetLastError()}!=ERROR_NO_TOKEN{return Err(End::Admission)}
    let mut t=null_mut();
    yes(unsafe{OpenProcessToken(GetCurrentProcess(),TOKEN_QUERY,&mut t)})?;
    let t=Owned(t);
    let mut len=0u32;let mut elevation:TOKEN_ELEVATION=unsafe{zeroed()};
    yes(unsafe{GetTokenInformation(t.0,TokenElevation,(&mut elevation as *mut TOKEN_ELEVATION).cast(),
        size_of::<TOKEN_ELEVATION>() as u32,&mut len)})?;
    if elevation.TokenIsElevated!=0{return Err(End::Admission)}
    let mut needed=0u32;
    if unsafe{GetTokenInformation(t.0,TokenUser,null_mut(),0,&mut needed)}!=0
        || unsafe{GetLastError()}!=ERROR_INSUFFICIENT_BUFFER || needed<size_of::<TOKEN_USER>() as u32 || needed>65536{return Err(End::Admission)}
    let mut b=vec![0usize;(needed as usize).div_ceil(size_of::<usize>())];
    yes(unsafe{GetTokenInformation(t.0,TokenUser,b.as_mut_ptr().cast(),needed,&mut needed)})?;
    Ok((t,b))
}
fn owner_only(f:&File,sid:PSID)->Result<(),End>{
    let mut owner=null_mut();let mut acl=null_mut();let mut sd=null_mut();
    let rc=unsafe{GetSecurityInfo(f.as_raw_handle(),SE_FILE_OBJECT,OWNER_SECURITY_INFORMATION|DACL_SECURITY_INFORMATION,
        &mut owner,null_mut(),&mut acl,null_mut(),&mut sd)};
    let storage=Local(sd);
    if rc!=0 || storage.0.is_null() || owner.is_null() || acl.is_null()
        || unsafe{IsValidAcl(acl)}==0 || unsafe{IsValidSid(owner)}==0
        || unsafe{EqualSid(owner,sid)}==0{return Err(End::Admission)}
    let mut flags=0;let mut rev=0;
    yes(unsafe{GetSecurityDescriptorControl(sd,&mut flags,&mut rev)})?;
    if flags&SE_DACL_PROTECTED==0 || unsafe{(*acl).AceCount}!=1{return Err(End::Admission)}
    let mut ace=null_mut();
    yes(unsafe{GetAce(acl,0,&mut ace)})?;
    if ace.is_null() || unsafe{(*ace.cast::<ACE_HEADER>()).AceType}!=ACCESS_ALLOWED_ACE_TYPE as u8
        || unsafe{(*ace.cast::<ACE_HEADER>()).AceFlags}&!((OBJECT_INHERIT_ACE|CONTAINER_INHERIT_ACE) as u8)!=0
        || (unsafe{(*ace.cast::<ACE_HEADER>()).AceSize} as usize)<size_of::<ACCESS_ALLOWED_ACE>(){return Err(End::Admission)}
    let allow=ace.cast::<ACCESS_ALLOWED_ACE>();
    let who=unsafe{(&raw mut (*allow).SidStart).cast()};
    let sid_len=unsafe{GetLengthSid(sid)} as usize;
    if sid_len<8||unsafe{(*allow).Header.AceSize} as usize!=std::mem::offset_of!(ACCESS_ALLOWED_ACE,SidStart)+sid_len||
       unsafe{IsValidSid(who)}==0 || unsafe{EqualSid(who,sid)}==0 || unsafe{(*allow).Mask}!=FILE_ALL_ACCESS{return Err(End::Admission)}
    Ok(())
}
fn private_descriptor(sid:PSID)->Check<Local>{
    let mut raw=null_mut();
    yes(unsafe{ConvertSidToStringSidW(sid,&mut raw)})?;
    let sid_guard=Local(raw.cast());
    if sid_guard.0.is_null(){return Err(End::Admission)}
    let mut len=0;while len<184 && unsafe{*raw.add(len)}!=0{len+=1}
    if len==184{return Err(End::Admission)}
    let sid_str=String::from_utf16(unsafe{std::slice::from_raw_parts(raw,len)}).map_err(|_|End::Admission)?;
    if !sid_str.starts_with("S-") || !sid_str[2..].bytes().all(|b|b.is_ascii_digit()||b==b'-'){return Err(End::Admission)}
    let s:Vec<u16>=format!("O:{sid_str}D:P(A;;FA;;;{sid_str})").encode_utf16().chain([0]).collect();
    let mut sd=null_mut();
    yes(unsafe{ConvertStringSecurityDescriptorToSecurityDescriptorW(s.as_ptr(),SDDL_REVISION_1,&mut sd,null_mut())})?;
    if sd.is_null(){return Err(End::Admission)}
    Ok(Local(sd))
}

fn exact(f:&File,path:&str)->Check<()>{
    let mut buf=[0u16;300];
    let len=unsafe{GetFinalPathNameByHandleW(f.as_raw_handle(),buf.as_mut_ptr(),buf.len() as u32,0)} as usize;
    let want=format!("\\\\?\\{path}");
    if len==0||len>=buf.len()||!buf[..len].iter().copied().eq(want.encode_utf16()){return Err(End::Admission)}
    Ok(())
}
fn identity(f:&File,dir:bool,volume:u64,sid:Option<PSID>)->Check<ObservedId>{
    let mut info:BY_HANDLE_FILE_INFORMATION=unsafe{zeroed()};
    yes(unsafe{GetFileInformationByHandle(f.as_raw_handle(),&mut info)})?;
    let id=win::observe_id(f).map_err(|_|End::Admission)?;
    let flags=info.dwFileAttributes;
    if unsafe{GetFileType(f.as_raw_handle())}!=FILE_TYPE_DISK||id.volume!=volume||id.volume==0||
        flags&NO_FOLLOW!=0||(flags&FILE_ATTRIBUTE_DIRECTORY!=0)!=dir||
        (!dir&&(info.nNumberOfLinks!=1||flags&FILE_ATTRIBUTE_SPARSE_FILE!=0)){
        return Err(End::Admission)
    }
    if let Some(user)=sid{owner_only(f,user)?;}
    Ok(id)
}

#[derive(Debug,Clone,Copy)]
enum Mode{Parent,Image,Directory,NewOwner,ExistingOwner,Stage,Read}

// All names here are one component. No traversal, Win32 fallback, alternate
// stream, junction, overwrite disposition, asynchronous or inheritable handle.
fn relative(dir:&File,name:&str,mode:Mode,sd:Option<&Local>)->Check<Option<File>>{
    let (access,share,create,is_dir)=match mode{
        Mode::Parent=>(DIR_ACCESS,SHARE,false,true),
        Mode::Image=>(FILE_GENERIC_READ,FILE_SHARE_READ,false,false),
        Mode::Directory=>(DIR_ACCESS,SHARE,true,true),
        Mode::NewOwner=>(FILE_GENERIC_READ|FILE_GENERIC_WRITE,SHARE,true,false),
        Mode::ExistingOwner=>(FILE_GENERIC_READ|FILE_GENERIC_WRITE,SHARE,false,false),
        Mode::Stage=>(FILE_GENERIC_READ|FILE_GENERIC_WRITE|DELETE,0,true,false),
        Mode::Read=>(FILE_GENERIC_READ,FILE_SHARE_READ,false,false),
    };
    if create!=sd.is_some()||name.is_empty()||name.len()>80||name=="."||name==".."||name.ends_with('.')||
        !name.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'-')){return Err(End::Admission)}
    let mut utf:Vec<u16>=name.encode_utf16().collect();
    let len=(utf.len()*2) as u16;
    let object=UNICODE_STRING{Length:len,MaximumLength:len,Buffer:utf.as_mut_ptr()};
    let oa=OBJECT_ATTRIBUTES{
        Length:size_of::<OBJECT_ATTRIBUTES>() as u32,RootDirectory:dir.as_raw_handle(),
        ObjectName:&object,Attributes:OBJ_DONT_REPARSE|OBJ_CASE_INSENSITIVE,
        SecurityDescriptor:sd.map_or(null(),|s|s.0.cast()),SecurityQualityOfService:null()
    };
    let mut io:IO_STATUS_BLOCK=unsafe{zeroed()};
    let mut handle=null_mut();
    let disposition=if create{nt::FILE_CREATE}else{nt::FILE_OPEN};
    let mut options=nt::FILE_OPEN_REPARSE_POINT|nt::FILE_SYNCHRONOUS_IO_NONALERT|
        if is_dir{nt::FILE_DIRECTORY_FILE}else{nt::FILE_NON_DIRECTORY_FILE};
    if create&&!is_dir{options|=nt::FILE_WRITE_THROUGH;}
    let status=unsafe{nt::NtCreateFile(&mut handle,access,&oa,&mut io,null(),FILE_ATTRIBUTE_NORMAL,
        share,disposition,options,null(),0)};
    if status==STATUS_OBJECT_NAME_NOT_FOUND && matches!(mode,Mode::Read){return Ok(None)}
    if status==STATUS_OBJECT_NAME_COLLISION{return Err(End::Collision)}
    if status!=STATUS_SUCCESS||handle.is_null()||handle==INVALID_HANDLE_VALUE{
        eprintln!("CAV2 {mode:?} open ntstatus={status:#010x}");
        return Err(End::Io)
    }
    // SAFETY: success transferred this new, synchronous, exclusive Rust ownership.
    let f=unsafe{File::from_raw_handle(handle)};
    if io.Information!=(if create{FILE_CREATED}else{FILE_OPENED}) as usize{return Err(End::Admission)}
    let mut flags=0;yes(unsafe{GetHandleInformation(handle,&mut flags)})?;
    if flags&HANDLE_FLAG_INHERIT!=0{return Err(End::Admission)}
    Ok(Some(f))
}

pub(crate) struct Scope{
    root:File,root_id:ObservedId,parent:File,parent_id:ObservedId,
    _drive:File,_exe:File,_token:Owned,token:Vec<usize>,sd:Local,
}
impl Scope{
    pub(crate) fn fresh(invoked_path:&str)->Check<Self>{
        let exe=std::env::current_exe().map_err(|_|End::Admission)?;
        let path=exe.to_str().ok_or(End::Admission)?;
        if path!=invoked_path||!probe::approved_image(path){return Err(End::Admission)}
        let (token_handle,token)=token()?;
        let sid=unsafe{(*token.as_ptr().cast::<TOKEN_USER>()).User.Sid};
        if sid.is_null()||unsafe{IsValidSid(sid)}==0{return Err(End::Admission)}
        let sd=private_descriptor(sid)?;
        let drive_name=[68u16,58,92,0]; // D:\, fixed disk only.
        if unsafe{GetDriveTypeW(drive_name.as_ptr())}!=3{return Err(End::Admission)}
        let drive=OpenOptions::new().access_mode(DIR_ACCESS).share_mode(SHARE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS|FILE_FLAG_OPEN_REPARSE_POINT)
            .open("D:\\").map_err(|_|End::Admission)?;
        exact(&drive,"D:\\")?;
        let mut fs=[0u16;16];let mut flags=0;
        yes(unsafe{GetVolumeInformationByHandleW(drive.as_raw_handle(),null_mut(),0,null_mut(),
            null_mut(),&mut flags,fs.as_mut_ptr(),16)})?;
        if fs[..5]!=[78,84,70,83,0]||flags&FILE_PERSISTENT_ACLS==0{return Err(End::Admission)}
        let volume=win::observe_id(&drive).map_err(|_|End::Admission)?.volume;
        identity(&drive,true,volume,None)?;
        let (absolute_parent,leaf)=path.rsplit_once('\\').ok_or(End::Admission)?;
        let parent=relative(&drive,&absolute_parent[3..],Mode::Parent,None)?.ok_or(End::Admission)?;
        exact(&parent,absolute_parent)?;
        let parent_id=identity(&parent,true,volume,Some(sid))?;
        let app=relative(&parent,leaf,Mode::Image,None)?.ok_or(End::Admission)?;
        exact(&app,path)?;
        identity(&app,false,volume,None)?;
        // First mutation. Existing named root means STOP rather than reuse.
        let root=relative(&parent,"abcent-cav2-scratch",Mode::Directory,Some(&sd))?.ok_or(End::Admission)?;
        let root_id=identity(&root,true,volume,Some(sid))?;
        if root_id==parent_id{return Err(End::Admission)}
        Ok(Self{root,root_id,parent,parent_id,_drive:drive,_exe:app,_token:token_handle,token,sd})
    }
    fn sid(&self)->PSID{unsafe{(*self.token.as_ptr().cast::<TOKEN_USER>()).User.Sid}}
    fn audit(&self,f:&File,dir:bool)->Check<ObservedId>{
        identity(f,dir,self.root_id.volume,Some(self.sid()))
    }
    fn check(&self)->Check<()>{
        if self.audit(&self.root,true)?!=self.root_id||self.audit(&self.parent,true)?!=self.parent_id{
            return Err(End::Admission)
        }
        Ok(())
    }
    pub(crate) fn case(&self,case:Case)->Check<Zone<'_>>{
        self.check()?;
        let name=match case{Case::Complete=>"complete",Case::Cut=>"cut",Case::Collision=>"collision"};
        let dir=relative(&self.root,name,Mode::Directory,Some(&self.sd))?.ok_or(End::Admission)?;
        let id=self.audit(&dir,true)?;
        if id==self.root_id||id==self.parent_id{return Err(End::Admission)}
        let mut marker=relative(&dir,".owner",Mode::NewOwner,Some(&self.sd))?.ok_or(End::Admission)?;
        let marker_id=self.audit(&marker,false)?;
        marker.write_all(OWNER).map_err(|_|End::Io)?;
        marker.sync_all().map_err(|_|End::Io)?;
        if self.audit(&marker,false)?!=marker_id{return Err(End::Admission)}
        drop(marker);
        Ok(Zone{scope:self,dir,id,marker:marker_id})
    }
}
pub(crate) struct Zone<'a>{
    scope:&'a Scope,dir:File,id:ObservedId,pub(crate) marker:ObservedId,
}
impl Zone<'_>{
    pub(crate) fn dir(&self)->Check<&File>{
        self.scope.check()?;
        if self.scope.audit(&self.dir,true)?!=self.id{return Err(End::Admission)}
        Ok(&self.dir)
    }
    pub(crate) fn audit(&self,f:&File)->Check<ObservedId>{
        let id=self.scope.audit(f,false)?;
        if id==self.marker||id==self.id{return Err(End::Admission)}
        Ok(id)
    }
    pub(crate) fn owner(&self)->Check<File>{
        let f=relative(self.dir()?,".owner",Mode::ExistingOwner,None)?.ok_or(End::Admission)?;
        if self.scope.audit(&f,false)?!=self.marker||
            f.metadata().map_err(|_|End::Io)?.len()!=OWNER.len() as u64{return Err(End::Admission)}
        Ok(f)
    }
    pub(crate) fn stage(&self,name:&str)->Check<File>{
        if !matches!(name,"segment.stage"|"index.stage"){return Err(End::Admission)}
        let f=relative(self.dir()?,name,Mode::Stage,Some(&self.scope.sd))?.ok_or(End::Admission)?;
        self.audit(&f)?;
        Ok(f)
    }
    pub(crate) fn open_read(&self,name:&str)->Check<Option<File>>{
        if !matches!(name,"segment.cav2"|"index.cav2"|"segment.stage"|"index.stage"){return Err(End::Admission)}
        let file=relative(self.dir()?,name,Mode::Read,None)?;
        if let Some(f)=&file{self.audit(f)?;}
        Ok(file)
    }
}

// This one-shot source is qualified for a single ABI only.
#[cfg(not(all(target_arch="x86_64",target_env="msvc")))]
compile_error!("private CAV2 diagnostic requires x86_64-pc-windows-msvc");
const _:()={
    assert!(size_of::<ObservedId>()==24);
    assert!(size_of::<OBJECT_ATTRIBUTES>()==48);
    assert!(size_of::<IO_STATUS_BLOCK>()==16);
    assert!(size_of::<UNICODE_STRING>()==16);
    assert!(size_of::<FILE_RENAME_INFO>()==24);
    assert!(std::mem::offset_of!(FILE_RENAME_INFO,RootDirectory)==8);
    assert!(std::mem::offset_of!(FILE_RENAME_INFO,FileNameLength)==16);
    assert!(std::mem::offset_of!(FILE_RENAME_INFO,FileName)==20);
};
