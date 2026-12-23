#!/usr/bin/env python3
"""Local distribution archives. Nothing here commits, tags, uploads or builds."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
from datetime import datetime, timezone


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def stamp():
    return datetime.now(timezone.utc).isoformat(timespec='seconds')


def component(value):
    if not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9._+-]{0,119}', value):
        raise ValueError('Use a portable filename or version identifier without directory separators')
    return value


def artifact_key(filename, version):
    """Group versioned filenames into one app/platform channel."""
    suffix = '-' + version
    if filename.endswith(suffix):
        return filename[:-len(suffix)]
    path = Path(filename)
    if path.stem.endswith(suffix):
        return path.stem[:-len(suffix)] + path.suffix
    return filename


def write_json(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + '.part')
    temporary.write_text(json.dumps(value, indent=2) + '\n', encoding='utf-8')
    temporary.replace(path)


def copy_checked(source, target, expected):
    if digest(source) != expected:
        raise ValueError('Artifact checksum mismatch; no channel was changed')
    target.parent.mkdir(parents=True, exist_ok=True)
    fd, name = tempfile.mkstemp(prefix='.dist-', dir=target.parent)
    os.close(fd)
    temporary = Path(name)
    try:
        shutil.copyfile(source, temporary)
        if digest(temporary) != expected:
            raise ValueError('Copied artifact checksum mismatch')
        shutil.copymode(source, temporary)
        temporary.replace(target)
    finally:
        temporary.unlink(missing_ok=True)


class Store:
    def __init__(self, root):
        self.root = Path(root)
        self.versions = self.root / 'versions'

    def manifest(self, version):
        return self.versions / component(version) / 'manifest.json'

    def read(self, version):
        data = json.loads(self.manifest(version).read_text(encoding='utf-8'))
        for name, info in data['artifacts'].items():
            component(name)
            if digest(self.manifest(version).parent / name) != info['sha256']:
                raise ValueError('Archived artifact checksum mismatch')
        return data

    def describe(self, version, files, status):
        if not files:
            raise ValueError('No artifacts supplied')
        artifacts = {}
        for name, source_path in files.items():
            component(name)
            source_path = Path(source_path)
            artifacts[name] = {'artifact': artifact_key(name, version),
                               'sha256': digest(source_path), 'bytes': source_path.stat().st_size,
                               'status': status, 'original_modified_utc': datetime.fromtimestamp(
                                   source_path.stat().st_mtime, timezone.utc).isoformat(timespec='seconds')}
        return artifacts

    def add(self, version, files, source=None):
        """Another platform's build of a version already archived; what is there stays as it is."""
        data = self.read(version)
        artifacts = self.describe(version, files, 'candidate')
        channels = {info.get('artifact', artifact_key(name, version)) for name, info in data['artifacts'].items()}
        for name, info in artifacts.items():
            if name in data['artifacts'] or info['artifact'] in channels:
                raise ValueError('This version already has that artifact; archives cannot be overwritten')
            channels.add(info['artifact'])
            info['source'] = source
        folder = self.manifest(version).parent
        copied = []
        try:
            for name, source_path in files.items():
                if (folder / name).exists():
                    raise ValueError('An unrecorded file of that name is in the archive')
                copy_checked(Path(source_path), folder / name, artifacts[name]['sha256'])
                copied.append(folder / name)
            data['artifacts'].update(artifacts)
            write_json(self.manifest(version), data)
        except BaseException:
            for path in copied:
                path.unlink(missing_ok=True)
            raise
        return data

    @staticmethod
    def chosen(data, only):
        """The artifacts meant: all of the version's, or the one named."""
        if only is None:
            return data['artifacts']
        if only not in data['artifacts']:
            raise ValueError('This version has no artifact of that name')
        return {only: data['artifacts'][only]}

    def reject(self, version, only=None):
        data = self.read(version)
        for info in self.chosen(data, only).values():
            info['status'] = 'rejected'
        write_json(self.manifest(version), data)

    def stage(self, version, files, source=None, status='candidate'):
        destination = self.manifest(version).parent
        if destination.exists():
            raise ValueError('This version already exists; archives cannot be overwritten')
        artifacts = self.describe(version, files, status)
        destination.mkdir(parents=True)
        try:
            for name, source_path in files.items():
                copy_checked(Path(source_path), destination / name, artifacts[name]['sha256'])
            data = {'version': version, 'created_utc': stamp(), 'source': source, 'artifacts': artifacts}
            write_json(self.manifest(version), data)
            return data
        except BaseException:
            shutil.rmtree(destination)
            raise

    def snapshot(self):
        known = set()
        for manifest in self.versions.glob('*/manifest.json'):
            data = json.loads(manifest.read_text(encoding='utf-8'))
            known.update((name, info['sha256']) for name, info in data['artifacts'].items())
        files = {p.name: p for p in self.root.glob('kagaz-*') if p.is_file() and
                 (p.suffix.lower() in ('.exe', '.apk', '.ipa') or not p.suffix) and
                 (p.name, digest(p)) not in known}
        if not files:
            return None
        version = 'legacy-' + datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S%fZ')
        self.stage(version, files, status='unverified')
        return version

    def select(self, version, working=False, only=None):
        data = self.read(version)
        artifacts = self.chosen(data, only)
        if any(a['status'] == 'rejected' for a in artifacts.values()):
            raise ValueError('Rejected builds cannot be selected')
        self.snapshot()  # Preserve any unarchived flat artifacts before replacing them.
        channels_path = self.root / 'channels.json'
        channels = json.loads(channels_path.read_text(encoding='utf-8')) if channels_path.exists() else {}
        for name, info in artifacts.items():
            target = self.root / 'last-working' / name if working else self.root / name
            copy_checked(self.manifest(version).parent / name, target, info['sha256'])
            key = component(info.get('artifact', artifact_key(name, version)))
            channels.setdefault(key, {})['working' if working else 'candidate'] = version
            if working:
                info.update(status='confirmed-working', confirmed_utc=stamp())
        write_json(channels_path, channels)
        if working:
            write_json(self.manifest(version), data)


