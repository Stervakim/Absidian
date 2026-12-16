// SPDX-License-Identifier: GPL-3.0-or-later
use super::mip_ntc_admission::*;
use std::cell::Cell;
use std::ffi::OsStr;

const EXACT: ShapeBits = ShapeBits {
    only_2d: true, one_slice: true, sample_count_one: true, read_only: true, bcn: true,
    consistent: true, width: 512, height: 256, mips: 10,
};
const SOURCE: Source = Source { format: 80, width: 512, height: 256, mips: 10 };

struct Provider(Cell<u64>);
impl CandidateSource for Provider {
    fn consider(&self, source: Source) -> CandidateState {
        self.0.set(self.0.get()+1);
        if source.width == 512 { CandidateState::LocalRejected } else { CandidateState::Pending }
    }
}

#[test]
fn request_is_exact_default_off_with_no_activation_for_partial_values() {
    assert_eq!(N_REASONS, 8);
    assert!(!requested(None));
    for v in ["0","true","on","enabled","01"," 1","1 ","1;cache=on","bcn",""] {
        assert!(!requested(Some(OsStr::new(v))),"{v:?}");
    }
    assert!(requested(Some(OsStr::new("1"))));
}

#[test]
fn boot_off_and_missing_provider_do_not_touch_an_external_source() {
    let calls=Cell::new(0);
    let resolve=||{calls.set(calls.get()+1);None};
    assert!(choose(false,resolve).is_none());
    assert_eq!(calls.get(),0);
    let gate=choose(true,resolve).unwrap();
    assert_eq!(calls.get(),1);
    assert_eq!(gate.classify(Input::Original(OriginalPhase::Complete(SOURCE))), Reason::ProviderUnavailable);
    assert_eq!(gate.classify(Input::Original(OriginalPhase::Deferred)), Reason::WaitingForOriginal);
    assert_eq!(gate.classify(Input::Original(OriginalPhase::Incomplete)), Reason::IncompleteOriginal);
    assert_eq!(gate.classify(Input::MissingOriginal), Reason::MissingOriginal);
    assert_eq!(gate.classify(Input::NotApplicable), Reason::NotApplicable);
    assert_eq!(gate.classify(Input::Stale), Reason::Stale);
}

#[test]
fn only_native_looking_cpu_complete_source_is_considered_and_failure_is_local() {
    let provider=Provider(Cell::new(0));
    let g=choose(true,||Some(&provider)).unwrap();
    for input in [Input::MissingOriginal,Input::NotApplicable,Input::Stale,
                  Input::Original(OriginalPhase::Deferred),Input::Original(OriginalPhase::Incomplete)] {
        let _=g.classify(input);
    }
    assert_eq!(provider.0.get(),0);
    assert_eq!(g.classify(Input::Original(OriginalPhase::Complete(SOURCE))),Reason::ProviderRejectedTexture);
    let other=Source { width: 1024, ..SOURCE };
    assert_eq!(g.classify(Input::Original(OriginalPhase::Complete(other))),Reason::AwaitingRendererEvidence);
    assert_eq!(provider.0.get(),2);
}

#[test]
fn unknown_or_invalid_shape_never_reaches_probe() {
    assert!(plausible(&EXACT));
    for bad in [ShapeBits { only_2d: false, ..EXACT },ShapeBits { one_slice: false, ..EXACT },
                ShapeBits { sample_count_one: false, ..EXACT },ShapeBits { read_only: false, ..EXACT },
                ShapeBits { bcn: false, ..EXACT },ShapeBits { consistent: false, ..EXACT },
                ShapeBits {width: 0,..EXACT},ShapeBits {height:0,..EXACT},ShapeBits {mips:0,..EXACT},
                ShapeBits {mips:11,..EXACT}] {
        assert!(!plausible(&bad));
    }
}
