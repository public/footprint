import importlib.util
import pathlib
import unittest

spec = importlib.util.spec_from_file_location('testfix', pathlib.Path(__file__).with_name('testfix.py'))
testfix = importlib.util.module_from_spec(spec)
spec.loader.exec_module(testfix)

class Tests(unittest.TestCase):
    def test_hunk_line_numbers_on_each_side(self):
        patch = '''diff --git a/x.rs b/x.rs
--- a/x.rs
+++ b/x.rs
@@ -2,2 +2,3 @@ fn x() {
-old
-old2
+new
+new2
+new3
@@ -8 +9 @@ fn y() {
-a
+b
'''
        self.assertEqual(testfix.changed_lines(patch), ([2, 3, 8], [2, 3, 4, 9]))

    def test_control_character_is_not_a_line_break(self):
        patch = 'diff --git a/x.py b/x.py\n--- a/x.py\n+++ b/x.py\n@@ -1 +1 @@\n-# old\x0b+not-a-diff\n+# new\n'
        self.assertEqual(testfix.changed_lines(patch), ([1], [1]))

    def test_file_type_change_resets_hunk(self):
        patch = ('diff --git a/x.py b/x.py\n--- a/x.py\n+++ /dev/null\n'
                 '@@ -1 +0,0 @@\n-old\n'
                 'diff --git a/x.py b/x.py\n--- /dev/null\n+++ b/x.py\n'
                 '@@ -0,0 +1 @@\n+target.py\n')
        self.assertEqual(testfix.changed_lines(patch), ([1], [1]))

    def test_mismatch_with_numstat_is_unparseable(self):
        from unittest.mock import patch
        def fake_git(repo, *args):
            if args[0] == 'cat-file':
                return b'parent parent\n\n'
            if args[0] == 'show':
                return b'feature\n'
            if '--numstat' in args:
                return b'1\t1\tx.py\0'
            return b'diff --git a/x.py b/x.py\n@@ -1 +1 @@\n-old\n'
        with patch.object(testfix, 'git', side_effect=fake_git), \
             patch.object(testfix, 'object_available', return_value=True):
            self.assertEqual(testfix.classify_commit('/repo', 'sha', None),
                             ('unparseable', None))

    def test_numstat_fallback_uses_same_zero_context_as_patch(self):
        import io
        from unittest.mock import patch
        def fake_git(repo, *args):
            if args[0] == 'cat-file':
                return b'parent parent\n\n'
            if args[0] == 'show':
                return b'feature\n'
            if '--numstat' in args:
                if '--unified=0' in args:
                    return b'2\t2\tx.py\0\0diff --git a/x.py b/x.py\n'
                return b'1\t1\tx.py\0'
            return (b'diff --git a/x.py b/x.py\n--- a/x.py\n+++ b/x.py\n'
                    b'@@ -1,2 +1,2 @@\n-old1\n-old2\n+new1\n+new2\n')
        parser = type('Parser', (), {})()
        parser.stdin = io.StringIO()
        parser.stdout = io.StringIO('{"production": 4, "tests": 0}\n')
        with patch.object(testfix, 'git', side_effect=fake_git), \
             patch.object(testfix, 'object_available', return_value=True):
            self.assertEqual(testfix.classify_commit('/repo', 'sha', parser),
                             ('included', {'production_lines': 4, 'test': False}))

    def test_git_failure_is_not_reported_as_missing_history(self):
        from unittest.mock import patch
        import subprocess
        def fake_git(repo, *args):
            if args[0] == 'cat-file':
                return b'parent parent\n\n'
            if args[0] == 'show':
                return b'feature\n'
            raise subprocess.CalledProcessError(128, args, stderr=b'temporary failure')
        with patch.object(testfix, 'git', side_effect=fake_git), \
             patch.object(testfix, 'object_available', return_value=True, create=True):
            with self.assertRaises(subprocess.CalledProcessError) as exc:
                testfix.classify_commit('/repo', 'sha', None)
            self.assertEqual(exc.exception.stderr, b'temporary failure')

    def test_confirmed_missing_object_and_lookup_failure(self):
        from unittest.mock import patch
        import subprocess
        oid = 'a' * 40
        missing = subprocess.CompletedProcess(['git'], 0, (oid + ' missing\n').encode(), b'')
        with patch.object(testfix.subprocess, 'run', return_value=missing):
            self.assertFalse(testfix.object_available('/repo', oid))
        missing.stderr = b'fetch failed'
        with patch.object(testfix.subprocess, 'run', return_value=missing):
            with self.assertRaisesRegex(RuntimeError, 'fetch failed'):
                testfix.object_available('/repo', oid)

    def test_missing_parent_is_a_history_exclusion(self):
        import subprocess
        import tempfile
        with tempfile.TemporaryDirectory() as tmp:
            def git(*args, data=None):
                return subprocess.run(['git', '-C', tmp, *args], input=data, check=True,
                                      stdout=subprocess.PIPE, stderr=subprocess.PIPE).stdout.strip()
            git('init', '-q')
            tree = git('mktree', data=b'').decode()
            content = (f'tree {tree}\nparent {"a" * 40}\nauthor T <t@x> 1 +0000\n'
                       f'committer T <t@x> 1 +0000\n\nfeature\n').encode()
            sha = git('hash-object', '-t', 'commit', '-w', '--stdin', data=content).decode()
            self.assertEqual(testfix.classify_commit(tmp, sha, None), ('history', None))

    def test_empty_subject_is_history_exclusion(self):
        from unittest.mock import patch
        def fake_git(repo, *args):
            if args[0] == 'cat-file':
                return b'parent parent\n\n'
            if args[0] == 'show':
                return b'parent\n' if '--format=%P' in args else b'\n'
            raise AssertionError('empty subject must not be classified')
        with patch.object(testfix, 'git', side_effect=fake_git), \
             patch.object(testfix, 'object_available', return_value=True):
            self.assertEqual(testfix.classify_commit('/repo', 'sha', None), ('history', None))

    def test_mechanical(self):
        self.assertTrue(testfix.mechanical('chore(deps): update dependencies for x'))
        self.assertTrue(testfix.mechanical('Format files'))
        self.assertTrue(testfix.mechanical('Linting the code'))
        self.assertTrue(testfix.mechanical('Reformatted files'))
        self.assertFalse(testfix.mechanical('fix: stop formatting an error'))

    def test_missing_blob_is_not_an_empty_file(self):
        from unittest.mock import patch
        import subprocess
        def fake_git(repo, *args):
            if args[0] == 'ls-tree':
                return b'100644 blob deadbeef\tfile.rs\0'
            raise subprocess.CalledProcessError(1, args)
        with patch.object(testfix, 'git', side_effect=fake_git):
            with self.assertRaises(subprocess.CalledProcessError):
                testfix.blob('/missing', 'HEAD', 'file.rs')

    def test_synthetic_git_and_rust_classifier(self):
        import os
        import subprocess
        import tempfile
        classifier = os.environ.get('TESTFIX_CLASSIFIER')
        if not classifier:
            self.skipTest('set TESTFIX_CLASSIFIER to run integration')
        with tempfile.TemporaryDirectory() as tmp:
            def git(*args):
                return subprocess.run(['git', '-C', tmp, *args], check=True,
                                      capture_output=True, text=True).stdout.strip()
            git('init', '-q')
            git('config', 'user.name', 'Test')
            git('config', 'user.email', 'test@example.invalid')
            source = pathlib.Path(tmp, 'lib.rs')
            source.write_text('fn real() {}\n')
            git('add', 'lib.rs')
            git('commit', '-qm', 'first')
            source.write_text('fn real() { let x = 1; }\n#[test]\nfn check() {}\n')
            git('add', 'lib.rs')
            git('commit', '-qm', 'feature')
            sha = git('rev-parse', 'HEAD')
            with subprocess.Popen([classifier], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  text=True, bufsize=1) as parser:
                status, result = testfix.classify_commit(tmp, sha, parser)
                parser.stdin.close()
                self.assertEqual(parser.wait(), 0)
            self.assertEqual(status, 'included')
            self.assertEqual(result, {'production_lines': 2, 'test': True})

    def test_informative_is_based_on_group_size_not_ratio_availability(self):
        rows = [dict(change=f'{i:03}', production_lines=1, test=bool(i % 2), fixed=False)
                for i in range(120)]
        result = testfix.summarize(rows)
        self.assertTrue(result['informative'])
        self.assertIsNone(result['ratio'])
        self.assertIsNone(result['bootstrap95'])

    def test_stratified_ratio_and_unavailable(self):
        rows = [{'band': 0, 'test': False, 'fixed': True},
                {'band': 0, 'test': False, 'fixed': False},
                {'band': 0, 'test': True, 'fixed': False},
                {'band': 0, 'test': True, 'fixed': True}]
        self.assertEqual(testfix.mh_ratio(rows), 1.0)
        self.assertIsNone(testfix.mh_ratio([{'band': 0, 'test': False, 'fixed': True}]))

if __name__ == '__main__':
    unittest.main()
