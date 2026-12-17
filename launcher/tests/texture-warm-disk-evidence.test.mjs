import { readFileSync } from 'node:fs';
import { match, doesNotMatch } from 'node:assert/strict';
import test from 'node:test';

const code = path => readFileSync(new URL('../../crates/larp-gpu/' + path, import.meta.url), 'utf8');

test('offline writes and actual disk-restored uploads emit separate keyed evidence', () => {
    match(code('examples/ntc_archive.rs'), /if let Some\(key\) = seed\.consider[\s\S]{0,170}CAV2-SEED-WRITTEN v1/);
    const resident = code('src/mip_cache_v2/resident.rs');
    match(resident, /self\.ram\.install\(key, bytes, true\)/);
    match(resident, /self\.ram\.install\(plan\.key, bytes, false\)/);
    const fill = code('src/mip_cache_v2/host_fill.rs');
    match(fill, /Used::Hit => \{\s*if layout\.desc\.mips == 1 && live\.store\.ram\.take_restored_hit\(&plan\) \{\s*super::warm::restored_hit\(plan\.key\)/);
    doesNotMatch(fill.split('let Some((plan, packed))')[0], /restored_hit/);
});
