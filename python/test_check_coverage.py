"""check_coverage.py reports the summary of a profile and refuses one with no subprocess coverage."""

import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import check_coverage
from check_coverage import summary
from ci_journey import ROOT


def coverage(root, main=1, lib=1):
    """an LLVM export whose src/main.rs and src/lib.rs under ``root`` ran ``main`` and ``lib``
    functions."""
    totals = {'lines': {'count': 8, 'covered': 4, 'percent': 50.0},
              'functions': {'count': 3, 'covered': 1, 'percent': 100 / 3},
              'regions': {'count': 3, 'covered': 2, 'percent': 200 / 3}}
    return {'type': 'llvm.coverage.json.export', 'data': [{
        'totals': totals,
        'files': [{'filename': str(root / name), 'summary': {'functions': {'covered': covered}}}
                  for name, covered in [('src/main.rs', main), ('src/lib.rs', lib)]],
    }]}


class CoverageTests(unittest.TestCase):
    def test_the_summary_tables_the_totals(self):
        root = Path.cwd()
        self.assertEqual(summary(coverage(root), root).splitlines(), [
            '## linux coverage', '', 'CLI subprocess profiles include src/main.rs and src/lib.rs.', '',
            '| measure | covered | total | percent |', '|---|---:|---:|---:|',
            '| lines | 4 | 8 | 50.00% |', '| functions | 1 | 3 | 33.33% |', '| regions | 2 | 3 | 66.67% |',
            '', 'coverage identifies gaps; no percentage threshold is enforced.',
        ])

    def test_child_executable_must_contribute_coverage(self):
        root = Path.cwd()

        def change(edit):
            document = coverage(root)
            edit(document, document['data'][0]['files'])
            return document

        for case, document, said in [
            ('another export', change(lambda document, files: document.update(type='llvm.profdata')),
             'not an LLVM coverage export'),
            ('two reports', change(lambda document, files: document['data'].append(document['data'][0])),
             'expected one coverage report'),
            ('main.rs unrun', coverage(root, main=0), 'src/main.rs was not executed'),
            ('lib.rs unrun', coverage(root, lib=0), 'src/lib.rs was not executed'),
            ('main.rs of another checkout',
             change(lambda document, files: files[0].update(filename=str(root / 'other/src/main.rs'))),
             'src/main.rs was not executed'),
            ('main.rs twice', change(lambda document, files: files.append(files[0])), 'src/main.rs was not executed'),
        ]:
            with self.subTest(case), self.assertRaisesRegex(AssertionError, said):
                summary(document, root)

    def test_the_summary_is_added_to_the_step_summary(self):
        with tempfile.TemporaryDirectory() as folder:
            report, steps = Path(folder, 'coverage.json'), Path(folder, 'summary.md')
            report.write_text(json.dumps(coverage(ROOT)), encoding='utf-8')
            steps.write_text('earlier steps\n', encoding='utf-8')
            printed = io.StringIO()
            with patch.object(sys, 'argv', ['check_coverage.py', str(report), '--summary', str(steps)]), \
                 contextlib.redirect_stdout(printed):
                check_coverage.main()
            table = summary(coverage(ROOT), ROOT)
            self.assertEqual(steps.read_text(encoding='utf-8'), 'earlier steps\n' + table)
        self.assertEqual(printed.getvalue(), table + '\n')

    def test_a_binary_that_linked_a_plain_library_fails(self):
        # run 43177722472's export, cut to its src/main.rs and src/lib.rs records: the binary ran,
        # but around a library built without instrumentation
        fixture = ROOT / 'tests/fixtures/coverage/plain-library.json'
        document = json.loads(fixture.read_text(encoding='utf-8'))
        with self.assertRaisesRegex(AssertionError, 'src/lib.rs'):
            summary(document, Path('/home/runner/work/fetchloom/fetchloom'))
