// SPDX-License-Identifier: GPL-3.0-or-later
#[path = "../src/stable_ntc/host_contract.rs"]
mod host_contract;
use host_contract::*;

const OWNER: Owner = Owner {device: 42, luid: 17, generation: 1};
const HEALTHY: HostFacts = HostFacts {owner: OWNER, alive: true, sm66: true, binding2: true,
    latent: true, linear: true, bc4_blocks: true, bc4_sample: true};

#[test]
fn same_real_owner_only_after_actual_loaded_stable_core_attestation() {
    assert_eq!(check_host(620, true, OWNER, HEALTHY), Ok(()));
    assert_eq!(check_host(620, false, OWNER, HEALTHY), Err(Gate::Runtime));
    for sdk in [0,619,621,722] {
        assert_eq!(check_host(sdk, true, OWNER, HEALTHY), Err(Gate::Runtime));
    }
    for owner in [Owner{device:43,..OWNER},Owner{luid:18,..OWNER},Owner{generation:2,..OWNER}] {
        assert_eq!(check_host(620, true, OWNER, HostFacts{owner,..HEALTHY}), Err(Gate::Owner));
    }
    assert_eq!(check_host(620, true, OWNER, HostFacts{alive:false,..HEALTHY}), Err(Gate::Removed));
}

#[test]
fn missing_exact_format_or_shader_support_stays_closed() {
    for facts in [HostFacts{sm66:false,..HEALTHY},HostFacts{binding2:false,..HEALTHY},
                  HostFacts{latent:false,..HEALTHY},HostFacts{linear:false,..HEALTHY},
                  HostFacts{bc4_blocks:false,..HEALTHY},HostFacts{bc4_sample:false,..HEALTHY}] {
        assert_eq!(check_host(620, true, OWNER, facts), Err(Gate::Unsupported));
    }
}

#[test]
fn native_bc4_mip_shape_uses_existing_policy_not_an_artificial_texture_quota() {
    let a = Shape { width: 512, height: 256, mips: 10, mip: 9, slot: 0 };
    assert!(a.valid());
    assert!(Shape{width:16384,height:16384,mips:15,mip:14,slot:23}.valid());
    for invalid in [Shape{width:0,..a},Shape{width:16385,..a},Shape{height:0,..a},
                    Shape{mips:11,..a},Shape{mip:10,..a},Shape{mips:0,..a},Shape{slot:u32::MAX,..a}] {
        assert!(!invalid.valid());
    }
}
