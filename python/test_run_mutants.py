"""run_mutants.py refuses an unbounded mutation selection and runs what it selected."""

import contextlib
import io
import json
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import run_mutants
from run_mutants import (
    exactly,
    marked,
    mutation_run,
    named,
    parse_arguments,
    require_selection,
    selection,
    source_file,
)


class MutationTests(unittest.TestCase):
    def test_selection_is_exact_nonempty_and_capped(self):
        file = 'src/place.rs'
        names = [f'{file}:{number}: replace place -> bool with false' for number in range(12)]
        chosen, shard = selection(file, '\n'.join(names))
        self.assertEqual(chosen, names[:6])
        self.assertEqual(shard, '0/2')
        for text in ['', 'src/other.rs:1: replace function',
                     'src/place.rs:1: replace \x1b[33mfunction\x1b[0m with ()']:
            with self.subTest(text=text), self.assertRaises(AssertionError):
                selection(file, text)
        for count in [1, 10, 11, 99, 101]:
            chosen, shard = selection(file, '\n'.join(f'{file}:{n}: change' for n in range(count)))
            self.assertGreater(len(chosen), 0)
            self.assertLessEqual(len(chosen), 10)

    def test_a_later_slice_is_the_next_run_of_names_and_one_past_the_last_is_refused(self):
        file = 'src/place.rs'
        names = '\n'.join(f'{file}:{number}: replace place -> bool with false' for number in range(12))
        self.assertEqual(selection(file, names, 1), (names.splitlines()[6:], '1/2'))
        for slice in [2, -1]:
            with self.subTest(slice=slice), self.assertRaisesRegex(AssertionError, 'choose a slice from 0 to 1'):
                selection(file, names, slice)

    def test_tool_preview_and_executed_mutants_must_match_the_selection(self):
        expected = ['src/place.rs:1: replace function', 'src/place.rs:2: replace condition']
        require_selection(expected, list(reversed(expected)))
        for actual in [expected[:1], expected + ['src/place.rs:3: delete field'], expected + expected[:1]]:
            with self.subTest(actual=actual), self.assertRaises(AssertionError):
                require_selection(expected, actual)

    def test_a_name_regex_finds_one_to_ten_mutants_and_matches_only_them(self):
        file = 'src/place.rs'
        names = [f'{file}:1454:21: replace match guard size <= BLOCK with {value} in transfer'
                 for value in ['true', 'false']]
        names += [f'{file}:1452:5: replace transfer -> io::Result<()> with Ok(())',
                  f'{file}:1460:28: replace == with != in transfer']
        found = named(file, '\n'.join(names), r':(1452|1454):')
        self.assertEqual(found, names[:3])
        pattern = exactly(found)
        self.assertEqual([name for name in names if re.search(pattern, name)], found)
        self.assertIsNone(re.search(pattern, names[2] + ' twice'))
        many = '\n'.join(f'{file}:{line}:5: replace place -> bool with false' for line in range(11))
        for text, regex in [('\n'.join(names), ':1999:'), (many, 'place')]:
            with self.subTest(regex=regex), self.assertRaisesRegex(AssertionError, 'name one to ten'):
                named(file, text, regex)

    def test_the_diff_adds_the_line_each_named_mutant_starts_on(self):
        file = 'src/place.rs'
        source = 'one\ntwo\nthree\nfour\nfive\nsix\n'
        names = [f'{file}:{line}:{column}: change' for line, column in [(5, 1), (2, 1), (3, 1), (3, 9)]]
        self.assertEqual(marked(file, source, names).splitlines(), [
            '--- a/src/place.rs', '+++ b/src/place.rs',
            '@@ -1,0 +2,2 @@', '+two', '+three',
            '@@ -2,0 +5,1 @@', '+five',
        ])

    def test_lib_tests_judge_each_mutant_unless_every_target_is_asked_for(self):
        self.assertEqual(parse_arguments(['src/place.rs']).tests, 'lib')
        for tests, wanted, unwanted in [('lib', '--lib', '--all-targets'), ('all', '--all-targets', '--lib')]:
            with self.subTest(tests=tests):
                command = mutation_run(['cargo', 'mutants'], tests, Path('out'))
                cargo = command[command.index('--') + 1:]
                self.assertIn(wanted, cargo)
                self.assertNotIn(unwanted, cargo)

    def test_each_mutant_is_timed_against_the_measured_baseline(self):
        command = mutation_run(['cargo', 'mutants'], 'lib', Path('out'))
        tool = command[:command.index('--')]
        # a fixed --timeout also caps the unmutated baseline, which then tests nothing
        self.assertNotIn('--timeout', tool)
        self.assertEqual(tool[tool.index('--timeout-multiplier') + 1], '3')

    def test_file_scope_stays_within_rust_source(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'src').mkdir()
            (root / 'src/place.rs').write_text('fn place() {}', encoding='utf-8')
            (root / 'Cargo.toml').write_text('', encoding='utf-8')
            self.assertEqual(source_file(root, 'src/place.rs'), 'src/place.rs')
            for path in ['src/missing.rs', 'Cargo.toml', 'src/*.rs', '../outside.rs']:
                with self.subTest(path=path), self.assertRaises(AssertionError):
                    source_file(root, path)


