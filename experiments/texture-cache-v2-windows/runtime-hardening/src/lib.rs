pub type Digest = [u8;32];
pub const INDEX:usize=124;
pub const ENTRY:u64=4*1024*1024;

#[derive(Debug, PartialEq, Eq)]
pub enum Route { Original }
pub fn route(_: bool) -> Route { Route::Original }

pub fn crc(data:&[u8])->u32 {
    !data.iter().fold(!0u32, |mut c,b|{c^=u32::from(*b); for _ in 0..8 { c=(c>>1)^(0xedb8_8320 & 0u32.wrapping_sub(c&1)); } c})
}
pub fn diagnostic_valid(index:&[u8], data:&[u8], key:Digest, expected:Digest, len:u64,
    sha:impl Fn(&[u8])->Option<Digest>)->bool {
    if index.len()!=INDEX || len==0 || len>ENTRY || data.len() as u64!=len
       || key==[0;32] || expected==[0;32] || &index[..8]!=b"ABDSV2\x01\0"
       || index[8..40]!=key || index[40..48]!=0u64.to_le_bytes()
       || index[48..56]!=len.to_le_bytes() || index[56..88]!=expected
       || index[88..92]!=crc(data).to_le_bytes(){return false;}
    sha(&index[..92]).is_some_and(|hash|hash==index[92..]) && sha(data)==Some(expected)
}
#[cfg(windows)] pub mod win;

#[cfg(test)]
mod tests {
    use super::*;
    fn fake(b:&[u8])->Option<Digest>{
        let mut d=[0u8;32]; for (i,&v) in b.iter().enumerate(){d[i%32]=d[i%32].wrapping_add(v);} Some(d)
    }
    #[test] fn inspection_does_not_authorize_route() {
        let data=b"RGBA";let key=[1;32];let out=fake(data).unwrap();let mut b=[0u8;124];
        b[..8].copy_from_slice(b"ABDSV2\x01\0");b[8..40].copy_from_slice(&key);
        b[48..56].copy_from_slice(&4u64.to_le_bytes());b[56..88].copy_from_slice(&out);
        b[88..92].copy_from_slice(&crc(data).to_le_bytes());
        let h=fake(&b[..92]).unwrap();b[92..].copy_from_slice(&h);
        assert!(diagnostic_valid(&b,data,key,out,4,fake));
        assert_eq!(route(true),Route::Original);
        assert!(!diagnostic_valid(&b,data,key,out,u64::MAX,fake));
        assert!(!diagnostic_valid(&b[..123],data,key,out,4,fake));
        assert!(!diagnostic_valid(&b,b"XXXX",key,out,4,fake));
        b[40]=1;let h=fake(&b[..92]).unwrap();b[92..].copy_from_slice(&h);
        assert!(!diagnostic_valid(&b,data,key,out,4,fake));
    }
}

#[cfg(any(test,windows))]
mod lease;

#[cfg(any(test, all(windows, feature="scratch-diagnostic")))]
mod ledger;
#[cfg(all(windows, feature="scratch-diagnostic"))]
mod cav2_windows;

#[cfg(any(test, all(windows, feature="scratch-diagnostic")))]
mod probe;
#[cfg(all(windows,feature="scratch-diagnostic"))]
mod scope;
#[cfg(all(windows,feature="scratch-diagnostic"))]
pub use cav2_windows::run_scratch_diagnostic;

#[cfg(all(windows,feature="scratch-diagnostic"))]
mod native_entry;
