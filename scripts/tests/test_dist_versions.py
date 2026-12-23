import importlib.util
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('dist_versions', Path(__file__).parents[1] / 'dist-versions.py')
versions = importlib.util.module_from_spec(spec)
spec.loader.exec_module(versions)


class VersionsTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='kagaz-dist-test-')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.store = versions.Store(self.root / 'dist')
        self.store.root.mkdir()

    def artifact(self, name, content):
        path = self.root / name
        path.write_bytes(content)
        return path

    def test_new_candidate_preserves_old_distribution_and_working_copy(self):
        name = 'kagaz-desktop-windows-x64.exe'
        (self.store.root / name).write_bytes(b'original')
        self.store.stage('0.1.0+1', {name: self.artifact('first', b'working')})
        self.store.select('0.1.0+1', working=True)
        self.store.stage('0.1.0+2', {name: self.artifact('second', b'candidate')})
        self.store.select('0.1.0+2')
        self.assertEqual((self.store.root / name).read_bytes(), b'candidate')
        self.assertEqual((self.store.root / 'last-working' / name).read_bytes(), b'working')
        legacy = list(self.store.versions.glob('legacy-*'))
        self.assertEqual(len(legacy), 1)
        self.assertEqual((legacy[0] / name).read_bytes(), b'original')

    def test_rejecting_a_candidate_does_not_change_other_platform(self):
        self.store.stage('first', {'kagaz-linux': self.artifact('linux', b'ok')})
        self.store.select('first', working=True)
        self.store.stage('second', {'kagaz-windows.exe': self.artifact('windows', b'bad')})
        data = self.store.read('second')
        data['artifacts']['kagaz-windows.exe']['status'] = 'rejected'
        versions.write_json(self.store.manifest('second'), data)
        with self.assertRaises(ValueError):
            self.store.select('second', working=True)
        self.assertEqual((self.store.root / 'last-working' / 'kagaz-linux').read_bytes(), b'ok')

    def test_versioned_filenames_share_a_platform_channel_without_replacing_working_build(self):
        import json
        first, second = {}, {}
        for base, extension in [('kagaz-desktop-windows-x64', '.exe'), ('kagaz-desktop-linux-x64', ''), ('kagaz-android-arm64', '.apk')]:
            first[base + '-1.0.0' + extension] = self.artifact(base + '-first', b'working')
            second[base + '-1.0.1' + extension] = self.artifact(base + '-second', b'candidate')
        self.store.stage('1.0.0', first)
        self.store.select('1.0.0', working=True)
        self.store.stage('1.0.1', second)
        self.store.select('1.0.1')
        channels = json.loads((self.store.root / 'channels.json').read_text())
        for key in ['kagaz-desktop-windows-x64.exe', 'kagaz-desktop-linux-x64', 'kagaz-android-arm64.apk']:
            self.assertEqual(channels[key], {'working': '1.0.0', 'candidate': '1.0.1'})
        for name in second:
            self.assertEqual((self.store.root / name).read_bytes(), b'candidate')
        for name in first:
            self.assertEqual((self.store.root / 'last-working' / name).read_bytes(), b'working')
            self.assertEqual(self.store.read('1.0.0')['artifacts'][name]['status'], 'confirmed-working')

    def test_tampered_archive_is_not_activated_or_confirmed(self):
        self.store.stage('first', {'kagaz.exe': self.artifact('source', b'original')})
        (self.store.manifest('first').parent / 'kagaz.exe').write_bytes(b'tampered')
        with self.assertRaises(ValueError):
            self.store.select('first')
        self.assertFalse((self.store.root / 'kagaz.exe').exists())

    def test_archives_cannot_be_overwritten_and_paths_cannot_escape_dist(self):
        source = self.artifact('source', b'original')
        self.store.stage('first', {'kagaz.exe': source})
        with self.assertRaises(ValueError):
            self.store.stage('first', {'kagaz.exe': source})
        for version, name in [('../escape', 'kagaz.exe'), ('next', '../outside.exe')]:
            with self.assertRaises(ValueError):
                self.store.stage(version, {name: source})

    def test_stage_command_requires_the_version_in_the_filename(self):
        import contextlib
        import io
        from unittest.mock import patch
        source = self.artifact('source', b'candidate')
        args = ['dist-versions.py', '--dist', str(self.store.root), 'stage', '1.0.0', '--file', 'kagaz.exe=' + str(source)]
        with patch('sys.argv', args), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as failure:
            versions.main()
        self.assertEqual(failure.exception.code, 2)
        self.assertFalse(self.store.manifest('1.0.0').exists())

    def test_another_platform_joins_a_version_without_touching_what_is_there(self):
        import json
        linux, phone = 'kagaz-desktop-linux-x64-1.0.0', 'kagaz-android-arm64-1.0.0.apk'
        self.store.stage('1.0.0', {linux: self.artifact('linux', b'linux')}, source={'commit': 'one'})
        self.store.select('1.0.0', working=True)
        before = self.store.read('1.0.0')['artifacts'][linux]
        self.store.add('1.0.0', {phone: self.artifact('phone', b'phone')}, source={'commit': 'two'})
        self.store.select('1.0.0', only=phone)
        data = self.store.read('1.0.0')
        self.assertEqual(data['artifacts'][linux], before)
        self.assertEqual(data['source'], {'commit': 'one'})
        self.assertEqual(data['artifacts'][phone]['source'], {'commit': 'two'})
        self.assertEqual(data['artifacts'][phone]['status'], 'candidate')
        self.assertFalse((self.store.root / 'last-working' / phone).exists())
        channels = json.loads((self.store.root / 'channels.json').read_text())
        self.assertEqual(channels['kagaz-android-arm64.apk'], {'candidate': '1.0.0'})
        self.store.reject('1.0.0', only=phone)
        self.store.select('1.0.0', working=True, only=linux)
        with self.assertRaises(ValueError):
            self.store.select('1.0.0', only=phone)
        with self.assertRaises(ValueError):
            self.store.select('1.0.0', only='kagaz-unknown')

    def test_adding_never_replaces_an_archived_artifact(self):
        name = 'kagaz-desktop-linux-x64-1.0.0'
        self.store.stage('1.0.0', {name: self.artifact('linux', b'linux')})
        manifest = self.store.manifest('1.0.0').read_bytes()
        phone = self.artifact('phone', b'phone')
        for files in ({name: self.artifact('other', b'other')},
                      {'kagaz-android-arm64-1.0.0.apk': phone, name: self.artifact('again', b'again')}):
            with self.assertRaises(ValueError):
                self.store.add('1.0.0', files)
        self.assertEqual(self.store.manifest('1.0.0').read_bytes(), manifest)
        self.assertEqual((self.store.versions / '1.0.0' / name).read_bytes(), b'linux')
        self.assertFalse((self.store.versions / '1.0.0' / 'kagaz-android-arm64-1.0.0.apk').exists())


if __name__ == '__main__':
    unittest.main()
