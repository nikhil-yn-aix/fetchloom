"""check_wheel.py refuses a wheel with the wrong contents and runs the installed one the way a user would."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import check_wheel
from check_wheel import inspect_wheel
from artifact_support import COMMIT, VERSION, wheel_files, wheel_name, write_wheel, write_zip


class WheelContentTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.binary = self.root / 'fetchloom'
        self.binary.write_bytes(b'checked binary')

    def test_wheel_must_bundle_the_tested_binary_and_typed_helper(self):
        for wrong in [False, True]:
            wheel = self.root / 'package.whl'
            write_wheel(wheel, b'other binary' if wrong else self.binary.read_bytes())
            if wrong:
                with self.assertRaisesRegex(AssertionError, 'wheel rebuilt or omitted the checked executable'):
                    inspect_wheel(wheel, VERSION, self.binary)
            else:
                inspect_wheel(wheel, VERSION, self.binary)

    def test_a_pre_release_wheel_records_python_spelling_of_its_version(self):
        wheel = self.root / 'package.whl'
        write_wheel(wheel, self.binary.read_bytes(), '0.1.0rc1')
        inspect_wheel(wheel, '0.1.0-rc.1', self.binary)

    def test_a_wheel_carries_its_identity_helper_licenses_and_one_executable(self):
        info = f'fetchloom-{VERSION}.dist-info'

        def without(name):
            return lambda files: files.pop(name)

        def metadata(old, new):
            return lambda files: files.update({f'{info}/METADATA': files[f'{info}/METADATA'].replace(old, new)})

        for case, change, said in [
            ('no metadata', without(f'{info}/METADATA'), 'wheel has no unique metadata'),
            ('two metadata', lambda files: files.update({'other-0.1.dist-info/METADATA': b''}), 'wheel has no unique metadata'),
            ('another name', metadata(b'Name: fetchloom', b'Name: fetchloom-cli'), 'wrong wheel identity'),
            ('another version', metadata(b'Version: 0.1.0', b'Version: 0.1.1'), 'wrong wheel identity'),
            ('another floor', metadata(b'>=3.10', b'>=3.9'), 'wheel changed the Python floor'),
            ('no helper', without('fetchloom/__init__.py'), 'wheel omitted its helper'),
            ('no typed marker', without('fetchloom/py.typed'), 'wheel omitted its helper'),
            ('notices not named', metadata(b'License-File: THIRD-PARTY-LICENSES\n', b''), 'wheel omitted the third-party licenses'),
            ('notices left out', without(f'{info}/licenses/THIRD-PARTY-LICENSES'), 'wheel omitted the third-party licenses'),
            ('two executables', lambda files: files.update({'extra.data/scripts/fetchloom': b'checked binary'}),
             'wheel has no unique executable'),
        ]:
            with self.subTest(case):
                files = wheel_files(self.binary.read_bytes())
                change(files)
                wheel = self.root / f'{case}.whl'
                write_zip(wheel, files.items())
                with self.assertRaisesRegex(AssertionError, said):
                    inspect_wheel(wheel, VERSION, self.binary)


class WheelCheckTests(unittest.TestCase):
    """check_wheel.py with venv, pip, the journey and the helper tests standing in."""

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        (self.root / 'python').mkdir()
        for name in ['test_helper.py', 'wheel_scripts.py']:
            (self.root / 'python' / name).write_text('', encoding='utf-8')
        self.binary = self.root / 'fetchloom'
        self.binary.write_bytes(b'checked binary')
        self.wheel = self.root / wheel_name('x86_64-unknown-linux-musl')
        write_wheel(self.wheel, self.binary.read_bytes())
        self.windows = sys.platform == 'win32'
        self.prefix = self.root / '.release/wheel-check/wheel-current'
        self.scripts = self.prefix / ('Scripts' if self.windows else 'bin')
        self.python = self.scripts / ('python.exe' if self.windows else 'python')
        self.installed = self.binary.read_bytes()
        self.steps = []

    def stand_in(self, command, **options):
        words = [str(word) for word in command]
        step = {'command': words}
        if words[1:3] == ['-m', 'venv']:
            self.scripts.mkdir(parents=True)
        elif words[1:3] == ['-m', 'pip']:
            (self.scripts / ('fetchloom.exe' if self.windows else 'fetchloom')).write_bytes(self.installed)
        else:
            # a fetchloom found on PATH first would answer with exit code 86
            decoy = Path(options['env']['PATH'].split(os.pathsep)[0]) / ('fetchloom.exe' if self.windows else 'fetchloom')
            step['decoy'] = decoy.read_text(encoding='utf-8')
            if words[2].endswith('ci_journey.py'):
                report = Path(words[words.index('--report') + 1])
                report.write_text(json.dumps({'ok': True, 'version': VERSION, 'commit': COMMIT, 'helper': True}), encoding='utf-8')
            else:
                step['tests'] = sorted(path.name for path in Path(words[words.index('-s') + 1]).iterdir())
        self.steps.append(step)
        return subprocess.CompletedProcess(command, 0)

    def check(self):
        arguments = ['check_wheel.py', str(self.wheel), '--binary', str(self.binary), '--version', VERSION, '--commit', COMMIT,
                     '--stage', 'wheel-current', '--proofs', str(self.root / 'proofs')]
        (self.root / 'proofs').mkdir(exist_ok=True)
        with patch.object(check_wheel, 'ROOT', self.root), patch.object(sys, 'argv', arguments), \
             patch.object(check_wheel.subprocess, 'run', side_effect=self.stand_in), \
             patch.object(check_wheel, 'check_version') as versions:
            check_wheel.main()
        return versions

    def test_the_installed_wheel_runs_its_launchers_journey_and_helper_tests(self):
        versions = self.check()
        self.assertEqual(json.loads((self.root / 'proofs/wheel-current.json').read_text(encoding='utf-8')),
                         {'ok': True, 'version': VERSION, 'commit': COMMIT, 'helper': True,
                          'python': sys.version.split()[0], 'wheel': self.wheel.name})
        venv, pip, journey, tests = self.steps
        self.assertEqual(venv['command'], [sys.executable, '-m', 'venv', str(self.prefix)])
        self.assertEqual(pip['command'], [str(self.python), '-m', 'pip', 'install', '--disable-pip-version-check',
                                          '--no-index', '--no-deps', str(self.wheel)])
        program = self.scripts / ('fetchloom.exe' if self.windows else 'fetchloom')
        self.assertEqual(journey['command'][:5], [str(self.python), '-I', str(self.root / 'python/ci_journey.py'), '--binary', str(program)])
        self.assertIn('--helper', journey['command'])
        self.assertEqual(tests['command'][:5], [str(self.python), '-I', '-m', 'unittest', 'discover'])
        self.assertEqual(tests['tests'], ['global-bin', 'home', 'test_helper.py', 'wheel_scripts.py'])
        self.assertEqual({journey['decoy'], tests['decoy']}, {'#!/bin/sh\nexit 86\n'})
        (fl, *_), (module, *_) = (call.args for call in versions.call_args_list)
        self.assertEqual((fl, module), (self.scripts / ('fl.exe' if self.windows else 'fl'), [self.python, '-I', '-m', 'fetchloom']))

    def test_another_installed_executable_or_a_used_environment_is_refused(self):
        self.installed = b'another binary'
        with self.assertRaisesRegex(AssertionError, 'installed executable differs'):
            self.check()
        with self.assertRaisesRegex(AssertionError, 'wheel check requires a fresh environment'):
            self.check()

    def test_restored_rust_cache_does_not_supply_the_wheel_environment(self):
        class EnvironmentSelected(Exception):
            pass

        cached = self.root / 'target/wheel-check/wheel-current'
        cached.mkdir(parents=True)
        (cached / 'old-install').write_text('previous revision', encoding='utf-8')
        arguments = ['check_wheel.py', 'package.whl', '--binary', 'fetchloom', '--version', VERSION, '--commit', COMMIT,
                     '--stage', 'wheel-current', '--proofs', str(self.root / 'proofs')]
        with patch.object(check_wheel, 'ROOT', self.root), patch('sys.argv', arguments), \
             patch.object(check_wheel, 'inspect_wheel'), \
             patch.object(check_wheel.subprocess, 'run', side_effect=EnvironmentSelected) as run:
            with self.assertRaises(EnvironmentSelected):
                check_wheel.main()
        prefix = Path(run.call_args.args[0][-1])
        self.assertFalse(prefix.is_relative_to(self.root / 'target'))
        self.assertEqual((cached / 'old-install').read_text(encoding='utf-8'), 'previous revision')


class WheelTestIsolationTests(unittest.TestCase):
    def test_isolated_helper_tests_get_support_but_not_the_source_package(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            check_wheel.copy_helper_tests(root)
            self.assertFalse((root / 'fetchloom').exists())
            self.assertTrue((root / 'test_helper.py').is_file())
            program = (
                'import sys; from pathlib import Path; sys.path.insert(0, sys.argv[1]); '
                'import wheel_scripts; '
                'assert Path(wheel_scripts.__file__).resolve().parent == Path(sys.argv[1]).resolve()'
            )
            result = subprocess.run([sys.executable, '-I', '-c', program, directory], cwd=directory,
                                    capture_output=True, text=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
