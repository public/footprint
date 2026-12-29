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

if __name__ == '__main__':
    unittest.main()
