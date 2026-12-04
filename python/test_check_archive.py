"""check_archive.py refuses a release archive that holds the wrong files, links or program."""

import os
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import check_archive
from check_archive import SHIPPED, check_machine, unpack
from check_artifacts import archive_name
from artifact_support import COMMIT, CPU_ARM64, CPU_X86_64, EM_AARCH64, EM_X86_64, PE_AMD64, PE_ARM64, VERSION, elf, macho, pe, release, write_tar, write_zip


class PackageContentTests(unittest.TestCase):
    def test_tar_links_and_extra_entries_are_refused(self):
        for link in [True, False]:
            with self.subTest(link=link), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                path = root / 'bad.tar.gz'
                with tarfile.open(path, 'w:gz') as archive:
                    member = tarfile.TarInfo('../outside' if not link else 'fetchloom-0.1.0-x86_64-unknown-linux-musl/fetchloom')
                    if link:
                        member.type, member.mode = tarfile.SYMTYPE, 0o755
                        member.linkname = '../outside'
                    archive.addfile(member)
                with self.assertRaisesRegex(AssertionError, 'unexpected or duplicate archive entry'):
                    unpack(path, 'x86_64-unknown-linux-musl', VERSION, root / 'unpacked')
                self.assertFalse((root / 'outside').exists())

    def test_an_archive_carries_the_notices_and_the_manual_page(self):
        target = 'x86_64-unknown-linux-musl'
        folder, entries = release(target)
        for missing in [None, 'THIRD-PARTY-LICENSES', 'fetchloom.1']:
            with self.subTest(missing=missing), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                path = root / 'release.tar.gz'
                write_tar(path, [(f'{folder}/', b''), *(entry for entry in entries if entry[0] != f'{folder}/{missing}')])
                if missing is None:
                    binary = unpack(path, target, VERSION, root / 'unpacked')
                    self.assertEqual((root / 'unpacked/fetchloom.1').read_bytes(), b'fetchloom.1')
                    self.assertEqual((binary, binary.read_bytes()), (root / 'unpacked/fetchloom', elf(EM_X86_64)))
                    self.assertTrue(os.access(binary, os.X_OK))
                else:
                    with self.assertRaisesRegex(AssertionError, 'release archive is incomplete'):
                        unpack(path, target, VERSION, root / 'unpacked')

    def test_a_windows_zip_unpacks_its_program_and_notices(self):
        target = 'aarch64-pc-windows-msvc'
        folder, entries = release(target, pe(PE_ARM64))
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_zip(root / 'release.zip', [(f'{folder}/', b''), *entries])
            binary = unpack(root / 'release.zip', target, VERSION, root / 'unpacked')
            self.assertEqual((binary, binary.read_bytes()), (root / 'unpacked/fetchloom.exe', pe(PE_ARM64)))
            self.assertEqual(sorted(path.name for path in binary.parent.iterdir()), sorted(['fetchloom.exe', *SHIPPED]))

    def test_an_archive_holds_its_own_files_once_in_its_own_folder(self):
        for suffix, target, write in [('.tar.gz', 'x86_64-unknown-linux-musl', write_tar), ('.zip', 'x86_64-pc-windows-msvc', write_zip)]:
            folder, entries = release(target)
            for case, changed, said in [
                ('another folder', [('other/', b''), *entries], 'unexpected archive directory'),
                ('a file twice', [*entries, entries[1]], 'unexpected or duplicate archive entry'),
                ('another file', [*entries, (f'{folder}/notes.txt', b'')], 'unexpected or duplicate archive entry'),
                ('no license', [entry for entry in entries if not entry[0].endswith('/LICENSE')], 'release archive is incomplete'),
            ]:
                with self.subTest(suffix=suffix, case=case), tempfile.TemporaryDirectory() as directory:
                    path = Path(directory) / f'release{suffix}'
                    write(path, changed)
                    with self.assertRaisesRegex(AssertionError, said):
                        unpack(path, target, VERSION, Path(directory) / 'unpacked')

    def test_a_tar_keeps_the_program_runnable_and_no_file_is_oversized(self):
        target = 'x86_64-unknown-linux-musl'
        folder, entries = release(target)
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'release.tar.gz'
            write_tar(path, entries, program=0o644)
            with self.assertRaisesRegex(AssertionError, 'archive lost executable permissions'):
                unpack(path, target, VERSION, Path(directory) / 'unpacked')
            for suffix, write, target in [('.tar.gz', write_tar, 'x86_64-unknown-linux-musl'),
                                          ('.zip', write_zip, 'x86_64-pc-windows-msvc')]:
                with self.subTest(suffix=suffix):
                    _, entries = release(target)
                    path = Path(directory) / f'large{suffix}'
                    write(path, entries)
                    # the program's 64 or 136 bytes are past this cap, as a 256 MiB file is past the real one
                    with patch.object(check_archive, 'LARGEST', 64), self.assertRaisesRegex(AssertionError, 'oversized release file'):
                        unpack(path, target, VERSION, Path(directory) / 'unpacked')

    def test_the_program_is_built_for_its_target(self):
        for target, body, said in [
            ('x86_64-unknown-linux-musl', elf(EM_X86_64), None),
            ('aarch64-unknown-linux-musl', elf(EM_AARCH64), None),
            ('aarch64-unknown-linux-musl', elf(EM_X86_64), 'wrong ELF architecture'),
            ('x86_64-unknown-linux-musl', elf(EM_X86_64, ident=b'\x01\x01'), 'not a 64-bit little-endian ELF'),
            ('x86_64-unknown-linux-musl', elf(EM_X86_64, ident=b'\x02\x02'), 'not a 64-bit little-endian ELF'),
            ('x86_64-pc-windows-msvc', pe(PE_AMD64), None),
            ('aarch64-pc-windows-msvc', pe(PE_ARM64, at=0xF8), None),
            ('x86_64-pc-windows-msvc', pe(PE_ARM64), 'wrong PE architecture'),
            ('x86_64-pc-windows-msvc', pe(PE_AMD64, signature=b'NE\0\0'), 'invalid PE signature'),
            ('x86_64-pc-windows-msvc', elf(EM_X86_64), 'not a Windows executable'),
            ('x86_64-apple-darwin', macho(CPU_X86_64), None),
            ('aarch64-apple-darwin', macho(CPU_ARM64), None),
            ('x86_64-apple-darwin', macho(CPU_ARM64), 'wrong Mach-O architecture'),
            ('aarch64-apple-darwin', macho(CPU_ARM64, magic=b'\xce\xfa\xed\xfe'), 'not a 64-bit Mach-O'),
        ]:
            with self.subTest(target=target, said=said), tempfile.TemporaryDirectory() as directory:
                binary = Path(directory) / 'fetchloom'
                binary.write_bytes(body)
                if said is None:
                    check_machine(binary, target)
                else:
                    with self.assertRaisesRegex(AssertionError, said):
                        check_machine(binary, target)


