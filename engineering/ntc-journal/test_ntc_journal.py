import json, tempfile, unittest
from pathlib import Path
from ntc_journal import Journal, read_summary

class TestJournal(unittest.TestCase):
    def test_exact_failing_stage_and_fallback(self):
        with tempfile.TemporaryDirectory() as d:
            with Journal(Path(d)/'journal', mode='external') as j:
                j.event('input','ok',material='checker')
                j.event('decode','error',code='vendor_exit',material='checker',exit_code=7,elapsed_ms=11)
                j.event('fallback','ok',code='original_preserved',material='checker')
                j.event('finish','fallback',code='original_preserved')
            raw=j.path.read_text(); rows=[json.loads(line) for line in raw.splitlines()]
            self.assertEqual([x['seq'] for x in rows],list(range(1,6)))
            self.assertNotIn(str(Path(d)),raw)
            s=read_summary(j.path)
            self.assertEqual(s['status'],'fallback')
            self.assertEqual((s['first_error']['stage'],s['first_error']['material'],s['first_error']['exit_code']),('decode','checker',7))
            self.assertIn('следом',s['first_error']['hint'])
    def test_refuses_path_like_material_and_no_false_success(self):
        with tempfile.TemporaryDirectory() as d:
            with Journal(Path(d)/'j', mode='mock') as j:
                with self.assertRaises(ValueError):j.event('input','ok',material=r'D:\Example\TestMaterial')
                j.event('encode','error',code='timeout')
                with self.assertRaises(ValueError):j.event('finish','ok')
            s=read_summary(j.path); self.assertEqual(s['status'],'interrupted'); self.assertEqual(s['mode'],'mock'); self.assertIsNone(s['last_complete'])
    def test_torn_tail_and_corrupt_complete_line_distinct(self):
        with tempfile.TemporaryDirectory() as d:
            with Journal(Path(d)/'j', mode='mock') as j:j.event('input','ok')
            with j.path.open('ab') as f:f.write(b'{"stage":')
            s=read_summary(j.path); self.assertTrue(s['truncated_tail']); self.assertEqual(s['status'],'interrupted')
            with j.path.open('ab') as f:f.write(b'\n')
            with self.assertRaises(ValueError):read_summary(j.path)
    def test_success_and_terminal_gate(self):
        with tempfile.TemporaryDirectory() as d:
            with Journal(Path(d)/'j', mode='mock') as j:
                j.event('cache_lookup','hit',code='verified_hit',bytes_count=824)
                j.event('finish','ok')
                with self.assertRaises(ValueError):j.event('input','ok')
            s=read_summary(j.path); self.assertEqual(s['status'],'ok'); self.assertEqual(s['last_complete']['stage'],'finish')
    def test_symlink_leaf_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d); (root/'real').mkdir()
            try:(root/'j').symlink_to(root/'real', target_is_directory=True)
            except OSError:self.skipTest('no symlink support')
            with self.assertRaises(ValueError):Journal(root/'j',mode='mock')
            self.assertEqual(list((root/'real').iterdir()),[])

if __name__=='__main__':unittest.main()
