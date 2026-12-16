// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use std::io::{Cursor, Read};
use std::sync::OnceLock;

// Port of our owned C1 field and nearest-BC4 encoder (roughness.py, SHA-256
// 2ecc657714fa3c268c5453ba43346d26e67c67822be25e28a838d8e09856246d).
// Pin both against the independent previously authored reference files.
fn control(second: bool) -> &'static [u8] {
    static A: OnceLock<Vec<u8>> = OnceLock::new();
    static B: OnceLock<Vec<u8>> = OnceLock::new();
    let result = if second { &B } else { &A };
    result.get_or_init(|| {
        let field = |u: i32, v: i32| {
            let (x,y) = if second { (u+3584, v+3840) } else { (u,v) };
            let delta = match (u/128+2*(v/128))%4 {
                0 => match (3*u+5*v)%32 {
                    0..=1 => 38, 2..=4 => -18, d => (d-16).div_euclid(2),
                },
                1 => if (u/2+v/2)%2 != 0 {22} else {-22},
                2 => if (11*u+13*v)%41 == 0 {-56} else {u%32-12},
                _ => if (u+2*v)%64 < 32 {22} else {-16},
            };
            (56+(3*x+7*y)/256+delta).clamp(4,250)
        };
        let mut bytes = Vec::new();
        for y in (0..256).step_by(4) {
            for x in (0..512).step_by(4) {
                let v: [i32;16] = std::array::from_fn(|i|field(x+i as i32%4,y+i as i32/4));
                let (a,b) = (*v.iter().max().unwrap(), *v.iter().min().unwrap());
                let palette: [i32;8] = std::array::from_fn(|i|match i as i32 {
                    0 => a, 1 => b, n if a>b => ((8-n)*a+(n-1)*b+3)/7,
                    6 => 0, 7 => 255, n => ((6-n)*a+(n-1)*b+2)/5,
                });
                let mut packed = 0u64;
                for (i,c) in v.iter().enumerate() {
                    let nearest = (0..8).min_by_key(|j|(c-palette[*j]).abs()).unwrap();
                    packed |= (nearest as u64) << (3*i);
                }
                bytes.extend_from_slice(&[a as u8,b as u8]);
                bytes.extend_from_slice(&packed.to_le_bytes()[..6]);
            }
        }
        let expected = if second { "b02b7f34072a36d021134d1d983030eb021208173b9a45c80e8637ca40e9c9e8" }
            else { "c18b9a21ba3438737b3eaaad0b69f22226cc0c1e7f52a18d3f92114d8967a5f9" };
        assert_eq!(sha(&bytes), expected);
        bytes
    })
}

fn approved() -> Request<'static> { Request::owned_a(control(false)).unwrap() }
fn observe(c: &Catalog, t: &mut Totals, o: &Owned) -> Reason {
    match c.observe(t, o, Health::OriginalAvailable) {
        Decision::Original(same, why) => { assert!(std::ptr::eq(o,same)); why },
        Decision::Stop => panic!("healthy original blocked"),
    }
}

#[test]
fn material_is_bound_to_original_bcn_rows_not_just_dimensions() {
    assert!(Request::owned_a(control(true)).is_err());
    let mut changed = control(false).to_vec();
    *changed.last_mut().unwrap() ^= 1;
    assert!(Request::owned_a(&changed).is_err());
    assert!(Request::owned_a(&changed[..65535]).is_err());
    let req = approved();
    let a = Owned::from_bc4(control(false), Swizzle::SW_64KB_S, SRV, Some(C1)).unwrap();
    let b = Owned::from_bc4(control(true), Swizzle::SW_4KB_S, SRV, Some(C1)).unwrap();
    assert_eq!(req.key,key(&a).unwrap());
    assert_ne!(req.key,key(&b).unwrap());
}

