"""ci_journey.py runs the install journey against a loopback server with nothing from the machine."""

import contextlib
import hashlib
import io
import json
import os
import socket
import stat
import sys
import tempfile
import unittest
import urllib.error
import urllib.request
import zipfile
from pathlib import Path
from unittest.mock import patch

import ci_journey
from ci_journey import (
    DATA,
    DIGEST,
    Journey,
    Server,
    check_version,
    environment,
    fixtures,
    remove_tree,
    wheel_version,
)
from artifact_support import COMMIT, VERSION


class VersionTests(unittest.TestCase):
    def test_version_prefix_does_not_accept_another_version(self):
        with patch('ci_journey.subprocess.check_output', return_value='fetchloom 0.1.01\n'):
            with self.assertRaises(AssertionError):
                check_version(Path('fetchloom'), VERSION)

    def test_a_wheel_spells_a_pre_release_as_pep_440_does(self):
        for cargo, python in [('0.1.0', '0.1.0'), ('0.1.0-rc.1', '0.1.0rc1'),
                              ('1.2.3-alpha.4', '1.2.3a4'), ('1.2.3-beta.10', '1.2.3b10')]:
            with self.subTest(cargo=cargo):
                self.assertEqual(wheel_version(cargo), python)
        for other in ['0.1.0-dev.1', '0.1.0-rc', '0.1.0+build.1']:
            with self.subTest(other=other), self.assertRaises(AssertionError):
                wheel_version(other)

    def test_python_module_entrypoint_keeps_its_interpreter_arguments(self):
        command = [Path('venv/python'), '-I', '-m', 'fetchloom']
        with patch('ci_journey.subprocess.check_output', return_value='fetchloom 0.1.0\n') as run:
            check_version(command, VERSION)
        self.assertEqual(run.call_args.args[0], [str(Path('venv/python')), '-I', '-m', 'fetchloom', '--version'])

    def test_a_build_must_name_the_commit_it_came_from(self):
        said = f'fetchloom 0.1.0\ncommit {COMMIT}\n'
        with patch('ci_journey.subprocess.check_output', return_value=said) as run:
            self.assertEqual(check_version(Path('fetchloom'), VERSION, commit=COMMIT), said)
            self.assertEqual(run.call_args.args[0], ['fetchloom', '--version', '-v'])
            with self.assertRaisesRegex(AssertionError, f'the artifact does not identify commit {"b" * 40}'):
                check_version(Path('fetchloom'), VERSION, commit='b' * 40)