class MutationRun(unittest.TestCase):
    """run_mutants.py against a stand-in for cargo-mutants 27.1, which deep.yml pins.

    its k-th of n slices is the k-th run of mutants from the listing, each run as long as the
    total divided by n, rounded up. its --re lets through the struct-field mutants it does not
    name.
    """

    FILE = 'src/place.rs'

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.output = Path(folder.name) / 'mutants'
        self.names = [f'{self.FILE}:{line}:5: replace place -> bool with false' for line in range(12)]
        self.files = {}
        self.slices = None
        self.code = 0
        self.planned = None
        self.executed = None
        self.unnamed = []
        self.ran = []

    def mutants(self, command, **options):
        """answer ``command`` as cargo-mutants would."""
        if '--list' in command:
            names = self.names
            if '--shard' in command:
                k, n = map(int, command[command.index('--shard') + 1].split('/'))
                size = self.slices or -(-len(names) // n)
                names = names[k * size:(k + 1) * size]
            if '--re' in command:
                pattern = command[command.index('--re') + 1]
                names = [name for name in names if re.search(pattern, name) or name in self.unnamed]
            listing = [{'file': self.files.get(name, self.FILE), 'name': name} for name in names]
            return subprocess.CompletedProcess(command, 0, json.dumps(listing), '')
        self.ran.append(command)
        given = self.names[:6] if self.planned is None else self.planned
        out = Path(command[command.index('--output') + 1]) / 'mutants.out'
        out.mkdir(parents=True, exist_ok=True)
        (out / 'mutants.json').write_text(json.dumps([{'name': name} for name in given]), encoding='utf-8')
        executed = given if self.executed is None else self.executed
        outcomes = [{'scenario': 'Baseline', 'summary': 'Success'},
                    *({'scenario': {'Mutant': {'name': name}}, 'summary': 'CaughtMutant'} for name in executed)]
        (out / 'outcomes.json').write_text(json.dumps({'outcomes': outcomes}), encoding='utf-8')
        return subprocess.CompletedProcess(command, self.code)

    def main(self, *options):
        """run_mutants.py's exit code and what it printed."""
        printed = io.StringIO()
        with patch.object(sys, 'argv', ['run_mutants.py', self.FILE, '--output', str(self.output), *options]), \
             patch.object(run_mutants.subprocess, 'run', side_effect=self.mutants), \
             contextlib.redirect_stdout(printed), self.assertRaises(SystemExit) as stopped:
            run_mutants.main()
        return stopped.exception.code, printed.getvalue()

    def test_the_first_slice_is_announced_run_and_checked(self):
        for code in [0, 2]:
            with self.subTest(code=code):
                self.code, self.ran = code, []
                exit_code, printed = self.main()
                self.assertEqual(exit_code, code)
                self.assertEqual(printed.splitlines(), [
                    f'6 selected mutants in {self.FILE}, slice 0 of 2, judged by the lib tests; '
                    'the unmutated baseline runs first', *self.names[:6]])
                self.assertEqual(json.loads((self.output / 'selected.json').read_text(encoding='utf-8')), self.names[:6])
                self.assertEqual(self.ran[0][:11], ['cargo', 'mutants', '--file', self.FILE, '--colors', 'never',
                                                    '--shard', '0/2', '--sharding', 'slice', '--baseline'])

    def test_a_later_slice_is_announced_and_run(self):
        self.planned = self.names[6:]
        exit_code, printed = self.main('--slice', '1')
        self.assertEqual(exit_code, 0)
        self.assertEqual(printed.splitlines()[0], f'6 selected mutants in {self.FILE}, slice 1 of 2, judged by the lib tests; '
                                                  'the unmutated baseline runs first')
        self.assertEqual(self.ran[0][6:9], ['--shard', '1/2', '--sharding'])

    def test_named_mutants_are_announced_and_run_by_their_lines_and_names(self):
        self.planned = [self.names[3], self.names[7]]
        exit_code, printed = self.main('--mutants', ':(3|7):')
        self.assertEqual(exit_code, 0)
        self.assertEqual(printed.splitlines(), [
            f'2 selected mutants in {self.FILE}, found by :(3|7):, judged by the lib tests; '
            'the unmutated baseline runs first', *self.planned])
        command = self.ran[0]
        self.assertNotIn('--shard', command)
        regex = command[command.index('--re') + 1]
        self.assertEqual([name for name in self.names if re.search(regex, name)], self.planned)
        diff = Path(command[command.index('--in-diff') + 1]).read_text(encoding='utf-8')
        self.assertEqual([line for line in diff.splitlines() if line.startswith('@@')],
                         ['@@ -2,0 +3,1 @@', '@@ -5,0 +7,1 @@'])

    def test_a_named_run_is_refused_before_it_builds(self):
        field = f'{self.FILE}:3:9: delete field limit from struct Placer expression in place'
        for case, options, said in [
            ('with a slice', ('--mutants', ':3:5:', '--slice', '1'), 'not both'),
            ('none found', ('--mutants', ':99:'), 'name one to ten'),
            ('a field let through', ('--mutants', ':3:5:'), 'differs from the announced selection'),
        ]:
            with self.subTest(case):
                self.setUp()
                self.names.append(field)
                self.unnamed = [field]
                with self.assertRaisesRegex(AssertionError, said):
                    self.main(*options)
                self.assertEqual(self.ran, [])

    def test_a_run_that_tested_other_mutants_fails(self):
        # the plan is checked whatever the run's end, the outcomes when it judged every mutant:
        # 0 when all were caught, 2 when some were missed
        for change, code in [('planned', 4), ('executed', 0), ('executed', 2)]:
            with self.subTest(change=change, code=code):
                self.setUp()
                self.code = code
                setattr(self, change, self.names[:5])
                with self.assertRaisesRegex(AssertionError, 'differs from the announced selection'):
                    self.main()

    def test_a_run_without_outcomes_to_check_keeps_its_exit_code(self):
        # cargo-mutants exits 4 when the unmutated tree fails its tests, and judges no mutant
        self.code, self.executed = 4, []
        self.assertEqual(self.main()[0], 4)

    def test_a_listing_outside_the_file_or_an_uneven_slice_fails(self):
        for case, said in [('escaped', 'escaped the requested file'), ('slice', 'differs from the announced selection')]:
            with self.subTest(case):
                self.setUp()
                if case == 'escaped':
                    self.files[self.names[3]] = 'src/other.rs'
                else:
                    self.slices = 5
                with self.assertRaisesRegex(AssertionError, said):
                    self.main()
                self.assertEqual(self.ran, [])
