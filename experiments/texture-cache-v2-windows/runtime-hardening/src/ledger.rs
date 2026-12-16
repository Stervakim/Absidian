#![allow(dead_code)]
use crate::{Digest,ENTRY,INDEX,crc,diagnostic_valid};
const MAGIC:&[u8;8]=b"CAV2\x01\0\0\0";
pub const RECORD:usize=INDEX+8;
pub enum Intent { Off, Unknown, AcknowledgedOn }
#[derive(Debug,PartialEq,Eq)] pub enum End { Off, Invalid, Admission, Busy, Io, Collision, RenameRefused, Verify, Interrupted, DurabilityUnknown }
pub trait Scratch {
    fn stage_segment(&mut self, bytes:&[u8])->Result<(),End>;
    fn flush_segment(&mut self)->Result<(),End>;
    fn name_segment(&mut self)->Result<(),End>;
    fn stage_index(&mut self, index:&[u8;RECORD])->Result<(),End>;
    fn flush_index(&mut self)->Result<(),End>;
    fn name_index(&mut self)->Result<(),End>;
    fn verify(&mut self, data:&[u8], index:&[u8;RECORD])->Result<(),End>;
}
pub fn write_one<S:Scratch>(intent:Intent, key:Digest, bytes:&[u8], hash:impl Fn(&[u8])->Option<Digest>,
    open:impl FnOnce()->Result<S,End>)->End{
    if !matches!(intent,Intent::AcknowledgedOn){return End::Off}
    if bytes.is_empty()||bytes.len() as u64>ENTRY||key==[0;32]{return End::Invalid}
    let Some(digest)=hash(bytes) else{return End::Invalid};
    if digest==[0;32]{return End::Invalid}
    let mut inner=[0u8;INDEX];
    inner[..8].copy_from_slice(b"ABDSV2\x01\0");
    inner[8..40].copy_from_slice(&key);
    inner[48..56].copy_from_slice(&(bytes.len() as u64).to_le_bytes());
    inner[56..88].copy_from_slice(&digest);
    inner[88..92].copy_from_slice(&crc(bytes).to_le_bytes());
    let Some(idx)=hash(&inner[..92]) else{return End::Invalid}; inner[92..].copy_from_slice(&idx);
    if !diagnostic_valid(&inner,bytes,key,digest,bytes.len() as u64,&hash){return End::Verify}
    let mut record=[0;RECORD];record[..8].copy_from_slice(MAGIC);record[8..].copy_from_slice(&inner);
    let go=(||{
        let mut s=open()?;
        s.stage_segment(bytes)?;s.flush_segment()?;s.name_segment()?;
        s.stage_index(&record)?;s.flush_index()?;s.name_index()?;
        s.verify(bytes,&record)?;
        Ok(End::DurabilityUnknown)
    })();
    go.unwrap_or_else(|e|e)
}

#[cfg(test)]
mod tests{
    use super::*;
    use std::cell::RefCell;
    struct Model<'a>{calls:&'a RefCell<Vec<u8>>,fail:u8}
    impl Model<'_>{fn op(&mut self,p:u8)->Result<(),End>{self.calls.borrow_mut().push(p);if self.fail==p{Err(End::Collision)}else{Ok(())}}}
    impl Scratch for Model<'_>{
        fn stage_segment(&mut self,_:&[u8])->Result<(),End>{self.op(1)}
        fn flush_segment(&mut self)->Result<(),End>{self.op(2)}
        fn name_segment(&mut self)->Result<(),End>{self.op(3)}
        fn stage_index(&mut self,i:&[u8;RECORD])->Result<(),End>{assert_eq!(&i[..8],MAGIC);self.op(4)}
        fn flush_index(&mut self)->Result<(),End>{self.op(5)}
        fn name_index(&mut self)->Result<(),End>{self.op(6)}
        fn verify(&mut self,_:&[u8],_:&[u8;RECORD])->Result<(),End>{self.op(7)}
    }
    fn fake(i:&[u8])->Option<Digest>{let mut out=[1u8;32];for (n,b) in i.iter().enumerate(){out[n%32]^=*b;}Some(out)}
    #[test]fn off_or_unknown_neither_hashes_nor_opens(){
        for i in [Intent::Off,Intent::Unknown]{
            assert_eq!(write_one::<Model>(i,[1;32],b"toy",|_|panic!(),||panic!()),End::Off);
        }
    }
    #[test]fn invalid_before_open(){
        for b in [&[][..], &vec![0;ENTRY as usize+1][..]]{
            assert_eq!(write_one::<Model>(Intent::AcknowledgedOn,[1;32],b,|_|panic!(),||panic!()),End::Invalid);
        }
    }
    #[test]fn order_and_faults_never_claim_durability(){
        for fail in 0..=7{
            let calls=RefCell::new(Vec::new());
            let end=write_one(Intent::AcknowledgedOn,[1;32],b"toy",fake,||Ok(Model{calls:&calls,fail}));
            assert_eq!(end,if fail==0{End::DurabilityUnknown}else{End::Collision});
            assert_eq!(*calls.borrow(),(1..=if fail==0{7}else{fail}).collect::<Vec<_>>());
        }
    }
}
