// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

const LIVE: ProbeFacts = ProbeFacts { same_generation: true, same_material: true, alive: true };

#[test]
fn submit_signal_and_exact_completed_value_are_required_before_readback() {
    let signalled = Submit::Signalled;
    assert_eq!(readback_gate(signalled, 1, LIVE, 0), Err(Wait::Pending));
    assert_eq!(readback_gate(signalled, 1, LIVE, 1), Ok(()));
    assert_eq!(readback_gate(signalled, 1, LIVE, 2), Err(Wait::UntrustedFence));
    for v in [0, 1, u64::MAX] {
        assert_eq!(readback_gate(Submit::Uncertain, 1, LIVE, v), Err(Wait::RestartRequired));
    }
    assert_eq!(readback_gate(signalled, 1, LIVE, u64::MAX), Err(Wait::DeviceRemoved));
}

#[test]
fn completed_counter_does_not_authorize_wrong_generation_material_or_removed_gpu() {
    assert_eq!(readback_gate(Submit::Signalled, 1, ProbeFacts{alive:false,..LIVE},1),Err(Wait::DeviceRemoved));
    assert_eq!(readback_gate(Submit::Signalled, 1, ProbeFacts{same_generation:false,..LIVE},1),Err(Wait::Owner));
    assert_eq!(readback_gate(Submit::Signalled, 1, ProbeFacts{same_material:false,..LIVE},1),Err(Wait::Material));
    assert!(!retire(Submit::Uncertain, true, 1));
    assert!(!retire(Submit::Signalled, false, 1));
    assert!(!retire(Submit::Signalled, true, u64::MAX));
    assert!(retire(Submit::Signalled, true, 1));
}

#[test]
fn rgba_rows_use_only_active_bytes_and_reject_bad_driver_footprints() {
    let plan = Rows::new(4, 3, 0, 256, 64, 3, 576).unwrap();
    let mut pad=[0u8;576];
    pad[0]=1;pad[256]=2;pad[512]=3;
    let counts=plan.active(&pad).unwrap().map(|pixels| (pixels.len(),pixels[0])).collect::<Vec<_>>();
    assert_eq!(counts,[(64,1),(64,2),(64,3)]);
    assert!(plan.active(&pad[..575]).is_none());
    assert!(Rows::new(4,3,1,256,64,3,577).is_none());
    assert!(Rows::new(4,3,0,64,64,3,576).is_none());
    assert!(Rows::new(4,3,0,256,48,3,576).is_none());
    assert!(Rows::new(4,3,0,256,64,2,576).is_none());
    assert!(Rows::new(4,3,0,256,64,3,u64::MAX).is_none());
}

#[test]
fn owners_are_armed_before_the_queue_call_even_if_tracking_panics_or_signal_fails() {
    struct Owned<'a>(&'a std::cell::Cell<u8>);
    impl Drop for Owned<'_> { fn drop(&mut self) { self.0.set(self.0.get()+1); } }
    use std::{cell::Cell, panic::{AssertUnwindSafe, catch_unwind}};
    let drops=Cell::new(0);
    let ok=armed_submit(Owned(&drops), |_| Ok::<_,()>(())).expect("signal accepted");
    assert_eq!(drops.get(),0);
    drop(ok);
    assert_eq!(drops.get(),1);
    assert!(armed_submit(Owned(&drops), |_| Err("Signal after Execute")).is_err());
    assert_eq!(drops.get(),1);
    let panicked=catch_unwind(AssertUnwindSafe(|| {
        let _:Result<Owned<'_>,()> = armed_submit(Owned(&drops), |_| panic!("tracking unwind"));
    }));
    assert!(panicked.is_err());
    assert_eq!(drops.get(),1);
}

#[test]
fn unwritten_marker_and_nonfinite_roughness_are_not_readback_evidence() {
    fn pixel(r:f32)->[u8;16] { let mut p=[0u8;16];p[..4].copy_from_slice(&r.to_le_bytes());p }
    assert!(r_unorm_row(&pixel(0.0)));
    assert!(r_unorm_row(&pixel(1.0)));
    assert!(!r_unorm_row(&pixel(17.25)));
    assert!(!r_unorm_row(&pixel(-0.1)));
    assert!(!r_unorm_row(&pixel(f32::NAN)));
    assert!(!r_unorm_row(&pixel(f32::INFINITY)));
    assert!(!r_unorm_row(&[1;15]));
    assert!(!r_unorm_row(&[]));
}
