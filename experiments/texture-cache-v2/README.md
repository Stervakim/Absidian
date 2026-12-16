# Experimental Texture Cache v2 (CAV2), source checkpoint 0010

This caches CPU detiling results for original BCn blocks, not NTC data. It is off by default and is not a playable build or corresponding source for any release binary. Do not apply these patches to the public Alpha branch: patches 0009 and 0010 are a historical sequence against an unpublished prior engine tree, identified in the tree records. The standalone synthetic harness under tests/ can be built without that engine tree. Separate Windows scratch probes called Reopen and Runtime Hardening are not successors to this engine patch and are not included.

The harness needs the pinned Cargo dependencies and Linux OpenSSL for SHA-256. To reproduce with the dependencies already cached, use cargo test --locked --offline --lib from tests/. Windows cross-target metadata checks do not prove native storage behavior. This export includes no execution logs or results. It does not establish native Windows compatibility, game readiness or performance.

Preserves VODKA attribution (https://github.com/skuza-oss/vodka) and the included GNU GPL v3 license. The copied layout source under tests/exact/ retains its AMD Mesa addrlib MIT notice. Dependencies are pinned by Cargo and not bundled.
