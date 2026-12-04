"""check_rar.py accepts one rar warning and runs the command for this system."""

import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import check_rar
from check_rar import extraction
from artifact_support import COMMIT, VERSION


class RarTests(unittest.TestCase):
    # what fetchloom says on each system of data/sample/sample.rar, as src/archive/tests.rs has it
    HELP = {
        'linux': 'unpack it with unrar from your package manager: `unrar x data/sample/sample.rar sample-unpacked/`. '
                 'extract = false stops this warning',
        'darwin': 'unpack it with unar: `brew install unar`, then `unar -D -o sample-unpacked data/sample/sample.rar`. '
                  'extract = false stops this warning',
        'win32': r'unpack it with 7-Zip: `winget install 7zip.7zip`, then `& "C:\Program Files\7-Zip\7z.exe" x '
                 r'data\sample\sample.rar -osample-unpacked`. extract = false stops this warning',
    }

    def warnings(self, help):
        return [{'kind': 'archive.packed', 'message': 'sample.rar is a rar archive', 'details': [], 'help': help}]

    def test_the_command_for_this_system_is_the_one_run(self):
        for system, command in [('linux', 'unrar x data/sample/sample.rar sample-unpacked/'),
                                ('darwin', 'unar -D -o sample-unpacked data/sample/sample.rar'),
                                ('win32', r'& "C:\Program Files\7-Zip\7z.exe" x data\sample\sample.rar -osample-unpacked')]:
            with self.subTest(system):
                self.assertEqual(extraction(self.warnings(self.HELP[system]), system), command)
                other = self.HELP[system] + r', or `& "C:\Program Files\WinRAR\UnRAR.exe" x sample.rar`'
                self.assertEqual(extraction(self.warnings(other), system), command)
        quoted = ("unpack it with unrar from your package manager: `unrar x '../data/my data/it'\\''s.RAR' "
                  "'../it'\\''s-unpacked/'`. --no-extract stops this warning")
        self.assertEqual(extraction(self.warnings(quoted), 'linux'), "unrar x '../data/my data/it'\\''s.RAR' '../it'\\''s-unpacked/'")

    def test_the_proof_records_each_case_the_check_ran(self):
        with tempfile.TemporaryDirectory() as directory:
            proofs = Path(directory, 'proofs/x86_64-unknown-linux-musl')
            result = {'ok': True, 'version': VERSION, 'commit': COMMIT, 'binary_sha256': 'b' * 64, 'cases': []}
            arguments = ['check_rar.py', '--binary', 'fetchloom', '--version', VERSION, '--commit', COMMIT, '--proofs', str(proofs)]
            with patch.object(check_rar, 'check', return_value=result) as check, patch.object(sys, 'argv', arguments):
                check_rar.main()
            check.assert_called_once_with(Path('fetchloom').resolve(), VERSION, COMMIT)
            self.assertEqual((proofs / 'rar.json').read_text(encoding='utf-8'), json.dumps(result, indent=2) + '\n')

    def test_anything_but_one_rar_warning_with_one_command_is_refused(self):
        packed, = self.warnings(self.HELP['linux'])
        for case, given, system, said in [
            ('no warning', [], 'linux', 'expected one rar warning'),
            ('two warnings', [packed, packed], 'linux', 'expected one rar warning'),
            ('another kind', [dict(packed, kind='archive.unknown')], 'linux', 'expected one rar warning'),
            ('another system', [packed], 'darwin', 'no unique extraction command'),
            ('two commands', [dict(packed, help=packed['help'] + ', or `unrar e x.rar`')], 'linux', 'no unique extraction command'),
        ]:
            with self.subTest(case), self.assertRaisesRegex(AssertionError, said):
                extraction(given, system)

    def test_a_warning_of_another_kind_beside_the_rar_one_is_left_alone(self):
        packed, = self.warnings(self.HELP['linux'])
        foreign = {'kind': 'cache.foreign', 'message': 'the cache folder is outside your user profile',
                   'help': 'keep the cache inside your profile'}
        self.assertEqual(extraction([foreign, packed], 'linux'), extraction([packed], 'linux'))
