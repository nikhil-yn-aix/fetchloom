"""check_artifacts.py refuses a missing target, an unrecorded check and a mismatched proof."""

import contextlib
import hashlib
import io
import json
import os
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import check_artifacts
from check_artifacts import TARGETS, inventory, record, stages
from artifact_support import COMMIT, VERSION, packages, proof, wheel_name


class InventoryTests(unittest.TestCase):
    TARGET = 'x86_64-unknown-linux-musl'

    def make(self, root, version=VERSION, wheel_version=VERSION):
        dist, proofs = root / 'dist', root / 'proofs'
        dist.mkdir()
        proofs.mkdir()
        for target in TARGETS:
            files = {}
            for name in packages(target, version, wheel_version):
                data = name.encode()
                (dist / name).write_bytes(data)
                files[name] = hashlib.sha256(data).hexdigest()
            folder = proofs / target
            folder.mkdir()
            (folder / 'verified.json').write_text(json.dumps({'target': target, 'version': version, 'commit': COMMIT,
                 'checks': {stage: proof(target, stage, version) for stage in stages(target)}, 'files': files}), encoding='utf-8')
        (proofs / 'source-package.json').write_text(json.dumps({'ok': True, 'version': version, 'commit': COMMIT}), encoding='utf-8')
        return dist, proofs

    def accepted(self, dist, proofs, version=VERSION):
        printed = io.StringIO()
        with contextlib.redirect_stdout(printed):
            assets = inventory(dist, proofs, version, COMMIT)
        self.assertEqual(printed.getvalue(), f'verified all 6 targets and 14 assets for {COMMIT}\n')
        self.assertEqual(assets, {path.name: hashlib.sha256(path.read_bytes()).hexdigest() for path in dist.iterdir()})

    def test_exact_six_target_set_is_accepted(self):
        with tempfile.TemporaryDirectory() as directory:
            self.accepted(*self.make(Path(directory)))

    def test_a_pre_release_wheel_is_named_as_python_spells_its_version(self):
        with tempfile.TemporaryDirectory() as directory:
            self.accepted(*self.make(Path(directory), '0.1.0-rc.1', '0.1.0rc1'), version='0.1.0-rc.1')

    def test_each_missing_or_mismatched_proof_or_asset_is_refused(self):
        archive, wheel, deb = packages(self.TARGET)

        def add(dist, files, name, data=b'extra'):
            (dist / name).write_bytes(data)
            files[name] = hashlib.sha256(data).hexdigest()

        def symlink(dist, files):
            outside = dist.parent / 'outside.tar.gz'
            outside.write_bytes((dist / archive).read_bytes())
            (dist / archive).unlink()
            (dist / archive).symlink_to(outside)

        def checks(document):
            return document['checks']

        cases = [
            ('target', self.TARGET, lambda dist, proofs, d: (proofs / self.TARGET / 'verified.json').unlink(),
             'target inventory differs'),
            ('target twice', self.TARGET, lambda dist, proofs, d: shutil.copytree(proofs / self.TARGET, proofs / 'again'),
             'target inventory differs'),
            ('revision', self.TARGET, lambda dist, proofs, d: d.update(commit='c' * 40), f'wrong revision in {self.TARGET}'),
            ('check', self.TARGET, lambda dist, proofs, d: checks(d).pop('archive'), f'missing or unexpected check in {self.TARGET}'),
            ('extra check', self.TARGET, lambda dist, proofs, d: checks(d).update({'installer-pwsh': checks(d)['archive']}),
             f'missing or unexpected check in {self.TARGET}'),
            ('failed', self.TARGET, lambda dist, proofs, d: checks(d)['deb'].update(ok=False), f'{self.TARGET}: deb did not pass'),
            ('stage revision', self.TARGET, lambda dist, proofs, d: checks(d)['deb'].update(version='0.0.9'),
             f'{self.TARGET}: deb used another revision'),
            ('hash', self.TARGET, lambda dist, proofs, d: checks(d)['deb'].update(binary_sha256='B' * 64), 'invalid executable hash'),
            ('executables', self.TARGET, lambda dist, proofs, d: checks(d)['deb'].update(binary_sha256='c' * 64),
             f'{self.TARGET}: checks did not use the same executable'),
            ('helper', self.TARGET, lambda dist, proofs, d: checks(d)['wheel-current'].update(helper=False),
             f'{self.TARGET}: the installed helper was not exercised'),
            ('python', self.TARGET, lambda dist, proofs, d: checks(d)['wheel-current'].update(python='3.13.9'),
             rf'{self.TARGET}: the wheel was not exercised on Python 3\.15\.x'),
            ('intel mac python', 'x86_64-apple-darwin', lambda dist, proofs, d: checks(d)['wheel-current'].update(python='3.15.2'),
             r'x86_64-apple-darwin: the wheel was not exercised on Python 3\.14\.x'),
            ('minimum python', self.TARGET, lambda dist, proofs, d: checks(d)['wheel-minimum'].update(python='3.11.9'),
             'Python 3.10 wheel was not exercised'),
            ('two wheels', self.TARGET, lambda dist, proofs, d: add(dist, d['files'], wheel.replace('.whl', '.extra.whl')),
             f'{self.TARGET}: expected exactly one wheel'),
            ('wheel tags', self.TARGET, lambda dist, proofs, d: (d['files'].pop(wheel),
                                                                 add(dist, d['files'], f'fetchloom-{VERSION}-py3-none-manylinux2014_x86_64.whl')),
             'wrong wheel target'),
            ('extra package', self.TARGET, lambda dist, proofs, d: add(dist, d['files'], 'notes.txt'),
             f'{self.TARGET}: unexpected package files'),
            ('asset', self.TARGET, lambda dist, proofs, d: (dist / deb).unlink(), f'missing or changed asset: {deb}'),
            ('checksum', self.TARGET, lambda dist, proofs, d: (dist / archive).write_bytes(b'wrong'), f'missing or changed asset: {archive}'),
            ('unlisted', self.TARGET, lambda dist, proofs, d: (dist / 'notes.txt').write_bytes(b''), 'unlisted or missing release assets'),
            ('source', self.TARGET, lambda dist, proofs, d: (proofs / 'source-package.json').unlink(), 'missing source-package install proof'),
            ('source failed', self.TARGET, lambda dist, proofs, d: (proofs / 'source-package.json').write_text(
                json.dumps({'ok': False, 'version': VERSION, 'commit': COMMIT})), 'source package did not pass'),
            ('source revision', self.TARGET, lambda dist, proofs, d: (proofs / 'source-package.json').write_text(
                json.dumps({'ok': True, 'version': VERSION, 'commit': 'c' * 40})), 'source package did not pass'),
        ]
        if os.name != 'nt':
            cases.append(('link', self.TARGET, lambda dist, proofs, d: symlink(dist, d['files']), f'missing or changed asset: {archive}'))
        for case, target, change, said in cases:
            with self.subTest(case), tempfile.TemporaryDirectory() as directory:
                dist, proofs = self.make(Path(directory))
                path = proofs / target / 'verified.json'
                document = json.loads(path.read_text(encoding='utf-8'))
                change(dist, proofs, document)
                if path.exists():
                    path.write_text(json.dumps(document), encoding='utf-8')
                with self.assertRaisesRegex(AssertionError, said), contextlib.redirect_stdout(io.StringIO()):
                    inventory(dist, proofs, VERSION, COMMIT)

    def test_two_targets_may_not_claim_one_package(self):
        # as if both windows targets built the same x86_64 wheel
        shared = dict(TARGETS, **{'aarch64-pc-windows-msvc': {'wheel': {'win_amd64'}}})
        with tempfile.TemporaryDirectory() as directory, patch.dict(check_artifacts.TARGETS, shared):
            dist, proofs = self.make(Path(directory))
            with self.assertRaisesRegex(AssertionError, f'duplicate asset {wheel_name("x86_64-pc-windows-msvc")}'):
                inventory(dist, proofs, VERSION, COMMIT)