class LoopbackServerTests(unittest.TestCase):
    def test_serving_needs_no_name_lookup(self):
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        with patch('socket.getfqdn', side_effect=AssertionError('the server looked up a name')), \
             Server({'/file': b'body'}) as server, opener.open(server.url('/file'), timeout=10) as response:
            self.assertEqual(response.read(), b'body')

    def test_the_server_answers_each_name_it_holds_and_counts_every_request(self):
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        body = b'sepal_length\n'
        with Server({"/my data's.csv": body}) as server:
            url = server.url("/my data's.csv")
            self.assertEqual(url, server.origin + '/my%20data%27s.csv')
            with opener.open(urllib.request.Request(url, method='HEAD'), timeout=10) as response:
                self.assertEqual((response.status, response.read()), (200, b''))
                self.assertEqual((response.headers['Content-Length'], response.headers['ETag']),
                                 (str(len(body)), '"' + hashlib.sha256(body).hexdigest() + '"'))
            # a body after HEAD's headers would be the next answer's start, which urllib never reads
            port = int(server.origin.rsplit(':', 1)[1])
            with socket.create_connection(('127.0.0.1', port), timeout=10) as connection:
                connection.sendall(b"HEAD /my%20data%27s.csv HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
                answer = b''.join(iter(lambda: connection.recv(65536), b''))
            self.assertEqual(answer.split(b'\r\n\r\n', 1)[1], b'')
            with opener.open(url, timeout=10) as response:
                self.assertEqual(response.read(), body)
            with self.assertRaises(urllib.error.HTTPError) as missing:
                opener.open(server.url('/other.csv'), timeout=10)
            missing.exception.close()
            self.assertEqual(missing.exception.code, 404)
            self.assertEqual(server.count(), 4)
            self.assertEqual(server.requests, [('HEAD', "/my data's.csv"), ('HEAD', "/my data's.csv"), ('GET', "/my data's.csv"),
                                               ('GET', '/other.csv')])


class JourneyTests(unittest.TestCase):
    def test_the_journey_runs_with_no_credentials_proxies_or_settings_of_the_machine(self):
        machine = {'PATH': os.environ['PATH'], 'LANG': 'en_US.UTF-8', 'FETCHLOOM_CACHE': 'mine', 'FETCHLOOM_OFFLINE': '1',
                   'AWS_SECRET_ACCESS_KEY': 's', 'HF_TOKEN': 't', 'KAGGLE_KEY': 'k', 'DATAVERSE_KEY': 'd',
                   'ONEDRIVECOMMERCIAL': 'od', 'GITHUB_TOKEN': 'g', 'https_proxy': 'http://proxy:3128', 'NO_PROXY': 'corp',
                   'PYTHONPATH': 'src', 'PYTHONHOME': 'py', 'XDG_CACHE_HOME': 'xc', 'XDG_CONFIG_HOME': 'xg', 'NETRC': 'n'}
        home, cache = Path('journey', 'home'), Path('journey', 'cache')
        given = {'PATH': os.environ['PATH'], 'LANG': 'en_US.UTF-8', 'HOME': str(home), 'USERPROFILE': str(home),
                 'APPDATA': str(home), 'LOCALAPPDATA': str(home), 'FETCHLOOM_KEYRING': '0', 'CI': '1', 'CLICOLOR': '0',
                 'NO_PROXY': '127.0.0.1', 'LC_ALL': 'C.UTF-8'}
        with patch.dict(os.environ, machine, clear=True):
            self.assertEqual(environment(home), given)
            self.assertEqual(environment(home, cache, 'http://127.0.0.1:9'),
                             {**given, 'FETCHLOOM_CACHE': str(cache), 'FETCHLOOM_ALLOWED_ORIGINS': 'http://127.0.0.1:9'})

    def test_a_clone_takes_the_manifest_and_the_pins(self):
        with tempfile.TemporaryDirectory() as directory, Server({}) as server:
            journey = Journey(Path(directory, 'fetchloom'), Path(directory), server)
            source = journey.project('original')
            for name in ['data.toml', 'data.lock']:
                (source / name).write_text(name, encoding='utf-8')
            (source / 'data').mkdir()
            self.assertEqual(sorted(path.name for path in journey.clone(source, 'first').iterdir()), ['data.lock', 'data.toml'])
            (source / 'data.lock.d').mkdir()
            (source / 'data.lock.d/clean.lock').write_text('listed pins', encoding='utf-8')
            second = journey.clone(source, 'second')
            self.assertEqual(sorted(path.name for path in second.iterdir()), ['data.lock', 'data.lock.d', 'data.toml'])
            self.assertEqual((second / 'data.lock.d/clean.lock').read_text(encoding='utf-8'), 'listed pins')

    def test_a_tree_of_placed_read_only_files_is_removed(self):
        with tempfile.TemporaryDirectory() as directory:
            data = Path(directory, 'data')
            (data / 'iris').mkdir(parents=True)
            (data / 'iris/iris.csv').write_bytes(DATA)
            # as a placed link to the cache's copy is, which windows refuses to delete
            (data / 'iris/iris.csv').chmod(stat.S_IREAD)
            remove_tree(data)
            self.assertFalse(data.exists())
            remove_tree(data)
        # windows refuses to delete it, so it is made writable and deleted again
        with tempfile.TemporaryDirectory() as directory:
            placed = Path(directory, 'iris.csv')
            placed.write_bytes(DATA)
            placed.chmod(stat.S_IREAD)
            retried = []

            def unlink(name):
                retried.append(stat.S_IMODE(os.stat(name).st_mode) & stat.S_IWRITE)
                os.unlink(name)

            def refused(path, onerror):
                onerror(unlink, str(placed), (PermissionError, PermissionError(13, 'Access is denied'), None))

            with patch.object(ci_journey.shutil, 'rmtree', refused):
                remove_tree(Path(directory))
            self.assertEqual((retried, placed.exists()), ([stat.S_IWRITE], False))

    def test_the_fixtures_hold_the_bytes_the_journey_checks(self):
        served = fixtures()
        self.assertEqual((served['/iris.csv'], hashlib.sha256(DATA).hexdigest()), (DATA, DIGEST))
        with zipfile.ZipFile(io.BytesIO(served['/bundle.zip'])) as bundle:
            self.assertEqual({name: bundle.read(name) for name in bundle.namelist()},
                             {'bundle/train.txt': b'archive fixture\n', 'bundle/empty': b''})

    def test_the_journey_reports_what_it_checked(self):
        started = []

        class Checked:
            def __init__(self, binary, root, server):
                started.append((binary, root, server.origin))

            def check(self, version, commit, helper):
                return {'ok': True, 'version': version, 'commit': commit, 'helper': helper}

        with tempfile.TemporaryDirectory() as directory:
            work, report = Path(directory, 'work'), Path(directory, 'proofs/x86_64/archive.json')
            work.mkdir()
            arguments = ['ci_journey.py', '--binary', 'fetchloom', '--version', '0.1.0-rc.1', '--commit', COMMIT,
                         '--work-root', str(work), '--report', str(report)]
            printed = io.StringIO()
            with patch.object(ci_journey, 'Journey', Checked), patch.object(sys, 'argv', arguments), \
                 contextlib.redirect_stdout(printed):
                ci_journey.main()
            result = {'ok': True, 'version': '0.1.0-rc.1', 'commit': COMMIT, 'helper': False}
            self.assertEqual(report.read_text(encoding='utf-8'), json.dumps(result, indent=2) + '\n')
            self.assertEqual(printed.getvalue(), json.dumps(result) + '\n')
            (binary, root, origin), = started
            self.assertEqual((binary, root.parent), (Path('fetchloom'), work))
            self.assertTrue(origin.startswith('http://127.0.0.1:'))
            self.assertEqual(list(work.iterdir()), [])
            # without --report, as a local run gives it, the proof goes to stdout alone
            printed = io.StringIO()
            with patch.object(ci_journey, 'Journey', Checked), patch.object(sys, 'argv', arguments[:-2]), \
                 contextlib.redirect_stdout(printed):
                ci_journey.main()
            self.assertEqual(printed.getvalue(), json.dumps(result) + '\n')
            self.assertEqual(sorted(path.name for path in Path(directory).iterdir()), ['proofs', 'work'])
        with patch.object(ci_journey, 'helper_worker') as worker, patch.object(ci_journey, 'Journey') as journey, \
             patch.object(sys, 'argv', ['ci_journey.py', '--helper-worker', 'project', '--binary', 'fetchloom']):
            ci_journey.main()
        worker.assert_called_once_with(Path('project'), Path('fetchloom'))
        journey.assert_not_called()


@unittest.skipIf(os.name == 'nt', 'stands in for fetchloom with a python script')
class JourneyRunTests(unittest.TestCase):
    # stands in for fetchloom: it answers with the status and exits with the code its last two
    # arguments name
    PROGRAM = ("import json, os, sys\n"
               "status, code = sys.argv[-2:]\n"
               "print(json.dumps({'status': status, 'arguments': sys.argv[1:], 'cache': os.environ['FETCHLOOM_CACHE']}))\n"
               "sys.exit(int(code))\n")

    def test_a_run_must_end_as_it_was_meant_to(self):
        with tempfile.TemporaryDirectory() as directory, Server({}) as server:
            root = Path(directory)
            program = root / 'fetchloom'
            program.write_text(f'#!{sys.executable}\n{self.PROGRAM}', encoding='utf-8')
            program.chmod(0o755)
            journey = Journey(program, root, server)
            project = journey.project('project')
            printed = io.StringIO()
            with contextlib.redirect_stdout(printed):
                answer = journey.run(project, 'ok', '0')
                self.assertEqual((answer['arguments'], answer['cache']), (['--json', '-C', str(project), 'ok', '0'], str(root / 'cache')))
                self.assertEqual(journey.run(project, 'error', '2', success=False)['status'], 'error')
                self.assertEqual(journey.run(project, 'ok', '0', cache=root / 'fresh')['cache'], str(root / 'fresh'))
                for status, code, success in [('error', '0', True), ('ok', '2', True), ('ok', '0', False), ('error', '0', False)]:
                    with self.subTest(status=status, code=code, success=success), self.assertRaises(AssertionError):
                        journey.run(project, status, code, success=success)
        self.assertEqual(printed.getvalue().splitlines()[:2], ['+ fetchloom ok 0 => 0', '+ fetchloom error 2 => 2'])