class ArchiveCheckTests(unittest.TestCase):
    """check_archive.py: the archive must ship the checkout's notices and the checked build, which
    the journey then runs."""

    TARGET = 'x86_64-unknown-linux-musl'

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        self.checkout = self.root / 'checkout'
        for name, source in SHIPPED.items():
            (self.checkout / source).parent.mkdir(parents=True, exist_ok=True)
            (self.checkout / source).write_bytes(f'{name} as committed\n'.encode())
        self.built = self.root / 'built'
        self.built.write_bytes(elf(EM_X86_64))
        (self.root / 'dist').mkdir()

    def check(self, program=None, license_text=None):
        folder = f'fetchloom-{VERSION}-{self.TARGET}'
        entries = [(f'{folder}/fetchloom', self.built.read_bytes() if program is None else program)]
        for name, source in SHIPPED.items():
            body = license_text if name == 'LICENSE' and license_text is not None else (self.checkout / source).read_bytes()
            entries.append((f'{folder}/{name}', body))
        write_tar(self.root / 'dist' / archive_name(self.TARGET, VERSION), entries)
        arguments = ['check_archive.py', '--target', self.TARGET, '--version', VERSION, '--commit', COMMIT,
                     '--built', str(self.built), '--proofs', str(self.root / 'proofs')]
        here = os.getcwd()
        # it unpacks into .release in the working folder, as in the checkout ci runs it from
        os.chdir(self.root)
        try:
            with patch.object(check_archive, 'ROOT', self.checkout), patch.object(sys, 'argv', arguments), \
                 patch('subprocess.run') as run:
                check_archive.main()
        finally:
            os.chdir(here)
        return run

    def test_the_checked_build_goes_on_to_the_journey(self):
        run = self.check()
        unpacked = self.root / '.release/artifact-bin' / self.TARGET / 'fetchloom'
        self.assertEqual(unpacked.read_bytes(), self.built.read_bytes())
        self.assertEqual(run.call_args.args[0], [sys.executable, 'python/ci_journey.py', '--binary', str(unpacked),
                                                 '--version', VERSION, '--commit', COMMIT,
                                                 '--report', str(self.root / 'proofs/archive.json')])
        self.assertEqual(run.call_args.kwargs, {'check': True})

    def test_a_changed_license_another_build_or_machine_is_refused(self):
        for case, change, said in [('license', {'license_text': b'edited\n'}, 'archive changed LICENSE'),
                                   ('build', {'program': elf(EM_X86_64) + b'rebuilt'}, 'differs from the checked release build'),
                                   ('machine', {'program': elf(EM_AARCH64)}, 'wrong ELF architecture')]:
            with self.subTest(case), self.assertRaisesRegex(AssertionError, said):
                self.check(**change)
