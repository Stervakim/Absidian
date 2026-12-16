use super::*;
fn reference(x:u32,y:u32)->Option<f32>{
    if x>=8||y>=8{return None;}
    Some([[32.,224.],[96.,160.]][(y/4) as usize][(x/4) as usize]/255.)
}
#[test]
fn twelve_independent_vectors_cover_block_edges_linear_clamp_and_wrap(){
    let cases=[(12,8,false,32),(16,8,false,224),(13,8,false,80),(14,8,false,128),
        (15,8,false,176),(12,14,false,64),(13,13,false,88),(14,14,false,128),
        (-2,8,false,32),(-2,8,true,128),(30,8,false,224),(30,8,true,128)];
    for (x,y,wrap,expected) in cases{
        let mode=if wrap{Address::Wrap}else{Address::Clamp};
        let r=linear(8,8,x,y,mode,&reference).unwrap();
        assert!((r-expected as f32/255.0).abs()<0.00001);
    }
    let p=plan(8,8,&reference).unwrap();
    assert_eq!(p.x,3); assert_eq!(p.y,0); assert_eq!(p.control[0],32.0/255.0); assert_eq!(p.control[1],224.0/255.0);
    assert!(plan(8,8,|_,_|Some(0.5)).is_none());
}
#[test]
fn fresh_arm_witness_rejects_stale_incomplete_tags_and_non_finite(){
    const C:u32=0x9fe80004 ^ ABI;
    let c:[f32;4]=[0.1,0.8,0.325,0.1];
    let mut slots=[[0u8;16];4];
    for (i,s) in slots.iter_mut().enumerate(){
        let o=c[i].to_bits(); let v=o;
        let tag=witness_tag(o,v,i as u32,C);
        for (off,n) in [o,v,i as u32,tag].into_iter().enumerate(){
            s[off*4..off*4+4].copy_from_slice(&n.to_le_bytes());
        }
    }
    let packed=slots.concat();
    assert!(verify(&packed,C,c).is_some());
    assert!(verify(&packed,C^1,c).is_none());
    assert!(verify(&packed[..63],C,c).is_none());
    assert!(verify(&[0x7f;64],C,c).is_none());
    let mut f=packed.clone();let bad=f32::NAN.to_bits();
    f[..4].copy_from_slice(&bad.to_le_bytes());
    f[12..16].copy_from_slice(&witness_tag(bad,c[0].to_bits(),0,C).to_le_bytes());
    assert!(verify(&f,C,c).is_none());
}
