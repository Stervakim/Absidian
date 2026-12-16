use super::*;
const T:ViewFacts=ViewFacts{format:80,dimension:4,mapping:5768,first:0,count:1,plane:0,clamp_bits:0};
#[test] fn exact_sample_descriptor_not_related_layout(){
    assert!(T.canonical());
    for bad in [ViewFacts{format:79,..T},ViewFacts{format:81,..T},ViewFacts{mapping:0,..T},
        ViewFacts{dimension:5,..T},ViewFacts{first:1,..T},ViewFacts{count:2,..T},
        ViewFacts{plane:1,..T},ViewFacts{clamp_bits:f32::NAN.to_bits(),..T}] {assert!(!bad.canonical());}
}
#[test] fn revision_closes_old_candidate_even_after_content_settles_again(){
    let rev=Revision::new();
    let captured=rev.get().unwrap();assert_eq!(captured,1);
    assert!(rev.still(captured));rev.invalidate();assert!(!rev.still(captured));
    let next=rev.get().unwrap();assert_eq!(next,2);
    assert!(rev.still(next));
    rev.0.store(u64::MAX-1,std::sync::atomic::Ordering::Release);
    rev.invalidate();assert!(rev.get().is_none());rev.invalidate();assert!(rev.get().is_none());
}
#[test] fn equivalent_samples_not_non_finite_unknown_or_substitute_the_expected(){
    let valid=Samples{control:[0.36,0.27,0.0,0.93],original:[0.36,0.276,0.0,0.93],candidate:[0.36,0.276,0.0,0.93]};
    assert!(valid.valid());
    for bad in [Samples{control:[0.0;4],..valid},Samples{original:[f32::NAN;4],..valid},
        Samples{candidate:[0.6;4],..valid},Samples{control:[0.4;4],original:[0.4;4],candidate:[0.4;4]}]{
        assert!(!bad.valid());
    }
}
