"""release_sbom.py takes the release sbom from the one x86_64 linux wheel."""

import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import release_sbom
from check_artifacts import TARGETS
from artifact_support import VERSION, wheel_name, write_zip


class ReleaseSbomTests(unittest.TestCase):
    OURS = json.dumps({'bomFormat': 'CycloneDX', 'metadata': {'component': {'name': 'fetchloom', 'version': VERSION}}})

    def wheel(self, folder, target, body, name=None):
        sboms = body if isinstance(body, dict) else {f'fetchloom-{VERSION}.dist-info/sboms/fetchloom.cyclonedx.json': body}
        write_zip(folder / (name or wheel_name(target)), sboms.items())

    def test_the_release_sbom_is_the_one_in_the_x86_64_linux_wheel(self):
        for body, kept in [(self.OURS, True), (self.OURS.replace(VERSION, '0.0.9'), False), ('{"bomFormat": "SPDX"}', False)]:
            with self.subTest(body=body), tempfile.TemporaryDirectory() as directory:
                dist, out = Path(directory) / 'dist', Path(directory) / 'sbom'
                dist.mkdir()
                self.wheel(dist, 'x86_64-unknown-linux-musl', body)
                self.wheel(dist, 'aarch64-apple-darwin', '{}')
                if kept:
                    self.assertEqual(release_sbom.release_sbom(dist, out, VERSION).read_text(), self.OURS)
                    self.assertEqual([path.name for path in out.iterdir()], [f'fetchloom-{VERSION}.cdx.json'])
                else:
                    with self.assertRaisesRegex(AssertionError, f'is not one of fetchloom {VERSION}'):
                        release_sbom.release_sbom(dist, out, VERSION)

    def test_one_x86_64_linux_wheel_with_one_sbom_is_needed(self):
        target = 'x86_64-unknown-linux-musl'
        reordered = f'fetchloom-{VERSION}-py3-none-' + '.'.join(sorted(TARGETS[target]['wheel'], reverse=True)) + '.whl'
        sbom = f'fetchloom-{VERSION}.dist-info/sboms/fetchloom.cyclonedx.json'
        for case, wheels, said in [
            ('no wheel', [], 'expected one x86_64 linux wheel'),
            ('two wheels', [(self.OURS, None), (self.OURS, reordered)], 'expected one x86_64 linux wheel'),
            ('no sbom', [({'fetchloom/__init__.py': b''}, None)], 'holds no single sbom'),
            ('two sboms', [({sbom: self.OURS, 'other.dist-info/sboms/fetchloom.cyclonedx.json': self.OURS}, None)],
             'holds no single sbom'),
        ]:
            with self.subTest(case), tempfile.TemporaryDirectory() as directory:
                dist = Path(directory)
                for body, name in wheels:
                    self.wheel(dist, target, body, name)
                with self.assertRaisesRegex(AssertionError, said):
                    release_sbom.release_sbom(dist, dist / 'sbom', VERSION)

    def test_the_command_says_where_it_wrote_the_sbom(self):
        with tempfile.TemporaryDirectory() as directory:
            dist, out = Path(directory) / 'dist', Path(directory) / 'sbom'
            dist.mkdir()
            self.wheel(dist, 'x86_64-unknown-linux-musl', self.OURS)
            printed = io.StringIO()
            with patch.object(sys, 'argv', ['release_sbom.py', str(dist), str(out), '--version', VERSION]), \
                 contextlib.redirect_stdout(printed):
                release_sbom.main()
        self.assertEqual(printed.getvalue(), f'wrote {out / f"fetchloom-{VERSION}.cdx.json"}\n')