def provenance(project):
    def git(*args):
        return subprocess.check_output(['git', '-C', str(project), *args])
    try:
        tree = hashlib.sha256()
        for raw in sorted(git('ls-files', '-z', '--cached', '--others', '--exclude-standard').split(b'\0')):
            if raw:
                path = project / os.fsdecode(raw)
                if path.is_file():
                    tree.update(raw + b'\0' + bytes.fromhex(digest(path)))
        return {'commit': git('rev-parse', 'HEAD').decode().strip(),
                'modified': bool(git('status', '--porcelain')), 'tree_sha256': tree.hexdigest()}
    except subprocess.CalledProcessError:
        return None


def main():
    project = Path(__file__).resolve().parent.parent
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--dist', type=Path, default=project / 'dist')
    commands = parser.add_subparsers(dest='command', required=True)
    commands.add_parser('snapshot', help='Archive existing flat distributions without claiming they work')
    stage = commands.add_parser('stage', help='Archive a new candidate without changing any active copy')
    stage.add_argument('version')
    stage.add_argument('--file', action='append', required=True, metavar='NAME=PATH')
    add = commands.add_parser('add', help="Add another platform's build to an archived version")
    add.add_argument('version')
    add.add_argument('--file', action='append', required=True, metavar='NAME=PATH')
    for name in ('activate', 'confirm', 'reject'):
        sub = commands.add_parser(name)
        sub.add_argument('version')
        sub.add_argument('--only', metavar='NAME', help='This artifact of the version, not all of them')
    commands.add_parser('list')
    args = parser.parse_args()
    store = Store(args.dist)
    if args.command == 'snapshot':
        print(store.snapshot() or 'All existing artifacts are already archived')
    elif args.command in ('stage', 'add'):
        files = {}
        for item in args.file:
            name, separator, path = item.partition('=')
            if not separator or name in files:
                parser.error('Each --file must be a unique NAME=PATH')
            files[name] = Path(path)
        if re.fullmatch(r'\d+\.\d+\.\d+(?:[-+][A-Za-z0-9.+-]+)?', args.version):
            if any(artifact_key(name, args.version) == name for name in files):
                parser.error('Artifact filenames must include the version, for example kagaz-desktop-windows-x64-1.0.0.exe')
        (store.stage if args.command == 'stage' else store.add)(args.version, files, source=provenance(project))
        print(('Staged candidate ' if args.command == 'stage' else 'Added to ') + args.version)
    elif args.command in ('activate', 'confirm'):
        store.select(args.version, working=args.command == 'confirm', only=args.only)
        print(('Confirmed working ' if args.command == 'confirm' else 'Activated candidate ') + (args.only or args.version))
    elif args.command == 'reject':
        store.reject(args.version, only=args.only)
        print('Rejected ' + (args.only or args.version))
    else:
        for manifest in sorted(store.versions.glob('*/manifest.json')):
            data = store.read(manifest.parent.name)
            print(data['version'] + ': ' + ', '.join(name + ' (' + info['status'] + ')' for name, info in data['artifacts'].items()))


if __name__ == '__main__':
    main()
