//! Post-entry hardening of the detached one-shot test; not a system policy.
use crate::probe::{enter,INVOCATION_LIMIT};
use std::ptr::null;
use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    System::{
        Console::{GetConsoleMode,GetStdHandle,STD_ERROR_HANDLE,WriteConsoleW},
        Environment::GetCommandLineW,
        LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32,SetDefaultDllDirectories},
        Threading::{ExitProcess,GetCurrentProcess,TerminateProcess},
    },
};

pub(crate) fn run(admitted:impl FnOnce(&str)->u8)->u8{
    // Private mode never needs an unbounded allocation, parsed args,
    // a fallback to current_exe(), environment keys or source-file reads.
    let p=unsafe{GetCommandLineW()};
    if p.is_null(){return 64}
    let mut ascii=[0u8;INVOCATION_LIMIT];
    for index in 0..ascii.len(){
        // SAFETY: GetCommandLineW returns a readable NUL-terminated string.
        // We never read past its first NUL or mutate the string.
        let unit=unsafe{p.add(index).read()};
        if unit==0{return enter(&ascii[..index], restrict_search,install_panic,admitted)}
        if unit>0x7f{return 64}
        ascii[index]=unit as u8;
    }
    64
}

fn restrict_search()->bool{
    // True only when the process-only default is actually set. Does not
    // repair startup imports, installed shims, explicit paths, or symbol search.
    unsafe{SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)!=0}
}

const PANIC_MSG:[u16;12]=[67,65,86,50,32,112,97,110,105,99,13,10]; // CAV2 panic CRLF
fn install_panic(){
    std::panic::set_hook(Box::new(|_|panic_exit()));
}
fn panic_exit()->!{
    // Do not inspect PanicHookInfo, format, allocate, wait on a pipe,
    // run the old hook, unwind/delete scratch, or let std print a backtrace.
    unsafe{
        let err=GetStdHandle(STD_ERROR_HANDLE);
        let mut mode=0;
        if !err.is_null() && err!=INVALID_HANDLE_VALUE && GetConsoleMode(err,&mut mode)!=0{
            let mut written=0;
            let _=WriteConsoleW(err,PANIC_MSG.as_ptr(),PANIC_MSG.len() as u32,&mut written,null());
        }
        // Windows closes owned handles; unfinished scratch remains quarantined.
        // Redirected stderr gets only exit status, no panic output via a pipe.
        let _=TerminateProcess(GetCurrentProcess(),70);
        ExitProcess(70)
    }
}
