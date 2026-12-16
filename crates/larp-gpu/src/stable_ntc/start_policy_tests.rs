// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

fn settings(key:&str) -> Option<OsString> {
    let v=match key {
        "LARP_RESOLUTION"=>"3840x2160", "LARP_UPSCALER"=>"dlss",
        "LARP_UPSCALER_SCALE"=>"balanced", "LARP_FRAME_GENERATOR"=>"dlss",
        "LARP_FRAME_GENERATION"=>"2x", "ABCENT_NTC_READY"=>"1",
        "ABCENT_PROFILE_VERIFIED"=>"1",
        _=>return None,
    };
    Some(v.into())
}

#[test]
fn apparent_complete_profile_is_only_an_advisory_request_not_runtime_authority() {
    let target=Profile::read(true,true,settings);
    assert!(target.requested && target.matches);
    let status=Status::cold(target);
    assert_eq!(status.block(),Block::AwaitingRuntimeAsset);
    for code in ["\"requested\":true","\"profile_match\":true","\"effective_ntc\":false","\"play_allowed\":false",
                 "\"effective_cache_v2\":false"] {
        assert!(status.json().contains(code));
    }
    assert!(status.require_game().is_err());
}

#[test]
fn mismatched_profile_or_interposer_is_rejected_without_device_work() {
    for name in ["LARP_RESOLUTION","LARP_UPSCALER","LARP_UPSCALER_SCALE","LARP_FRAME_GENERATOR",
                 "LARP_FRAME_GENERATION","LARP_MFG_UNLOCKER","LARP_XESS_FG","LARP_DLSS_INT8","LARP_WARP"] {
        let p=Profile::read(true,true,|k| if k==name {Some("invalid".into())} else {settings(k)});
        assert_eq!(p.require_target(),Err(Block::ProfileMismatch),"{name}");
        assert!(Status::cold(p).require_game().is_err(),"{name}");
    }
    assert_eq!(Profile::read(false,true,settings).require_target(),Err(Block::ProfileMismatch));
    assert_eq!(Profile::read(true,false,settings).require_target(),Err(Block::NotRequested));
}

#[test]
fn even_positive_native_description_or_verified_readback_cannot_publish_or_unlock_play() {
    let p=Profile::read(true,true,settings);
    for (proof,block) in [(Progress::CpuPrepared,Block::AwaitingReadback),
        (Progress::ReadbackOnly,Block::AwaitingPublicationAndSample),(Progress::Stale,Block::ProofStale)] {
        let s=Status::after_native(p,proof);
        assert_eq!(s.block(),block);
        assert_eq!(s.require_game(),Err(block));
        assert!(s.json().contains("\"effective_ntc\":false"));
    }
}

#[test]
fn an_equal_value_from_another_native_link_cannot_borrow_its_readback() {
    let a=Box::new([7u8;32]);
    let b=Box::new([7u8;32]);
    assert_eq!(a,b);
    assert!(same_link(a.as_ref(),a.as_ref()));
    assert!(!same_link(a.as_ref(),b.as_ref()));
}
