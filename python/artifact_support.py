"""builders the artifact check tests share: executable heads, wheels, archives and proofs made in memory."""

import io
import tarfile
import warnings
import zipfile

from check_archive import SHIPPED
from check_artifacts import TARGETS, archive_name


VERSION = '0.1.0'
COMMIT = 'a' * 40
# the machine fields of each executable format, as the ELF, PE and Mach-O specifications number them
EM_X86_64, EM_AARCH64 = 62, 183
PE_AMD64, PE_ARM64 = 0x8664, 0xAA64
CPU_X86_64, CPU_ARM64 = 0x01000007, 0x0100000C


def elf(machine, ident=b'\x02\x01'):
    """the head of an ELF executable for ``machine``, ``ident`` naming its class and byte order."""
    body = bytearray(64)
    body[:6] = b'\x7fELF' + ident
    body[18:20] = machine.to_bytes(2, 'little')
    return bytes(body)


def pe(machine, signature=b'PE\0\0', at=0x80):
    """the head of a windows executable for ``machine``, its PE header ``at`` the offset its DOS
    header names."""
    body = bytearray(at + 8)
    body[:2] = b'MZ'
    body[60:64] = at.to_bytes(4, 'little')
    body[at:at + 4] = signature
    body[at + 4:at + 6] = machine.to_bytes(2, 'little')
    return bytes(body)


def macho(cpu, magic=b'\xcf\xfa\xed\xfe'):
    """the head of a mach-o executable for ``cpu``."""
    return magic + cpu.to_bytes(4, 'little') + bytes(24)


def wheel_files(binary, recorded=VERSION, notices=True):
    """the files of a wheel as maturin writes it, holding ``binary``, and the third-party
    licenses when ``notices``."""
    info = f'fetchloom-{recorded}.dist-info'
    metadata = f'Name: fetchloom\nVersion: {recorded}\nRequires-Python: >=3.10\n'
    files = {'fetchloom/__init__.py': b'', 'fetchloom/py.typed': b'',
             f'fetchloom-{recorded}.data/scripts/fetchloom': binary}
    if notices:
        metadata += 'License-File: THIRD-PARTY-LICENSES\n'
        files[f'{info}/licenses/THIRD-PARTY-LICENSES'] = b'crate notices\n'
    files[f'{info}/METADATA'] = metadata.encode()
    return files


def write_wheel(path, binary, recorded=VERSION, notices=True):
    write_zip(path, wheel_files(binary, recorded, notices).items())


def write_zip(path, entries):
    """a zip at ``path`` of ``entries``, each a name and its bytes, a name ending in / a folder."""
    with zipfile.ZipFile(path, 'w') as archive, warnings.catch_warnings():
        # a test may put one name in twice
        warnings.simplefilter('ignore', UserWarning)
        for name, body in entries:
            archive.writestr(name, body)


def write_tar(path, entries, program=0o755):
    """a tar.gz at ``path`` of ``entries``, each a name and its bytes, a name ending in / a folder;
    the program gets the mode ``program``."""
    with tarfile.open(path, 'w:gz') as archive:
        for name, body in entries:
            entry = tarfile.TarInfo(name.rstrip('/'))
            if name.endswith('/'):
                entry.type, entry.mode = tarfile.DIRTYPE, 0o755
                archive.addfile(entry)
            else:
                entry.size, entry.mode = len(body), program if name.endswith('/fetchloom') else 0o644
                archive.addfile(entry, io.BytesIO(body))


def release(target, program=None):
    """the folder of ``target``'s release archive and its entries, each shipped file holding its
    own name."""
    folder = f'fetchloom-{VERSION}-{target}'
    name = 'fetchloom.exe' if 'windows' in target else 'fetchloom'
    body = program if program is not None else pe(PE_AMD64) if 'windows' in target else elf(EM_X86_64)
    return folder, [(f'{folder}/{name}', body), *((f'{folder}/{shipped}', shipped.encode()) for shipped in SHIPPED)]


def wheel_name(target, version=VERSION):
    return f'fetchloom-{version}-py3-none-' + '.'.join(sorted(TARGETS[target]['wheel'])) + '.whl'


def proof(target, stage, version=VERSION):
    """what a passing ``stage`` of ``target``'s job records."""
    current = '3.14.7' if target == 'x86_64-apple-darwin' else '3.15.2'
    return {'ok': True, 'version': version, 'commit': COMMIT, 'binary_sha256': 'b' * 64,
            'helper': stage.startswith('wheel-'), 'python': '3.10.11' if stage == 'wheel-minimum' else current}


def packages(target, version=VERSION, wheel_version=VERSION):
    """the names of the packages ``target``'s job builds."""
    names = [archive_name(target, version), wheel_name(target, wheel_version)]
    if 'deb' in TARGETS[target]:
        names.append(f"fetchloom_{version}_{TARGETS[target]['deb']}.deb")
    return names
