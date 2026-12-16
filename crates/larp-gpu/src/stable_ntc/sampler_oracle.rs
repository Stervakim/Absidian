// SPDX-License-Identifier: GPL-3.0-or-later
use super::publication_policy::Samples;
pub(super) const ABI:u32=0x41534332;
pub(super) const BYTES:usize=64;
pub(super) const MIX:u32=0x6d8fa1bb;
pub(super) struct Plan {pub(super) x:u32,pub(super) y:u32,pub(super) control:[f32;4]}
#[derive(Clone,Copy)]
pub(super) enum Address { Clamp, #[cfg(test)] Wrap }
fn address(v:i32,len:u32,m:Address)->Option<u32>{
    if len==0 || len>8192{return None;}
    Some(match m{Address::Clamp=>v.clamp(0,len as i32-1) as u32,
        #[cfg(test)] Address::Wrap=>v.rem_euclid(len as i32) as u32})
}
/// x and y in quarter texel-centre units. This interpolates from authored
/// independent BC4-decoded texels; never uses a GPU output as input.
fn linear<F:Fn(u32,u32)->Option<f32>>(w:u32,h:u32,x:i32,y:i32,mode:Address,texels:&F)->Option<f32>{
    let i=x.div_euclid(4);let j=y.div_euclid(4);
    let dx=x.rem_euclid(4) as f32*0.25;let dy=y.rem_euclid(4) as f32*0.25;
    let r=|a,b|texels(address(a,w,mode)?,address(b,h,mode)?);
    let points=[r(i,j)?,r(i+1,j)?,r(i,j+1)?,r(i+1,j+1)?];
    if !points.iter().all(|v|(0.0..=1.0).contains(v)){return None;}
    Some((1.0-dy)*((1.0-dx)*points[0]+dx*points[1])+dy*((1.0-dx)*points[2]+dx*points[3]))
}
pub(super) fn plan(w:u32,h:u32,texels:impl Fn(u32,u32)->Option<f32>)->Option<Plan>{
    // Exact texel centres and fractions in this single-mip engineering subset.
    // No blanket texture count limit; other shapes fall back until qualified.
    if !(8..=8192).contains(&w)||!(4..=8192).contains(&h)||!w.is_power_of_two()||!h.is_power_of_two(){
        return None;
    }
    for y in 0..h{
        for b in (4..w).step_by(4){
            let x=b-1;
            let (a,c)=(texels(x,y)?,texels(b,y)?);
            if !(0.0..=1.0).contains(&a)||!(0.0..=1.0).contains(&c){return None;}
            if (a-c).abs()<16.0/255.0{continue;}
            let fy=(y*4) as i32;
            return Some(Plan{x,y,control:[a,c,
                linear(w,h,(x*4+1) as i32,fy,Address::Clamp,&texels)?,
                linear(w,h,-2,fy,Address::Clamp,&texels)?]});
        }
    }
    None
}
pub(super) fn witness_tag(o:u32,c:u32,case:u32,nonce:u32)->u32{
    o^c.rotate_left(13)^case^nonce^MIX
}
pub(super) fn read_tagged(buf:&[u8],nonce:u32,control:[f32;4])->Option<Samples>{
    if nonce==0||buf.len()!=BYTES{return None;}
    let mut orig=[0.0;4];let mut new=[0.0;4];
    for (i,p) in buf.chunks_exact(16).enumerate(){
        let u=|n:usize|u32::from_le_bytes(p[n..n+4].try_into().unwrap());
        let (o,c,case,tag)=(u(0),u(4),u(8),u(12));
        if case!=i as u32 || tag!=witness_tag(o,c,case,nonce){return None;}
        (orig[i],new[i])=(f32::from_bits(o),f32::from_bits(c));
    }
    if !orig.into_iter().chain(new).all(|v|(0.0..=1.0).contains(&v)){return None;}
    Some(Samples{control,original:orig,candidate:new})
}
#[cfg(test)]
fn verify(buf:&[u8],nonce:u32,control:[f32;4])->Option<Samples>{
    let out=read_tagged(buf,nonce,control)?;
    out.valid().then_some(out)
}
#[cfg(test)]
#[path="sampler_oracle_tests.rs"]
mod tests;
