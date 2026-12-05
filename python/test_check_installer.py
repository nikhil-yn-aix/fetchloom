"""check_installer.py catches an installer that breaks a promise."""

import argparse
import contextlib
import io
import json
import os
import platform
import shlex
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import check_installer
from check_artifacts import archive_name
from artifact_support import COMMIT, VERSION, write_tar


class InstallerCheckTests(unittest.TestCase):
    """check_installer.py against a stand-in release: the installer is real, the journey after it a
    stub, since it needs a real fetchloom."""

    def release(self, root, target):
        program = b"#!/bin/sh\nprintf 'fetchloom 0.1.0\\n'\n"
        dist = root / 'dist'
        dist.mkdir()
        write_tar(dist / archive_name(target, VERSION), [(f'fetchloom-{VERSION}-{target}/fetchloom', program)])
        (root / 'built').write_bytes(program)
        return dist, root / 'built'

    def shell_target(self):
        """this machine's linux release, or a skip where the shell installer cannot run."""
        arch = {'x86_64': 'x86_64', 'amd64': 'x86_64', 'aarch64': 'aarch64', 'arm64': 'aarch64'}.get(platform.machine())
        if arch is None or not (shutil.which('curl') or shutil.which('wget')) or not (shutil.which('sha256sum') or shutil.which('shasum')):
            self.skipTest('needs a released architecture, curl or wget and a SHA-256 command')
        return f'{arch}-unknown-linux-musl'

    def test_the_broken_archive_holds_only_a_program_that_cannot_run(self):
        for target in ['x86_64-pc-windows-msvc', 'x86_64-unknown-linux-musl']:
            with self.subTest(target):
                body = check_installer.invalid_archive(target, VERSION)
                folder = f'fetchloom-{VERSION}-{target}'
                if 'windows' in target:
                    with zipfile.ZipFile(io.BytesIO(body)) as archive:
                        self.assertEqual({name: archive.read(name) for name in archive.namelist()},
                                         {f'{folder}/fetchloom.exe': b'not an executable\n'})
                else:
                    with tarfile.open(fileobj=io.BytesIO(body)) as archive:
                        member, = archive.getmembers()
                        self.assertEqual((member.name, member.mode, archive.extractfile(member).read()),
                                         (f'{folder}/fetchloom', 0o755, b'not an executable\n'))

    def test_an_installer_that_runs_too_long_is_stopped_with_what_it_said(self):
        target = 'x86_64-unknown-linux-musl'
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            dist, binary = self.release(root, target)
            args = argparse.Namespace(target=target, version=VERSION, commit=COMMIT, binary=binary, dist=dist, shell='sh',
                                      proofs=root / 'proofs')
            # posix keeps what a timed-out run said as bytes, whatever text= asked for
            for stdout, stderr, said in [(b'downloading \xff', 'checking', 'downloading \ufffdchecking'), (None, None, '')]:
                stopped = subprocess.TimeoutExpired(['sh', 'install.sh'], 90, output=stdout, stderr=stderr)
                with self.subTest(said=said), patch.object(check_installer, 'user_registry', contextlib.nullcontext), \
                     patch.object(check_installer.subprocess, 'run', side_effect=stopped), self.assertRaises(RuntimeError) as raised:
                    check_installer.check(args)
                self.assertEqual(str(raised.exception), 'the installer ran past 90 s:\n' + said)

    @unittest.skipUnless(sys.platform.startswith('linux'), 'the shell installer runs on linux here, and on macos in artifacts.yml')
    def test_the_shell_installer_installs_refuses_and_updates_path_as_promised(self):
        target = self.shell_target()
        if shutil.which('fl'):
            self.skipTest('another fl on PATH keeps the installer from making its own')
        journeys = []

        class Checked:
            def __init__(self, installed, root, server):
                journeys.append(installed)

            def check(self, version, commit):
                return {'ok': True, 'version': version, 'commit': commit}

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            dist, binary = self.release(root, target)
            arguments = ['check_installer.py', '--target', target, '--version', VERSION, '--commit', COMMIT, '--binary', str(binary),
                         '--dist', str(dist), '--shell', 'sh', '--proofs', str(root / 'proofs')]
            printed = io.StringIO()
            with patch.object(check_installer, 'Journey', Checked), patch.object(sys, 'argv', arguments), \
                 patch.dict(os.environ, {'RUNNER_TEMP': str(root)}), contextlib.redirect_stdout(printed):
                check_installer.main()
            proved = {'ok': True, 'version': VERSION, 'commit': COMMIT, 'shell': 'sh'}
            self.assertEqual(json.loads((root / 'proofs/installer-sh.json').read_text(encoding='utf-8')), proved)
        self.assertEqual(printed.getvalue(), json.dumps(proved) + '\n')
        # the journey ran the program the installer put in place
        installed, = journeys
        self.assertEqual(installed.parts[-4:], ('home with spaces', '.local', 'bin', 'fetchloom'))

    @unittest.skipUnless(sys.platform.startswith('linux'), 'the shell installer runs on linux here, and on macos in artifacts.yml')
    def test_an_installer_that_breaks_a_promise_is_caught(self):
        target = self.shell_target()
        # the real installer, then one fault
        wrapper = (f'sh {shlex.quote(str(check_installer.ROOT / "install.sh"))} "$@"\n'
                   'code=$?\n'
                   'case $INSTALLER_FAULT in\n'
                   '    succeeds) exit 0 ;;\n'
                   '    replaces) [ "$code" = 0 ] || printf other > "$HOME/.local/bin/fetchloom" ;;\n'
                   '    touches) [ "${FETCHLOOM_NO_MODIFY_PATH:-}" != 1 ] || printf \'# touched\\n\' >> "$HOME/.profile" ;;\n'
                   '    twice) [ -n "${FETCHLOOM_NO_MODIFY_PATH:-}" ] || [ "$code" != 0 ] ||\n'
                   '        printf \'export PATH="$HOME/.local/bin:$PATH"\\n\' >> "$HOME/.profile" ;;\n'
                   'esac\n'
                   'exit $code\n')

        class Checked:
            def __init__(self, installed, root, server):
                pass

            def check(self, version, commit):
                return {'ok': True}

        for fault, said in [('succeeds', 'nothing was installed'), ('replaces', 'failed install replaced the installation'),
                            ('touches', 'no-modify-path changed a profile'), ('twice', 'profile update was not idempotent')]:
            with self.subTest(fault), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                dist, binary = self.release(root, target)
                (root / 'install.sh').write_text(wrapper, encoding='utf-8')
                args = argparse.Namespace(target=target, version=VERSION, commit=COMMIT, binary=binary, dist=dist, shell='sh',
                                          proofs=root / 'proofs')
                with patch.object(check_installer, 'ROOT', root), patch.object(check_installer, 'Journey', Checked), \
                     patch.dict(os.environ, {'RUNNER_TEMP': str(root), 'INSTALLER_FAULT': fault}), \
                     self.assertRaisesRegex(AssertionError, said):
                    check_installer.check(args)