class StageTests(unittest.TestCase):
    def test_each_target_records_the_checks_artifacts_yml_runs_for_it(self):
        # read from the conditions of artifacts.yml's steps; every target also checks its archive and
        # its wheel on the newest python its runner has
        expected = {
            'x86_64-unknown-linux-musl': {'wheel-minimum', 'installer-sh', 'rar', 'deb'},
            'aarch64-unknown-linux-musl': {'installer-sh', 'deb'},
            'x86_64-pc-windows-msvc': {'wheel-minimum', 'installer-powershell', 'installer-pwsh', 'rar'},
            'aarch64-pc-windows-msvc': set(),
            'x86_64-apple-darwin': {'installer-sh'},
            'aarch64-apple-darwin': {'installer-sh', 'rar'},
        }
        self.assertEqual(set(expected), set(TARGETS))
        for target, extra in expected.items():
            with self.subTest(target):
                self.assertEqual(stages(target), {'archive', 'wheel-current', *extra})


class RecordTests(unittest.TestCase):
    """check_artifacts.py record as each target's job runs it, then inventory as the release does."""

    def build(self, root, target, missing=()):
        dist, proofs = root / 'jobs' / target, root / 'proofs' / target
        dist.mkdir(parents=True)
        proofs.mkdir(parents=True)
        for name in packages(target):
            (dist / name).write_bytes(name.encode())
        for stage in stages(target) - set(missing):
            (proofs / f'{stage}.json').write_text(json.dumps(proof(target, stage)), encoding='utf-8')
        return dist, proofs

    def command(self, *arguments):
        printed = io.StringIO()
        with patch.object(sys, 'argv', ['check_artifacts.py', *map(str, arguments), '--version', VERSION, '--commit', COMMIT]), \
             contextlib.redirect_stdout(printed):
            check_artifacts.main()
        return printed.getvalue()

    def test_the_records_of_every_target_make_a_full_inventory(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            published = root / 'release'
            published.mkdir()
            for target in TARGETS:
                dist, proofs = self.build(root, target)
                self.assertEqual(self.command('record', dist, proofs, '--target', target), '')
                document = json.loads((proofs / 'verified.json').read_text(encoding='utf-8'))
                self.assertEqual(document, {'target': target, 'version': VERSION, 'commit': COMMIT,
                                            'checks': {stage: proof(target, stage) for stage in stages(target)},
                                            'files': {name: hashlib.sha256(name.encode()).hexdigest() for name in packages(target)}})
                for path in dist.iterdir():
                    shutil.copyfile(path, published / path.name)
            (root / 'proofs/source-package.json').write_text(json.dumps({'ok': True, 'version': VERSION, 'commit': COMMIT}),
                                                            encoding='utf-8')
            self.assertEqual(self.command('inventory', published, root / 'proofs'),
                             f'verified all 6 targets and 14 assets for {COMMIT}\n')

    def test_a_check_that_left_no_proof_is_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            dist, proofs = self.build(Path(directory), 'aarch64-pc-windows-msvc', missing=['wheel-current'])
            with self.assertRaisesRegex(AssertionError, 'missing executed check: aarch64-pc-windows-msvc/wheel-current'):
                record(dist, proofs, 'aarch64-pc-windows-msvc', VERSION, COMMIT)
            self.assertFalse((proofs / 'verified.json').exists())

    def test_record_needs_a_target(self):
        with tempfile.TemporaryDirectory() as directory, self.assertRaisesRegex(AssertionError, 'record requires a target'):
            self.command('record', directory, directory)