#[test]
fn exact_srv_component_map_and_semantics_change_the_key() {
    let a = control(false);
    let req = approved();
    for (i,word) in [(2,5761),(5,u32::MAX),(7,0.5f32.to_bits())] {
        let mut srv = SRV;
        srv[i] = word;
        let other = Owned::from_bc4(a, Swizzle::LINEAR,srv,Some(C1)).unwrap();
        assert_ne!(req.key,key(&other).unwrap());
    }
    let b = Binding { material: "abcent-roughness-c1-4096-v1/B", ..C1 };
    let other = Owned::from_bc4(a,Swizzle::LINEAR,SRV,Some(b)).unwrap();
    assert_ne!(req.key,key(&other).unwrap());
    let other = Owned::from_bc4(a,Swizzle::LINEAR,SRV,None).unwrap();
    assert_eq!(key(&other),Err(Reason::NoRole));
    let b = Binding { role: "metalness", ..C1 };
    let other = Owned::from_bc4(a,Swizzle::LINEAR,SRV,Some(b)).unwrap();
    assert_eq!(key(&other),Err(Reason::Unsupported));
}

struct PanicIfRead;
impl Read for PanicIfRead {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> { panic!("unexpected payload read") }
}
#[test]
fn canonical_policy_cannot_be_overridden_by_manifest_bytes() {
    let req = approved();
    let a = Owned::from_bc4(control(false),Swizzle::LINEAR,SRV,Some(C1)).unwrap();
    let m = req.manifest();
    for bytes in [m[..m.len()-1].to_vec(),[&m[..],b"\n"].concat(),[&m[..],&m[..]].concat()] {
        let mut catalog = Catalog::default();
        catalog.mount(&req, &bytes,Some(&mut PanicIfRead));
        assert_eq!(observe(&catalog,&mut Totals::default(),&a),Reason::ManifestRejected);
    }
    for i in 0..m.len() {
        let mut bytes=m.clone(); bytes[i] ^= 1;
        let mut catalog = Catalog::default();
        catalog.mount(&req,&bytes,Some(&mut PanicIfRead));
        assert_eq!(observe(&catalog,&mut Totals::default(),&a),Reason::ManifestRejected);
    }
}

#[test]
fn missing_ntc_is_not_unsupported_or_a_runtime_failure() {
    let req = approved();
    let a = Owned::from_bc4(control(false), Swizzle::LINEAR, SRV,Some(C1)).unwrap();
    let mut c = Catalog::default();
    let mut totals = Totals::default();
    assert_eq!(observe(&c,&mut totals,&a),Reason::NoManifest);
    c.mount(&req,&req.manifest(),None);
    assert_eq!(observe(&c,&mut totals,&a),Reason::MissingAsset);
    c.mount(&req,&req.manifest(),Some(&mut PanicIfRead));
    assert_eq!(observe(&c,&mut totals,&a),Reason::Ambiguous);
    assert_eq!(totals.observed,3);
    assert_eq!(totals.originals,3);
}

#[test]
fn no_payload_or_source_substitution_with_equally_sized_wrong_bytes() {
    let req = approved();
    let a = Owned::from_bc4(control(false),Swizzle::LINEAR,SRV,Some(C1)).unwrap();
    for (n,expected) in [(0,Reason::AssetLength), (65536,Reason::AssetLength),
                         (NTEX_BYTES-1,Reason::AssetLength), (NTEX_BYTES,Reason::AssetHash),
                         (NTEX_BYTES+1,Reason::AssetLength)] {
        let mut invalid = Cursor::new(control(true).repeat(4));
        let mut c = Catalog::default();
        c.mount(&req,&req.manifest(), Some(&mut (&mut invalid).take(n as u64)));
        assert_eq!(observe(&c,&mut Totals::default(),&a),expected);
        assert!(invalid.position() <= NTEX_BYTES as u64 + 1);
    }
}

#[test]
fn short_reads_hash_the_same_snapshot_and_never_report_bad_io_as_a_miss() {
    struct Bytewise<'a>(&'a [u8]);
    impl Read for Bytewise<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(&mut buf[..1])
        }
    }
    let original = control(false);
    let snap = exact(&mut Bytewise(original),65536).unwrap();
    assert_eq!(sha(&snap),BC4_SHA);
    struct Fault;
    impl Read for Fault {
        fn read(&mut self,_:&mut [u8])->std::io::Result<usize>{Err(std::io::ErrorKind::Other.into())}
    }
    let req = approved();
    let mut cat=Catalog::default();
    cat.mount(&req,&req.manifest(),Some(&mut Fault));
    let a=Owned::from_bc4(original,Swizzle::LINEAR,SRV,Some(C1)).unwrap();
    assert_eq!(observe(&cat,&mut Totals::default(),&a),Reason::AssetRead);
}

