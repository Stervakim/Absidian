# SPDX-License-Identifier: GPL-3.0-or-later
import json
import unittest
from report import read

def log(r):
    return 'abcent_lifetime_audit: ABCENT_NTC_AUDIT_V1 ' + json.dumps(r) + '\n'

def row(**overrides):
    return dict(type='row', snapshot=1, ordinal=1, route='loaded', format=80,
                width=512, height=256, mips=1, reasons=(1 << 8) | 0x3c0000) | overrides

def end(**overrides):
    return dict(type='end', snapshot=1, scanned=2, live=1, loaded=1, mip=0,
                exact_original=1, eligible=0) | overrides

class AuditTests(unittest.TestCase):
    def bad(self, records):
        with self.assertRaises(ValueError):
            read(records)
    def test_snapshot_and_row_counts(self):
        report = read(['other message\n', log(row()), log(end()),
                       log(end(snapshot=2, scanned=0, live=0, loaded=0, exact_original=0))])
        self.assertEqual(len(report), 2)
        self.assertEqual(report[0]['reasons']['loaded_direct_object_path'], 1)
        self.assertEqual(report[0]['reasons']['whole_immutable_lifetime_missing'], 1)
        self.assertEqual(report[1]['reasons'], {})
    def test_all_rows_are_counted(self):
        count=11_017
        records=(log(row(ordinal=i)) for i in range(1,count+1))
        from itertools import chain
        out=read(chain(records,[log(end(scanned=count,live=count,loaded=count,exact_original=count))]))
        self.assertEqual(out[0]['reasons']['material_role_not_attested'],count)
    def test_truncated_or_empty_refused(self):
        for records in [[], [log(row())], [log(row()),log(end(live=5))],
                        [log(row(ordinal=4)),log(end())], [log(row()), log(end(scanned=0))]]:
            self.bad(records)
    def test_never_accepts_any_permission_or_user_fields(self):
        for records in [[log(row(reasons=0)), log(end())],
                        [log(row(reasons=(1<<23)|0x3c0100)),log(end())],
                        [log(row()),log(end(eligible=1))],
                        [log(row(width=True)),log(end())],
                        [log(row(path='unexpected')),log(end())]]:
            self.bad(records)
    def test_route_disagreement_and_duplicate_keys_refused(self):
        for records in [[log(row(route='mip')),log(end())],
                        [log(row()).replace('"width": 512','"width": 512, "width": 512'),log(end())],
                        [log(row()),log(end(loaded=0,mip=1))],
                        [log(row()),log(end(exact_original=0))],
                        [log(end(scanned=0,live=0,loaded=0,exact_original=0)),
                         log(end(scanned=0,live=0,loaded=0,exact_original=0))]]:
            self.bad(records)

if __name__ == '__main__':
    unittest.main()
