import importlib.util
import pathlib
import unittest

spec = importlib.util.spec_from_file_location('partner', pathlib.Path(__file__).with_name('partner.py'))
partner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(partner)

class PartnerTests(unittest.TestCase):
    def test_prior_only_equal_names_and_lift(self):
        head = {'f.py', 'a.py', 'b.py'}
        commits = [['a.py'] for _ in range(12)]
        commits += [['f.py', 'a.py', 'b.py'] for _ in range(4)]
        commits += [['f.py', 'a.py'] for _ in range(4)]
        commits += [['f.py', 'b.py']]
        cases = partner.score_commits(head, commits)
        last = [c for c in cases if c['commit_index'] == 20 and c['source'] == 'f.py']
        self.assertEqual(len(last), 1)
        self.assertEqual(last[0]['baseline'], ['a.py'])
        self.assertEqual(last[0]['alternative'], ['b.py'])
        self.assertEqual((last[0]['baseline_hits'], last[0]['alternative_hits']), (0, 1))
        # Later commits must not change the earlier prediction.
        after = partner.score_commits(head, commits + [['f.py', 'a.py']] * 12)
        self.assertEqual(last, [c for c in after if c['commit_index'] == 20 and c['source'] == 'f.py'])

    def test_git_history_reads_fixed_revision(self):
        import subprocess
        import tempfile
        with tempfile.TemporaryDirectory() as tmp:
            def git(*args):
                return subprocess.run(['git', '-C', tmp, *args], check=True,
                                      capture_output=True, text=True).stdout.strip()
            git('init', '-q')
            git('config', 'user.name', 'Test')
            git('config', 'user.email', 'test@example.invalid')
            pathlib.Path(tmp, 'a.py').write_text('pass\n')
            git('add', 'a.py')
            git('commit', '-qm', 'first')
            revision = git('rev-parse', 'HEAD')
            pathlib.Path(tmp, 'b.py').write_text('pass\n')
            git('add', 'b.py')
            git('commit', '-qm', 'second')
            head, commits = partner.history(tmp, revision)
            self.assertEqual(head, {'a.py'})
            self.assertEqual(commits, [['a.py']])

    def test_excludes_large_commits_from_history(self):
        head = {'f.py', 'a.py'} | {f'x{i}.py' for i in range(60)}
        commits = [['f.py', 'a.py'] for _ in range(7)]
        commits += [list(head)]
        commits += [['f.py', 'a.py']]
        self.assertEqual(partner.score_commits(head, commits), [])

    def test_summary_bootstrap_and_unavailable(self):
        cases = [dict(commit_index=i, baseline=['a', 'b'], alternative=['b', 'c'],
                      baseline_hits=1, alternative_hits=2)
                 for i in range(2) for _ in range(10)]
        result = partner.summarize(cases)
        self.assertEqual((result['queries'], result['commits'], result['named_each'], result['overlap']),
                         (20, 2, 40, 20))
        self.assertEqual((result['baseline_hits'], result['alternative_hits']), (20, 40))
        self.assertEqual((result['baseline_precision'], result['alternative_precision'], result['difference']),
                         (0.5, 1.0, 0.5))
        self.assertEqual(result['bootstrap95'], [0.5, 0.5])
        self.assertIn('unavailable', partner.summarize(cases[:10] * 2))  # 40 names, one commit
        self.assertIn('unavailable', partner.summarize(cases[:2] + cases[10:12]))  # two commits, eight names

    def test_main_splits_on_commit_midpoint(self):
        import contextlib
        import io
        import json
        from unittest.mock import patch
        cases = [dict(commit_index=i, baseline=['a', 'b'], alternative=['c', 'd'],
                      baseline_hits=int(i < 2), alternative_hits=int(i >= 2))
                 for i in range(4) for _ in range(8)]
        output = io.StringIO()
        with patch.object(partner, 'HEADS', {'sample': 'rev'}), \
             patch.object(partner, 'history', return_value=(set(), [[], [], [], []])), \
             patch.object(partner, 'score_commits', return_value=cases), \
             contextlib.redirect_stdout(output):
            partner.main(['repo'])
        project = json.loads(output.getvalue())['projects']['sample']
        self.assertEqual(project['nonmerge_commits'], 4)
        self.assertEqual(project['older']['difference'], -0.5)
        self.assertEqual(project['newer']['difference'], 0.5)
        self.assertEqual(project['all']['difference'], 0.0)
        self.assertEqual((project['older']['named_each'], project['newer']['named_each']), (32, 32))

if __name__ == '__main__':
    unittest.main()