#[test]
fn full_coverage_and_no_local_fallback_after_device_loss() {
    let req = approved();
    let mut c = Catalog::default();
    c.mount(&req,&req.manifest(),None);
    let a = Owned::from_bc4(control(false),Swizzle::LINEAR,SRV,Some(C1)).unwrap();
    let other = Owned::from_bc4(control(true),Swizzle::LINEAR,SRV,Some(C1)).unwrap();
    let unknown = Owned::from_bc4(control(true),Swizzle::LINEAR,SRV,None).unwrap();
    let unsupported = Owned::from_bc4(control(false),Swizzle::LINEAR,SRV,Some(Binding{role:"AO",..C1})).unwrap();
    let mut totals = Totals::default();
    for _ in 0..4097 {
        for s in [&a,&other,&unknown,&unsupported] { let _=observe(&c,&mut totals,s); }
    }
    assert_eq!(totals.observed,16388);
    assert_eq!(totals.originals,16388);
    for why in [Reason::MissingAsset,Reason::NoManifest,Reason::NoRole,Reason::Unsupported] {
        assert_eq!(totals.reasons[why as usize],4097);
    }
    assert!(matches!(c.observe(&mut totals,&a,Health::Stop),Decision::Stop));
    assert_eq!(totals.originals,16388);
    assert_eq!(totals.stopped,1);
    assert_eq!(totals.observed,16389);
    a.link.conflict();
    assert_eq!(observe(&c,&mut totals,&a),Reason::Unresolved);
    assert_eq!(totals.reasons.iter().sum::<u64>(),totals.originals);
}

#[test]
fn size_disqualifies_c1_even_if_exact_ntc_arrives() {
    assert_eq!(C1_POLICY.eligibility(),Reason::PayloadLargerThanBcn);
    assert_eq!(NTEX_BYTES,248252);
    assert_eq!(NTEX_BYTES-65536,182716);
}

#[test]
fn revoked_link_rejects_descriptor_before_opening_ntc() {
    let req = approved();
    let m = req.manifest();
    req.source.link.conflict();
    let mut catalog=Catalog::default();
    catalog.attach::<Cursor<Vec<u8>>>(&req,&m,||panic!("after conflict"));
    let other=Owned::from_bc4(control(false),Swizzle::SW_64KB_S,SRV,Some(C1)).unwrap();
    assert_eq!(observe(&catalog,&mut Totals::default(),&other),Reason::Unresolved);
}

#[test]
fn wrong_manifest_and_bad_asset_do_not_poison_other_originals() {
    let req=approved();
    let b=Owned::from_bc4(control(true),Swizzle::SW_4KB_S,SRV,Some(CORNER_B)).unwrap();
    assert_eq!(sha(b.original),BC4_B_SHA);
    let mut catalog=Catalog::default();
    catalog.attach::<Cursor<Vec<u8>>>(&req,b"{}",||panic!("forged descriptor"));
    let mut totals=Totals::default();
    assert_eq!(observe(&catalog,&mut totals,&b),Reason::NoManifest);
    assert_eq!(observe(&catalog,&mut totals,&req.source),Reason::ManifestRejected);
    assert_eq!(observe(&catalog,&mut totals,&b),Reason::NoManifest);
    assert_eq!(totals.originals,3);
}

#[test]
fn exact_private_descriptor_and_profile_are_stable() {
    let req=approved();
    assert_eq!(sha(PROFILE.as_bytes()),"6b1b5f8584daf7773fed6027964b8883fb103a6651b00c565c7923ba26ff2a17");
    assert_eq!(sha(&req.manifest()),"0210ba785a3702e44782b881e7c2978a27e806ae6a8d9d71e0ac8180a3b80267");
}
