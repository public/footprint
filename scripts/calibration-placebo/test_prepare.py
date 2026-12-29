import importlib.util
import pathlib
import unittest

spec = importlib.util.spec_from_file_location('prepare', pathlib.Path(__file__).with_name('prepare.py'))
prepare = importlib.util.module_from_spec(spec)
spec.loader.exec_module(prepare)

class PreparationTests(unittest.TestCase):
    def test_exclusions_and_quartiles(self):
        rows = [dict(change=str(i), time=1704067200, fixed_later=bool(i % 2),
                     values={'patch_lines': i, 'swallowed': i}) for i in range(8)]
        rows += [dict(change='missing-outcome', time=1704067200, fixed_later=None,
                      values={'patch_lines': 3}),
                 dict(change='missing-size', time=1704067200, fixed_later=False, values={})]
        data = prepare.prepare(rows)
        self.assertEqual(data['exclusions'], {'outcome': 1, 'time': 0, 'size': 1})
        self.assertEqual([r['quartile'] for r in data['rows']], [0,0,1,1,2,2,3,3])
        self.assertEqual(data['rows'][0]['quarter'], '2024-Q1')
        self.assertEqual(data['rows'][0]['values']['code_files_changed'], 0)
        self.assertEqual(data['missing']['code_files_changed'], 8)

    def test_invalid_dates_and_bad_values(self):
        data = prepare.prepare([
            dict(change='x', time=10**30, fixed_later=True, values={'patch_lines': 1}),
            dict(change='y', time=1704067200, fixed_later=True, values={'patch_lines': -1}),
            dict(change='z', time=1704067200, fixed_later=True, values={'patch_lines': 1, 'swallowed': None}),
        ])
        self.assertEqual(data['exclusions'], {'outcome': 0, 'time': 1, 'size': 1})
        self.assertEqual(data['missing']['swallowed'], 1)
        self.assertEqual(data['rows'][0]['values']['swallowed'], 0)

if __name__ == '__main__':
    unittest.main()
