import contextlib
import io
import json
from pathlib import Path
import re
import shutil
import sys
import tempfile
import unittest
from unittest import mock
import xml.etree.ElementTree as ET

import render


class Quiet(unittest.TestCase):
    """keeps the line each render prints, which says where it wrote."""

    def setUp(self):
        self.printed = self.enterContext(contextlib.redirect_stdout(io.StringIO()))


class RenderTests(Quiet):
    def test_failed_runs_do_not_lower_median(self):
        summary = render.summarize([
            {"status": "passed", "wall_seconds": 3, "user_seconds": 1, "sys_seconds": .5},
            {"status": "failed", "wall_seconds": .1},
            {"status": "passed", "wall_seconds": 5, "user_seconds": 2, "sys_seconds": 1},
        ])
        self.assertEqual(summary["median"], 4)
        self.assertEqual(summary["low"], 3)
        self.assertEqual(summary["high"], 5)
        self.assertEqual(summary["failures"], 1)
        self.assertEqual(summary["cpu"], 2.25)
        self.assertIsNone(render.summarize([{"status": "failed"}])["median"])
        late = render.summarize([{"status": "failed", "timeout": True}, {"status": "passed", "wall_seconds": 1}])
        self.assertEqual((render.empty_bar_word(late), render.failure_text(late)), ("timed out", "1/2 timed out"))
        mixed = render.summarize([{"status": "failed", "timeout": True}, {"status": "failed"}])
        self.assertEqual((render.empty_bar_word(mixed), render.failure_text(mixed)), ("failed", "2/2"))

    def test_archive_story_names_its_members(self):
        self.assertEqual(render.story("s4", 10000, 4096),
                         "a zip of 10,000 files of 4 KiB each, downloaded, checked and unpacked")
        self.assertEqual(render.story("s8", 100, 1 << 20),
                         "a tar.gz of 100 files of csv, about 1 MiB each, downloaded, checked and unpacked")

    def test_resume_note_covers_cpu_and_memory_of_both_attempts(self):
        root = Path(tempfile.mkdtemp(prefix="fl-bench-"))
        (root / "report" / "docs" / "dev" / "performance").mkdir(parents=True)
        try:
            record = dict(kind="lab", scenario="s7", profile="home", filesystem="ext4", tool="fetchloom",
                          quick=True, count=1, file_size=4, status="passed", wall_seconds=1,
                          body_bytes_ratio=1.0)
            (root / "runs.jsonl").write_text(json.dumps(record))
            (root / "meta.json").write_text(json.dumps(dict(kind="lab", quick=True)))
            render.render(root, root / "report")
            page = (root / "report" / "docs" / "dev" / "performance" / "benchmarks.md").read_text()
            self.assertIn("Wall time is the second attempt. CPU adds both attempts, peak memory is the larger "
                          "of the two and bytes cover both", page)
        finally:
            shutil.rmtree(root)

    def test_rerender_drops_a_hero_card_without_a_verdict(self):
        root = Path(tempfile.mkdtemp(prefix="fl-bench-"))
        (root / "report" / "docs" / "dev" / "performance").mkdir(parents=True)
        charts = root / "report" / "docs" / "assets" / "bench"
        try:
            rows = headline_rows(curl=2)
            (root / "runs.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows))
            (root / "meta.json").write_text(json.dumps(lab_meta(rows, comparators={"ext4/home/s1": "curl"})))
            render.render(root, root / "report")
            self.assertTrue((charts / "hero-s1-home-ext4.svg").exists())
            self.assertTrue((charts / "hero-s1-home-ext4-dark.svg").exists())
            rows[0] = dict(rows[0], status="failed")
            (root / "runs.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows))
            render.render(root, root / "report")
            self.assertTrue((charts / "s1-home-ext4.svg").exists())
            self.assertEqual(sorted(path.name for path in charts.glob("hero-*")), [])
        finally:
            shutil.rmtree(root)

    def test_renderer_rejects_mixed_smoke_and_full_conditions(self):
        root = Path(tempfile.mkdtemp(prefix="fl-bench-"))
        (root / "report" / "docs" / "dev" / "performance").mkdir(parents=True)
        try:
            records = [dict(kind="lab", scenario="s1", profile="lan", filesystem="ext4",
                            tool="fetchloom", quick=quick, count=1, file_size=size,
                            status="passed", wall_seconds=1)
                       for quick, size in ((True, 2097152), (False, 1073741824))]
            (root / "runs.jsonl").write_text("\n".join(json.dumps(row) for row in records))
            (root / "meta.json").write_text(json.dumps(dict(kind="lab", quick=False)))
            with self.assertRaisesRegex(ValueError, "conditions"):
                render.render(root, root / "report")
        finally:
            shutil.rmtree(root)

    def test_renderer_joins_runs_that_measure_different_cases(self):
        root = Path(tempfile.mkdtemp(prefix="fl-bench-"))
        (root / "report" / "docs" / "dev" / "performance").mkdir(parents=True)
        try:
            for chunk, (fs, profile) in {"one": ("ext4", "lan"), "two": ("ext4", "home"), "three": ("xfs", "lan")}.items():
                (root / chunk).mkdir()
                record = dict(kind="lab", scenario="s1", profile=profile, filesystem=fs, tool="fetchloom",
                              quick=False, count=1, file_size=4, status="passed", wall_seconds=1)
                (root / chunk / "runs.jsonl").write_text(json.dumps(record))
                case = dict(filesystem=fs, profile=profile, id="s1")
                (root / chunk / "meta.json").write_text(json.dumps(dict(kind="lab", quick=False, cases=[case])))
            render.render(root, root / "report")
            for name in ("s1-lan-ext4", "s1-home-ext4", "s1-lan-xfs"):
                self.assertTrue((root / "report" / "docs" / "assets" / "bench" / f"{name}.svg").exists())
            page = (root / "report" / "docs" / "dev" / "performance" / "benchmarks.md").read_text()
            self.assertEqual(page.count("- seed:"), 1)
            self.assertEqual(page.count("- recorded"), 3)
            self.assertIn("xfs/lan/s1", page)
            twice = dict(kind="lab", quick=False, cases=[dict(filesystem="ext4", profile="home", id="s1"),
                                                         dict(filesystem="ext4", profile="lan", id="s1")])
            (root / "two" / "meta.json").write_text(json.dumps(twice))
            with self.assertRaisesRegex(ValueError, "twice"):
                render.render(root, root / "report")
        finally:
            shutil.rmtree(root)

    def test_renderer_keeps_text_and_marks_failures(self):
        root = Path(tempfile.mkdtemp(prefix="fl-bench-"))
        (root / "report" / "docs" / "dev" / "performance").mkdir(parents=True)
        try:
            record = dict(kind="lab", scenario="s1", profile="lan", filesystem="ext4",
                          tool="fetchloom", quick=True, count=1, file_size=4,
                          status="passed", wall_seconds=2)
            failed = dict(record, tool="curl", status="failed", wall_seconds=.001)
            (root / "runs.jsonl").write_text(json.dumps(record) + "\n" + json.dumps(failed))
            (root / "meta.json").write_text(json.dumps(dict(kind="lab", quick=True)))
            render.render(root, root / "report")
            for dark in ("", "-dark"):
                path = root / "report" / "docs" / "assets" / "bench" / f"s1-lan-ext4{dark}.svg"
                texts = ET.parse(path).findall(".//{http://www.w3.org/2000/svg}text")
                self.assertEqual(texts[0].text, "one large file")
                self.assertIn("failed", [item.text for item in texts])
                self.assertIn("2.00 s", [item.text for item in texts])
            page = (root / "report" / "docs" / "dev" / "performance" / "benchmarks.md").read_text()
            self.assertIn("smoke-test", page)
            self.assertIn("prefers-color-scheme: dark", page)
        finally:
            shutil.rmtree(root)


class WholeRunTests(Quiet):
    def write_live(self, root, chunk, service="huggingface", ref="dataset-one", size=4, quick=False):
        folder = root / chunk
        folder.mkdir()
        record = dict(kind="live", service=service, tool="fetchloom", round=1, warmup=False,
                      quick=quick, count=1, file_size=size, status="passed", wall_seconds=1)
        dataset = dict(service=service, ref=ref, bytes=size, select=[], expected_sha256={"file": "digest"})
        (folder / "runs.jsonl").write_text(json.dumps(record) + "\n")
        (folder / "meta.json").write_text(json.dumps(dict(kind="live", quick=quick, datasets=[dataset])))
        return folder

    def test_live_dataset_changes_cannot_be_pooled(self):
        for changes in (dict(size=8), dict(quick=True), dict(ref="dataset-two"), dict()):
            with self.subTest(changes=changes), tempfile.TemporaryDirectory() as folder:
                root = Path(folder)
                self.write_live(root, "one")
                self.write_live(root, "two", **changes)
                report = root / "report"
                (report / "docs" / "dev" / "performance").mkdir(parents=True)
                cards = report / "docs" / "assets" / "bench"
                cards.mkdir(parents=True)
                sentinel = cards / "kept.svg"
                sentinel.write_text("previous output")
                with self.assertRaisesRegex(ValueError, "live"):
                    render.render(root, report)
                self.assertEqual(sentinel.read_text(), "previous output")

    def test_distinct_live_services_can_share_a_report(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            self.write_live(root, "one", service="zenodo")
            self.write_live(root, "two", service="kaggle")
            report = root / "report"
            (report / "docs" / "dev" / "performance").mkdir(parents=True)
            render.render(root, report)
            self.assertTrue((report / "docs" / "assets" / "bench" / "live-zenodo.svg").is_file())
            self.assertTrue((report / "docs" / "assets" / "bench" / "live-kaggle.svg").is_file())

    def test_missing_metadata_cannot_be_rendered_as_a_full_run(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            folder = self.write_live(root, "one", quick=True)
            (folder / "meta.json").unlink()
            report = root / "report"
            (report / "docs" / "dev" / "performance").mkdir(parents=True)
            with self.assertRaisesRegex(ValueError, "metadata"):
                render.render(root, report)
            self.assertFalse((report / "docs" / "assets").exists())

    def test_live_rows_must_match_their_own_dataset_metadata(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            folder = self.write_live(root, "one")
            path = folder / "runs.jsonl"
            row = json.loads(path.read_text())
            row["count"] = 2
            path.write_text(json.dumps(row))
            report = root / "report"
            (report / "docs" / "dev" / "performance").mkdir(parents=True)
            with self.assertRaisesRegex(ValueError, "conditions"):
                render.render(root, report)


def shape(delay, loss, rate, queue=None, limit=None):
    """a network profile as meta.json records it."""
    return dict(delay_ms=delay, loss_percent=loss, rate_mbit=rate, queue_ms=queue, limit_packets=limit)


def lab_row(**changes):
    return dict(dict(kind="lab", scenario="s1", profile="lan", filesystem="ext4", tool="fetchloom", quick=True,
                     count=1, file_size=4, status="passed", wall_seconds=1, round=1), **changes)


def lab_meta(rows, rounds=None, **changes):
    """a full lab run's meta.json for these rows, each case planned for `rounds` measured
    rounds, by default as many as its rows ran."""
    ran = {}
    for row in rows:
        key = (row["filesystem"], row["profile"], row["scenario"])
        ran[key] = max(ran.get(key, 0), row["round"])
    cases = [dict(filesystem=fs, profile=profile, id=scenario, rounds=rounds or most) for (fs, profile, scenario), most in ran.items()]
    return dict(dict(kind="lab", quick=False, cases=cases), **changes)


def headline_rows(rounds=10, scenario="s1", profile="home", control=(1,), **walls):
    """ten full rounds of a case: fetchloom at 1 s, its control arm at the given walls in turn, and each
    other tool at its own wall."""
    rows = []
    for number in range(1, rounds + 1):
        rows.append(lab_row(scenario=scenario, profile=profile, quick=False, round=number))
        if control:
            rows.append(lab_row(scenario=scenario, profile=profile, quick=False, round=number, tool="fetchloom+control",
                                wall_seconds=control[number % len(control)]))
        rows += [lab_row(scenario=scenario, profile=profile, quick=False, round=number, tool=tool, wall_seconds=wall)
                 for tool, wall in walls.items()]
    return rows


class LoadResultsTests(Quiet):
    def whole_run(self, root, rows, meta):
        root.mkdir(parents=True, exist_ok=True)
        (root / "runs.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows))
        if meta is not None:
            (root / "meta.json").write_text(json.dumps(meta))

    def test_results_that_cannot_be_read_as_one_run_are_refused(self):
        live = dict(kind="live", quick=True, datasets=[dict(service="zenodo", bytes=3, expected_sha256={"a": "1"})])
        live_row = dict(kind="live", service="zenodo", tool="fetchloom", round=1, quick=True, count=1, file_size=3,
                        status="passed", files={"a": "1"})
        cases = [
            ("no runs", None, None, "no runs.jsonl found"),
            ("a list for metadata", [lab_row()], [], "invalid run metadata"),
            ("another kind", [lab_row()], dict(kind="native", quick=True), "invalid run metadata"),
            ("quick unsaid", [lab_row()], dict(kind="lab"), "invalid run metadata"),
            ("a service twice", [live_row], dict(live, datasets=live["datasets"] * 2), "live metadata repeats a service"),
            ("a full row in a smoke run", [lab_row(quick=False)], dict(kind="lab", quick=True), "mixed benchmark conditions in"),
            ("no tool", [{k: v for k, v in lab_row().items() if k != "tool"}], dict(kind="lab", quick=True), "a measured row has no tool"),
            ("a round twice", [lab_row(), lab_row()], dict(kind="lab", quick=True), "duplicate measured row"),
            ("a case not planned", [lab_row(), lab_row(scenario="s3")], lab_meta([lab_row()], quick=True),
             "a row of a case its run never listed"),
            ("no reference", [dict(live_row, service="kaggle")], live, "live metadata has no reference dataset for kaggle"),
            ("other bytes", [dict(live_row, files={"a": "2"})], live, "live checked bytes do not match metadata for zenodo"),
        ]
        for case, rows, meta, said in cases:
            with self.subTest(case), tempfile.TemporaryDirectory() as folder:
                if rows is not None:
                    self.whole_run(Path(folder), rows, meta)
                with self.assertRaisesRegex(ValueError, said):
                    render.load_results(Path(folder))

    def test_skips_and_comparisons_of_a_live_run_are_kept_apart_from_its_timings(self):
        meta = dict(kind="live", quick=True, datasets=[dict(service="zenodo", bytes=3, expected_sha256={"a": "1"})])
        rows = [dict(kind="live", service="zenodo", tool="fetchloom", round=1, quick=True, count=1, file_size=3,
                     status="passed", wall_seconds=1, files={"a": "1"}),
                dict(kind="live", service="figshare", quick=True, status="skipped", reason="the service did not answer"),
                dict(kind="comparison", service="zenodo", round=1, comparison=dict(status="identical"))]
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            self.whole_run(root / "live", rows, meta)
            loaded, metas = render.load_results(root)
            self.assertEqual((loaded, metas), (rows, [meta]))
            (root / "report/docs/dev/performance").mkdir(parents=True)
            render.render(root, root / "report")
            page = (root / "report/docs/dev/performance/benchmarks.md").read_text()
        self.assertIn("- figshare skipped: the service did not answer", page)
        self.assertIn('- zenodo round 1: `identical`; differences: `{"status": "identical"}`', page)


class PageTests(Quiet):
    def test_a_live_service_sets_its_own_tool_against_fetchloom_round_by_round(self):
        expected = {"a": "1"}
        datasets = [dict(service=service, bytes=3, expected_sha256=expected) for service in ("figshare", "zenodo")]

        def live_row(service, tool, number, wall, status="passed"):
            return dict(kind="live", service=service, tool=tool, round=number, quick=False, count=1, file_size=3,
                        status=status, wall_seconds=wall, files=expected)

        rows = []
        for number in range(1, 11):
            # a slow minute of the service slows both tools of its round alike
            slow = 3 if number == 4 else 1
            rows += [live_row("zenodo", "fetchloom", number, slow), live_row("zenodo", "zenodo_get", number, 2 * slow),
                     live_row("figshare", "fetchloom", number, 1),
                     live_row("figshare", "datahugger", number, 2, "failed" if number == 7 else "passed")]
        page = self.render(rows, dict(kind="live", quick=False, datasets=datasets))
        self.assertIn("## Live services, over the internet\n", page)
        self.assertIn("Absolute times depend on the connection, so only the paired ratios are compared.\n", page)
        self.assertIn("in alternating order (ABBA)", page)
        self.assertIn("Vs fetchloom carries a 95% interval.", page)
        self.assertIn("\nDataverse's full dataset isn't in the real run: it holds a tabular file that Dataverse ingested, which "
                      "fetchloom takes as the original TSV and datahugger as the ingested TAB, so no pair of runs could pass the shared "
                      "check. The figshare article isn't in it either: the live budget of 1.3 hours has room for four services at 20 "
                      "minutes each, and it would be a fifth.\n", page)
        self.assertNotIn("without ratios", page)
        self.assertIn("| tool | median | range | vs fetchloom | paired rounds | CPU | largest process | disk use | requests | failed |", page)
        self.assertIn("| zenodo_get | 2.00 s | 2.00 s to 6.00 s | 2.00 (2.00 to 2.00) | 10 |", page)
        self.assertIn("| fetchloom | 1.00 s | 1.00 s to 3.00 s |  |  |", page)
        self.assertIn("| datahugger | 2.00 s | 2.00 s to 2.00 s | failed 1 of 10 | 9 |", page)

    def render(self, rows, meta):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        root = Path(folder.name)
        (root / "runs.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows))
        (root / "meta.json").write_text(json.dumps(meta))
        (root / "report/docs/dev/performance").mkdir(parents=True)
        render.render(root, root / "report")
        page = root / "report/docs/dev/performance/benchmarks.md"
        self.assertEqual(self.printed.getvalue(), f"wrote {page} and {root / 'report/docs/assets/bench'}\n")
        return page.read_text()

    def test_the_conditions_name_the_measured_conditions_the_binary_and_each_network(self):
        meta = dict(kind="lab", quick=False, cpu_affinity=[2, 3], nginx_cpu_affinity={"41": [4], "42": [4]},
                    fetchloom_binary=dict(sha256="a" * 64), filesystems={"ext4": "ext4 rw"},
                    network_profiles=dict(lan=shape(0, 0, None), poor=shape(300, 3, 10, 1000, 959)),
                    disks=dict(root=dict(solid_state=True), ext4=dict(solid_state=True, image_on_root_disk=True),
                               xfs=dict(solid_state=True, image_on_root_disk=True)))
        page = self.render([lab_row(quick=False), lab_row(quick=False, round=0, warmup=True, status="failed")], meta)
        self.assertIn("- disk: a local solid-state disk; ext4 and xfs on loop images there", page)
        self.assertIn("- measured commands pinned to 2 CPU threads; the lab's server had 1 CPU thread\n", page)
        self.assertIn(f"- supplied executable SHA-256: `{'a' * 64}`", page)
        self.assertIn('- recorded `unknown`: lab run on `{"ext4": "ext4 rw"}`', page)
        self.assertIn("| poor | poor connection | 300 ms | 3% | 10 Mbit/s | 1 s, 959 packets |\n"
                      "| lan | local network | 0 ms | 0% | unlimited | none |", page)
        self.assertIn("1 warmup commands failed; their records remain in runs.jsonl.", page)

    def test_a_run_that_was_not_pinned_says_nothing_of_the_machines_threads(self):
        # a live run without --cpus has every cpu, so its count would name the machine
        for meta in (dict(kind="live", quick=False, cpu_affinity=list(range(16)), nginx_cpu_affinity={"1": list(range(16))}),
                     dict(kind="lab", quick=False, pinned=False, cpu_affinity=list(range(16)), nginx_cpu_affinity={"1": list(range(16))})):
            with self.subTest(meta["kind"]):
                self.printed.seek(0)
                self.printed.truncate()
                page = self.render([lab_row(quick=False)] if meta["kind"] == "lab" else [], meta)
                self.assertNotIn("CPU thread", page)
                self.assertNotIn("16", page.split("## Conditions", 1)[1].split("##", 1)[0])

    def test_versions_name_each_tool_and_its_version_alone_and_leave_out_what_was_kept_private(self):
        curl = "curl 8.18.0 (x86_64-redhat-linux-gnu) libcurl/8.18.0 OpenSSL/3.5.8 zlib/1.3.1.zlib-ng"
        page = self.render([lab_row(quick=False)], dict(kind="lab", quick=False, tool_versions={
            "curl": curl, "curl+sync": curl, "aws": "aws-cli/2.43.3 Python/3.14.10 Linux/<kernel> exe/x86_64.fedora.44",
            "pooch": "v1.8.2", "rsync": "rsync version 3.5.0-g41cb6b71 protocol version 32", "dvc": "3.63.0",
            "fetchloom+control": "fetchloom 0.2.0", "odd": "unknown"}))
        # an arm shows only when its version differs from its tool's
        self.assertIn("- versions: curl `8.18.0`; aws `2.43.3`; pooch `1.8.2`; rsync `3.5.0-g41cb6b71`; dvc `3.63.0`; "
                      "fetchloom+control `0.2.0`; odd `unknown`\n", page)
        self.assertNotIn("<kernel>", page)
        self.assertNotIn("OpenSSL", page)
        self.assertNotIn("smoke-test", page)

    def test_the_page_is_titled_and_ends_by_pointing_at_performance_and_method(self):
        page = self.render([lab_row(quick=False)], dict(kind="lab", quick=False))
        lines = page.splitlines()
        self.assertEqual(lines[0], "# Benchmarks")
        headings = [line for line in lines if line.startswith("#")]
        self.assertEqual(headings[-1], "## Where next")
        self.assertIn("[Performance](README.md)", lines[-1])
        self.assertIn("[Method](method.md)", lines[-1])
        self.assertNotIn("benchmark-design", page)

    def test_home_and_poor_links_lead_and_each_link_is_said_in_plain_words(self):
        shaping = dict(lan=shape(0, 0, None), home=shape(20, 0, 100, 500, 4250), poor=shape(300, 3, 10, 1000, 959))
        rows = [lab_row(profile=profile, quick=False) for profile in ("lan", "poor", "home")]
        rows += [lab_row(profile=profile, quick=False, tool="curl", wall_seconds=2) for profile in ("lan", "home")]
        page = self.render(rows, dict(kind="lab", quick=False, network_profiles=shaping))
        self.assertEqual([line for line in page.splitlines() if line.startswith("## s1")],
                         ["## s1: One large file, home broadband (ext4)", "## s1: One large file, poor connection (ext4)",
                          "## s1: One large file, local network (ext4)"])
        self.assertIn("Home broadband, about 100 Mbit and 20 ms: 1 file of 4 B, downloaded and checked", page)
        self.assertIn("\nPoor connection, about 10 Mbit, 300 ms and 3% loss: 1 file", page)
        self.assertIn("\nLocal network, no added delay or limit: 1 file", page)
        self.assertIn("| profile | stands for | round trip | loss each way | server rate | queue at the server |\n"
                      "|---|---|---:|---:|---:|---:|\n| home | home broadband | 20 ms | 0% | 100 Mbit/s | 0.5 s, 4,250 packets |\n"
                      "| poor | poor connection | 300 ms | 3% | 10 Mbit/s | 1 s, 959 packets |", page)
        cards = Path(self.printed.getvalue().split(" and ")[1].strip())
        svg = "{http://www.w3.org/2000/svg}"
        texts = [element.text for element in ET.parse(cards / "s1-home-ext4.svg").iter(svg + "text")]
        self.assertEqual(texts[1], "1 file of 4 B, home broadband, about 100 Mbit and 20 ms, ext4")

    def test_the_reading_section_follows_the_conditions_and_says_each_shared_note_once(self):
        shaping = dict(lan=shape(0, 0, None), home=shape(20, 0, 100, 500, 4250))
        warm = dict(clock="call inside a warm interpreter", import_seconds=.1, process=dict(wall_seconds=2))
        rows = []
        for scenario, profile in (("s1", "home"), ("s7", "home"), ("s3", "lan")):
            rows += [lab_row(scenario=scenario, profile=profile, requests=1, peak_in_flight={"lab.flb": 1},
                             in_flight_floor_ms=2 if profile == "lan" else 0, body_bytes_ratio=1.0),
                     lab_row(scenario=scenario, profile=profile, tool="pooch", wall_seconds=2, requests=1, **warm),
                     lab_row(scenario=scenario, profile=profile, tool="curl", wall_seconds=3, requests=1)]
        page = self.render(rows, dict(kind="lab", quick=True, network_profiles=shaping))
        reading = page.index("\n## How to read the tables\n")
        self.assertLess(page.index("| home | home broadband |"), reading)
        self.assertLess(reading, page.index("\n## s1: "))
        self.assertNotIn("a command-line tool's clock", page)
        for shared in ("What each tool flushes to disk", "Most at once is an estimate", "On a link with no round trip to wait for",
                       "as a notebook makes them", "Bytes served / dataset counts", "The `hero-*` cards repeat the headline "
                       "verdicts that aren't inconclusive. The [speed page](../../user/speed.md) uses them."):
            self.assertEqual(page.count(shared), 1, shared)
        # each case keeps only its own figures
        self.assertEqual(page.count("Importing pooch took 100 ms more, and its whole process took 2.00 s."), 3)
        self.assertEqual(page.count("On this link the in-flight estimate has a floor of 2 ms."), 1)

    def test_a_hero_comes_only_from_a_headline_case_with_a_verdict(self):
        # fetchloom failed a run of the headline case; s3 on lan is clear, but describes and claims nothing
        rows = headline_rows(curl=2) + headline_rows(scenario="s3", profile="lan", curl=2)
        rows[0] = dict(rows[0], status="failed")
        self.render(rows, lab_meta(rows, comparators={"ext4/home/s1": "curl"}))
        cards = Path(self.printed.getvalue().split(" and ")[1].strip())
        self.assertEqual(sorted(card.name for card in cards.glob("hero-*")), [])

    def test_a_run_cut_short_of_its_planned_rounds_publishes_no_verdict(self):
        # every arm stopped after 10 of the 20 planned rounds, so each still pairs with fetchloom
        rows = headline_rows(curl=2)
        page = self.render(rows, lab_meta(rows, rounds=20, comparators={"ext4/home/s1": "curl"}))
        self.assertIn("| curl | 2.00 s | 2.00 s to 2.00 s | 2.00 (2.00 to 2.00) | withheld |", page)
        # a withheld case still names its frozen comparator, whose row carries the family's level
        self.assertIn("\nNo verdict: fetchloom ran 10 of the 20 planned rounds. curl was the frozen comparator.\n", page)
        cards = Path(self.printed.getvalue().split(" and ")[1].strip())
        self.assertEqual(sorted(card.name for card in cards.glob("hero-*")), [])

    def test_runs_that_differ_show_their_range_and_one_case_keeps_one_size(self):
        self.render([lab_row(), lab_row(round=2, wall_seconds=2)], dict(kind="lab", quick=True))
        cards = Path(self.printed.getvalue().split(" and ")[1].strip())
        lines = ET.parse(cards / "s1-lan-ext4.svg").findall(".//{http://www.w3.org/2000/svg}line")
        self.assertEqual(len(lines), 1)
        self.printed.truncate(0)
        self.printed.seek(0)
        with self.assertRaisesRegex(ValueError, r"mixed benchmark conditions for \('s1', 'lan', 'ext4'\)"):
            self.render([lab_row(), lab_row(round=2, count=2)], dict(kind="lab", quick=True))

    def test_cards_bars_and_ranges_have_square_ends(self):
        rows = headline_rows(curl=3)
        rows[0] = dict(rows[0], wall_seconds=2)
        self.render(rows, lab_meta(rows, comparators={"ext4/home/s1": "curl"}))
        cards = Path(self.printed.getvalue().split(" and ")[1].strip())
        drawn = sorted(card.name for card in cards.glob("*.svg"))
        self.assertEqual(drawn, ["hero-s1-home-ext4-dark.svg", "hero-s1-home-ext4.svg", "s1-home-ext4-dark.svg", "s1-home-ext4.svg"])
        for name in drawn:
            for element in ET.parse(cards / name).iter():
                self.assertFalse({"rx", "ry"} & set(element.attrib), (name, element.attrib))
                self.assertNotEqual(element.get("stroke-linecap"), "round", (name, element.attrib))

    def test_cards_take_the_colors_of_the_site(self):
        """a card's paper is the site's surface and fetchloom's bar its accent, in light and dark."""
        css = (Path(__file__).resolve().parents[1] / "docs-site/theme/assets/stylesheets/fetchloom.css").read_text()
        self.render([lab_row(), lab_row(tool="curl", wall_seconds=3)], dict(kind="lab", quick=True))
        cards = Path(self.printed.getvalue().split(" and ")[1].strip())
        for name, scheme in (("s1-lan-ext4.svg", "default"), ("s1-lan-ext4-dark.svg", "slate")):
            block = css.split(f'[data-md-color-scheme="{scheme}"] {{', 1)[1].split("}", 1)[0]
            site = dict(re.findall(r"--fl-([a-z]+): (#[0-9a-f]{6})", block))
            fills = [element.get("fill") for element in ET.parse(cards / name).iter() if element.tag.endswith("rect")]
            self.assertEqual(fills[0], site["surface"], name)
            self.assertIn(site["accent"], fills, name)
            self.assertNotIn(site["muted"], fills, name)

    def test_cards_set_every_word_in_the_site_serif_as_written(self):
        """one face rides in each card, source serif 4, and a hero card names its scenario as written,
        never in capitals."""
        self.render(headline_rows(curl=3), lab_meta(headline_rows(curl=3), comparators={"ext4/home/s1": "curl"}))
        cards = Path(self.printed.getvalue().split(" and ")[1].strip())
        svg = "{http://www.w3.org/2000/svg}"
        hero = ET.parse(cards / "hero-s1-home-ext4.svg")
        self.assertEqual({element.get("font-family") for element in hero.iter(svg + "text")}, {render.SERIF})
        self.assertEqual(hero.find(svg + "style").text.count("@font-face"), 1)
        # the seconds come first, then the ratio
        self.assertEqual([element.text for element in hero.iter(svg + "text")][:2],
                         ["one large file, home broadband: 1.00 s against 3.00 s for curl", "3\u00d7 faster"])

    def test_each_tool_shows_its_connections_and_the_most_requests_it_had_in_flight(self):
        rows = [lab_row(connections=2, peak_in_flight={"lab.flb": 4}, over_budget=False),
                lab_row(tool="curl", wall_seconds=2, connections=1, peak_in_flight={"lab.flb": 6, "store.flb": 1}, over_budget=True)]
        page = self.render(rows, dict(kind="lab", quick=True, budget=4))
        self.assertIn("| connections | most at once | failed |", page)
        self.assertIn("| n/a | 2 | 4 | 0/1 |", page)
        self.assertIn("| n/a | 1 | 6, over the budget in 1 of 1 runs | 0/1 |", page)
        self.assertIn("- politeness budget: at most 4 requests in flight to one host, for every tool", page)

    def test_each_tool_shows_its_whole_trees_memory_beside_its_largest_process_and_what_it_wrote(self):
        rows = [lab_row(user_seconds=.5, sys_seconds=.25, memory_bytes=300 << 20, maxrss_bytes=120 << 20, written_bytes=64 << 20,
                        disk_bytes=32 << 20)]
        page = self.render(rows, dict(kind="lab", quick=True))
        self.assertIn("| CPU | peak memory | largest process | written | disk use | requests |", page)
        self.assertIn("| 750 ms | 300 MiB | 120 MiB | 64 MiB | 32 MiB |", page)
        self.assertIn("Peak memory is the most anonymous memory those processes held at once, read from the cgroup every 20 ms", page)

    def test_the_most_at_once_is_called_an_estimate_once_and_a_case_on_lan_gives_its_floor(self):
        rows = [lab_row(peak_in_flight={"lab.flb": 3}, in_flight_floor_ms=2, requests=3),
                lab_row(tool="curl", peak_in_flight={"lab.flb": 4}, requests=4),
                lab_row(profile="home", peak_in_flight={"lab.flb": 4}, in_flight_floor_ms=0, requests=4),
                # a check that asked the server nothing has no requests in flight to estimate
                lab_row(scenario="s13", profile="local", peak_in_flight={}, in_flight_floor_ms=2, requests=0)]
        page = self.render(rows, dict(kind="lab", quick=True, budget=4))
        cases = {part.splitlines()[0]: part for part in page.split("\n## ")[1:]}
        reading = cases["How to read the tables"]
        self.assertIn("\n- Most at once is an estimate on every link. The lab's nginx can't see a request still outstanding at the "
                      "client, before it arrives or once its answer has left. So each request counts from its arrival until nginx "
                      "logged it, and for at least the link's round trip", reading)
        self.assertIn("\n- On a link with no round trip to wait for, a request counts only while nginx served it, less a floor for its "
                      "log's millisecond clock. A request answered within the floor isn't counted, so a tool over the budget by such "
                      "short requests can go unflagged.", reading)
        self.assertEqual(page.count("an estimate"), 1)
        lan = next(part for heading, part in cases.items() if heading.startswith("s1: ") and render.LINKS["lan"] in heading)
        home = next(part for heading, part in cases.items() if heading.startswith("s1: ") and render.LINKS["home"] in heading)
        check = next(part for heading, part in cases.items() if heading.startswith("s13: "))
        for part in (lan, home, check):
            self.assertIn("| connections | most at once | failed |", part)
        self.assertIn("\nOn this link the in-flight estimate has a floor of 2 ms.\n", lan)
        self.assertNotIn("floor", home)
        self.assertNotIn("floor", check)

    def test_a_library_timed_inside_a_warm_interpreter_says_so_with_its_import_beside(self):
        rows = [lab_row(), lab_row(tool="pooch", wall_seconds=2, clock="call inside a warm interpreter", import_seconds=.42,
                                   process=dict(wall_seconds=3.1, user_seconds=1, sys_seconds=0))]
        page = self.render(rows, dict(kind="lab", quick=True))
        self.assertIn("\nImporting pooch took 420 ms more, and its whole process took 3.10 s.\n", page)
        self.assertNotIn("Importing fetchloom", page)
        # how it's timed is said once, in the reading section
        self.assertEqual(page.count("as a notebook makes them"), 1)
        self.assertIn("\n- pooch is a library, so it's timed around its calls inside an interpreter that has already imported it", page)

    def test_a_dropped_link_is_set_against_the_same_tools_unbroken_run(self):
        drop = dict(dropped_at=10.0, restored_at=20.0)
        rows = [lab_row(profile="home", wall_seconds=22), lab_row(profile="home", tool="curl", wall_seconds=24),
                lab_row(scenario="s10", profile="home", wall_seconds=33, body_bytes_ratio=1.0, link_drop=dict(drop, resumed_at=20.25)),
                lab_row(scenario="s10", profile="home", tool="curl", wall_seconds=41, body_bytes_ratio=1.02,
                        link_drop=dict(drop, resumed_at=None))]
        page = self.render(rows, dict(kind="lab", quick=True))
        self.assertIn("| tool | with the drop | unbroken (s1) | added | idle after the link came back | bytes served / dataset |", page)
        self.assertIn("| fetchloom | 33.00 s | 22.00 s | +11.00 s | 250 ms | 1.000x |", page)
        self.assertIn("| curl | 41.00 s | 24.00 s | +17.00 s | n/a | 1.020x |", page)

    def test_a_dropped_link_without_the_same_file_unbroken_has_nothing_to_set_against(self):
        rows = [lab_row(profile="home", file_size=2), lab_row(scenario="s10", profile="home", wall_seconds=33, body_bytes_ratio=1.0)]
        page = self.render(rows, dict(kind="lab", quick=True))
        self.assertIn("| fetchloom | 33.00 s | n/a | n/a | n/a | 1.000x |", page)

    def test_a_verdict_gives_the_seconds_before_the_ratio(self):
        rows = headline_rows(curl=2, aria2c=1.5, **{"fetchloom+lean": 1.1})
        page = self.render(rows, lab_meta(rows, comparators={"ext4/home/s1": "curl"}))
        self.assertIn("| tool | median | range | vs fetchloom | verdict | CPU | peak memory | largest process | written | disk use "
                      "| requests | connections | most at once | failed |", page)
        self.assertIn("downloaded and checked, median of 10 runs.", page)
        self.assertIn("| curl | 2.00 s | 2.00 s to 2.00 s | 2.00 (2.00 to 2.00) | fetchloom faster |", page)
        # faster in these runs, but not the comparator frozen before them, so it only describes
        self.assertIn("| aria2c | 1.50 s | 1.50 s to 1.50 s | 1.50 (1.50 to 1.50) | described only |", page)
        self.assertIn("| fetchloom again | 1.00 s | 1.00 s to 1.00 s | 1.00 (1.00 to 1.00) | fetchloom again |", page)
        self.assertIn("| fetchloom+lean | 1.10 s | 1.10 s to 1.10 s | 1.10 (1.10 to 1.10) | fetchloom variant |", page)
        self.assertNotIn("| fetchloom+control |", page)
        # against the comparator frozen before the runs, though aria2c was faster in them
        self.assertIn("\nVerdict (headline, 99.444% interval): fetchloom 1.00 s against 2.00 s for curl, the comparator frozen "
                      "before these runs; curl's time over fetchloom's is 2.00, interval 2.00 to 2.00: fetchloom faster.\n", page)
        self.assertIn("\nThe control arm, fetchloom again, came to 1.00, 95% interval 1.00 to 1.00.\n", page)

    def test_each_row_shows_the_level_its_own_interval_was_computed_at(self):
        # fetchloom, its control and the frozen comparator run 10 rounds; a descriptive arm runs 5
        rows = headline_rows(curl=2) + [row for row in headline_rows(control=(), aria2c=1.5) if row["tool"] == "aria2c" and row["round"] <= 5]
        page = self.render(rows, lab_meta(rows, rounds=10, comparators={"ext4/home/s1": "curl"}))
        self.assertIn("median of 5 or 10 runs.", page)
        self.assertIn("| curl | 2.00 s | 2.00 s to 2.00 s | 2.00 (2.00 to 2.00) | fetchloom faster |", page)
        self.assertIn("| aria2c | 1.50 s | 1.50 s to 1.50 s | 1.50 (1.50 to 1.50) | described only |", page)
        self.assertIn("| fetchloom again | 1.00 s | 1.00 s to 1.00 s | 1.00 (1.00 to 1.00) | fetchloom again |", page)
        self.assertIn("\nVerdict (headline, 99.444% interval): fetchloom 1.00 s against 2.00 s for curl", page)
        # the cells carry no level; the reading section says which interval each kind of row carries
        self.assertNotIn(" at 99.444%", page)
        self.assertNotIn(") spread", page)
        self.assertIn("\n- A frozen comparator's row carries a 99.444% interval. The 9 comparisons split a 5% error by Bonferroni", page)
        self.assertIn("\n- The fetchloom again row carries a 95% interval, from its 10 pairs.\n", page)
        self.assertIn("\n- Every other row is described only. It rests on 5 rounds, which no 95% interval fits, so it carries a paired "
                      "percentile bootstrap spread of its ratios, 20,000 resamples from seed 1729. The spread shows the rounds' "
                      "scatter and claims no coverage.\n", page)
        judged = VerdictTests.judged(self, rows, comparator="curl")
        levels = {tool: (comparison["level"], comparison["unmet"]) for tool, comparison in judged["comparisons"].items()}
        # only the frozen comparison takes the family's level and its 10 pairs; the rest describe at 95% on their 5
        self.assertEqual(levels, {"curl": (render.FAMILY, None), "aria2c": (.95, None), "fetchloom+control": (.95, None)})

    def test_s5_says_where_each_tool_takes_its_files_from_and_how_fetchloom_placed_them(self):
        rows = headline_rows(scenario="s5", profile="lan", cp=1.5, datalad=1.3)
        rows = [dict(row, placement={"hardlink": 1000}) if row["tool"] == "fetchloom" and row["round"] < 10
                else dict(row, placement={"copy": 1000}) if row["tool"] == "fetchloom" else row for row in rows]
        page = self.render(rows, lab_meta(rows, comparators={"ext4/lan/s5": "cp"}))
        self.assertIn("\nThese reuse local files: "
                      "fetchloom from its cache; datalad from a clone of the first project; cp by copying the first project's files, a "
                      "workflow baseline whose source is seeded from the fixture, not checked, and which it does not hash again. "
                      "On ext4 cp copies independent bytes while fetchloom may hardlink, so disk use and a later write differ by "
                      "design. On xfs, where reflinks work, both may clone. fetchloom's state file records its placement: "
                      "1,000 by hardlink in 9 of 10 runs; 1,000 by copy in 1 of 10 runs.\n", page)
        self.assertNotIn("already checked", page)
        self.assertEqual(render.placed_by([]), "")
        self.assertIn("| cp | 1.50 s | 1.50 s to 1.50 s | 1.50 (1.50 to 1.50) | fetchloom faster |", page)
        self.assertEqual(render.pick([dict(row, round=1, warmup=False) for row in headline_rows(
            rounds=1, scenario="s5", profile="lan", cp=.8, datalad=.9)]), {"ext4/lan/s5": ["cp"]})

    def test_archived_metadata_cannot_make_a_flush_control_a_rival_and_a_pooch_card_shows_its_clock(self):
        self.assertEqual(render.frozen([dict(comparators={"ext4/home/s2r": ["curl+sync", "curl"], "ext4/home/s1": "curl+sync"})]),
                         {"ext4/home/s2r": ["curl"]})
        self.assertEqual(render.family(render.frozen([dict(comparators={"ext4/home/s2r": ["curl+sync", "curl"]})])), render.FAMILY)
        rows = [dict(row, clock="call inside a warm interpreter") if row["tool"] == "pooch" else row
                for row in headline_rows(pooch=3)]
        page = self.render(rows, lab_meta(rows, comparators={"ext4/home/s1": "pooch"}))
        cards = Path(self.printed.getvalue().split(" and ")[1].strip())
        texts = [element.text for element in ET.parse(cards / "hero-s1-home-ext4.svg").iter("{http://www.w3.org/2000/svg}text")]
        self.assertEqual(texts[2], "pooch flushes nothing; its time is its calls in a warm interpreter, import left out")
        self.assertIn("Verdict (headline, 99.444% interval)", page)

    def test_headline_arms_of_15_rounds_say_so_and_one_wrong_round_of_fifteen_does_not_stop_a_verdict(self):
        rows = headline_rows(rounds=15, curl=2)
        page = self.render(rows, lab_meta(rows, rounds=15, headline_rounds=15, comparators={"ext4/home/s1": "curl"}))
        self.assertIn("run 10 rounds more, so each verdict rests on 15 pairs. The pilot's projection decided that number once, before "
                      "any main-run result, and no round is added after one.", page)
        self.assertIn("With 15 pairs it runs from the 2nd smallest ratio to the 2nd largest, so a verdict tolerates 1 round on the "
                      "wrong side.\n- The fetchloom again row carries a 95% interval, from its 15 pairs.", page)
        ten = "\n".join(render.how_to_read({}))
        self.assertIn("run 5 rounds more, so each verdict rests on 10 pairs", ten)
        self.assertIn("runs from the smallest of the ratios to the largest, so a verdict needs every round to agree", ten)
        with self.assertRaisesRegex(ValueError, "different headline rounds"):
            render.headline_rounds([dict(headline_rounds=15), dict(headline_rounds=10)])
        # one round of fifteen in the rival's favour leaves the second smallest ratio above 1.05; at ten it would not
        def odd(rounds):
            return headline_rows(rounds=rounds) + [lab_row(scenario="s1", profile="home", quick=False, round=n, tool="curl",
                                                           wall_seconds=.9 if n == 1 else 2) for n in range(1, rounds + 1)]
        won = VerdictTests.judged(self, odd(15), comparator="curl", planned=15)["comparisons"]["curl"]
        self.assertEqual((won["word"], [round(bound, 9) for bound in won["interval"]]), ("fetchloom faster", [2, 2]))
        stopped = VerdictTests.judged(self, odd(10), comparator="curl")["comparisons"]["curl"]
        self.assertEqual((stopped["word"], round(stopped["interval"][0], 9)), ("inconclusive", .9))

    def test_a_no_op_says_what_each_tool_checks(self):
        page = self.render([lab_row(scenario="s6"), lab_row(scenario="s6", tool="pooch", wall_seconds=3)], dict(kind="lab", quick=True))
        self.assertIn("\nEach tool checks something else when nothing changed: fetchloom trusts each file's size and modification time", page)
        self.assertIn("curl asks the server with `-z` and then hashes every file with `sha256sum -c`, and aria2c and pooch hash "
                      "every file again.", page)

    def test_the_page_says_once_what_each_tool_on_it_flushes(self):
        tools = ("fetchloom", "fetchloom+control", "curl", "curl+sync", "aria2c", "pooch", "dvc", "datalad")
        rows = [lab_row(scenario="s3", tool=tool, wall_seconds=n) for n, tool in enumerate(tools, 1)]
        rows += [lab_row(scenario="s6", tool=tool) for tool in tools]
        page = self.render(rows, dict(kind="lab", quick=True))
        said = ("\n- What each tool flushes to disk before it says done: fetchloom flushes each file before it takes its name in the "
                "cache; aria2c flushes each file as it finishes, though it writes the file under its final name from the start; "
                "curl + flush flushes the whole filesystem once curl is done; dvc and datalad flush only their own records; "
                "curl and pooch flush nothing. Flushing costs time, most where many small files are written, and no case here "
                "cuts the power.\n")
        sections = {section.split(":")[0].split("\n")[0]: section for section in page.split("\n## ")[1:]}
        self.assertIn(said, sections["How to read the tables"])
        self.assertEqual(page.count("flushes to disk"), 1)
        self.assertNotIn("flushes", sections["s3"])
        self.assertIn("| curl + flush |", sections["s3"])
        self.assertIn("flushes to disk before it says done: fetchloom flushes each file before it takes its name in the cache; "
                      "rsync + flush flushes each file it writes; dvc flushes only its own "
                      "records; rsync flushes nothing.", render.flushing(["fetchloom", "dvc", "rsync", "rsync+fsync"]))
        self.assertNotIn("power cut", render.flushing(["fetchloom", "curl"]).replace("no case here cuts the power", ""))
        # a page whose cases write nothing has no policy to give
        self.printed.seek(0)
        self.printed.truncate()
        self.assertNotIn("flushes to disk", self.render([lab_row(scenario="s6", tool=tool) for tool in tools], dict(kind="lab", quick=True)))

    def test_a_hero_card_names_the_flush_policy_of_its_rival_and_no_flush_control_is_ever_one(self):
        for rival, said in (("curl", "curl flushes nothing"), ("dvc", "dvc flushes only its own records"),
                            ("aria2c", "aria2c flushes each file as it finishes, though it writes the file under its final name from the start")):
            with self.subTest(rival):
                rows = headline_rows(**{rival: 3})
                self.printed.seek(0)
                self.printed.truncate()
                self.render(rows, lab_meta(rows, comparators={"ext4/home/s1": rival}))
                cards = Path(self.printed.getvalue().split(" and ")[1].strip())
                texts = [element.text for element in ET.parse(cards / "hero-s1-home-ext4.svg").iter("{http://www.w3.org/2000/svg}text")]
                self.assertEqual(texts[2], said)
                self.assertEqual(texts[:2], [f"one large file, home broadband: 1.00 s against 3.00 s for {rival}", "3\u00d7 faster"])
        # the card draws each policy on one line, 696 px wide in a 12 px serif
        self.assertLessEqual(max(len(f"{tool} {text}") for tool, text in render.FLUSHES.items()), 110)
        # a flush control is only ever described: not frozen by a pilot, in any headline case
        rows = [row for scenario in ("s2r", "s7") for row in headline_rows(rounds=1, scenario=scenario, **{"curl+sync": .5, "pooch": 2})]
        self.assertEqual(render.pick(rows), {"ext4/home/s2r": ["pooch"], "ext4/home/s7": ["pooch"]})
        judged = VerdictTests.judged(self, headline_rows(**{"curl+sync": 3, "curl": 2}), comparator="curl")
        self.assertEqual([render.verdict_cell(tool, judged) for tool in ("curl+sync", "curl")], ["described only", "fetchloom faster"])
        self.assertEqual(judged["rival"], "curl")
        self.assertEqual(VerdictTests.judged(self, headline_rows(**{"curl+sync": 3}), scenario="s3", profile="lan", comparator=None)["rival"], None)

    def test_the_next_version_says_how_each_tool_updates_and_what_it_fetched_again(self):
        page = self.render([lab_row(scenario="s12", profile="home", count=1000, file_size=102400, body_bytes_ratio=.1),
                            lab_row(scenario="s12", profile="home", count=1000, file_size=102400, tool="curl", body_bytes_ratio=.1)],
                           dict(kind="lab", quick=True))
        self.assertIn("## s12: The next version, home broadband (ext4)", page)
        self.assertIn("1,000 files of 100 KiB each already in place, brought to the dataset's next version, in which one file in ten changed", page)
        self.assertIn("| tool | bytes served / dataset |\n|---|---:|\n| fetchloom | 0.100x |\n| curl | 0.100x |", page)
        self.assertIn("curl runs `sha256sum -c` over the files it has against the new list, then fetches only the files that are missing or wrong", page)

    def test_the_offline_checks_are_a_table_of_pass_fail_and_n_a_with_the_reason_of_each_failure(self):
        def check(tool, name, status, *reasons):
            return dict(kind="capability", tool=tool, check=name, scenario="s5", profile="lan", filesystem="ext4", quick=False,
                        count=12, file_size=102400, status=status, reasons=list(reasons))

        rows = [check("fetchloom", "warm cache restore", "passed"),
                check("curl", "warm cache restore", "unsupported", "keeps no cache to restore from"),
                check("dvc", "warm cache restore", "failed", "exit 1, not 0"), check("fetchloom", "missing pin", "passed")]
        page = self.render(rows, dict(kind="capability", quick=False))
        self.assertIn("## Offline checks\n\n12 files of 100 KiB each. Each check ran with the network and name lookups shut", page)
        self.assertIn("| tool | warm cache restore | missing pin |\n|---|---|---|\n| fetchloom | pass | pass |\n"
                      "| curl | n/a | n/a |\n| dvc | fail | n/a |\n", page)
        self.assertIn("\n- Warm cache restore, dvc: exit 1, not 0\n", page)
        # a run with no check says nothing of them
        self.assertEqual(render.capabilities([lab_row()]), [])

    def test_a_hard_kill_says_where_it_was_made_and_what_the_bytes_count(self):
        page = self.render([lab_row(scenario="s14", profile="poor", file_size=4 << 20, body_bytes_ratio=1.25)], dict(kind="lab", quick=True))
        self.assertIn("## s14: Resume after a hard kill, poor connection (ext4)", page)
        self.assertIn("a 4 MiB download killed with SIGKILL after about half of it has arrived, then run again to finish", page)
        self.assertIn("| tool | bytes served / dataset |\n|---|---:|\n| fetchloom | 1.250x |", page)
        self.assertIn("Wall time is the second attempt.", page)
        self.assertIn("The first attempt's process group gets SIGKILL, with no grace period, once the client's end of the link has received about half the file", page)
        self.assertIn("The count includes handshakes, headers and retransmissions", page)
        self.assertIn("A round counts only if the first attempt's wait status says SIGKILL and the server log shows file bytes served to it", page)
        self.assertNotIn("kill grace period", page)

    def test_a_hard_kill_says_what_aria2c_found_after_each_kill(self):
        states = [dict(control_files=1, files=1), dict(control_files=0, files=1), dict(control_files=1, files=1)]
        rows = [lab_row(scenario="s14", profile="poor", tool="aria2c", round=number, resume_state=state)
                for number, state in enumerate(states, 1)]
        self.assertIn("aria2c's second run found its control file for every file in 2 of 3 rounds and resumed from it; "
                      "in the others it started again at the expected path", self.render(rows, dict(kind="lab", quick=True)))
        self.assertEqual(render.resume_note([]), "")

    def test_the_shared_folder_sets_each_push_against_fetchloom_beside_the_get(self):
        rows = [lab_row(scenario="s11", round=n, push=dict(wall_seconds=2, user_seconds=1, sys_seconds=0, memory_bytes=1 << 20,
                                                             written_bytes=4 << 20, disk_bytes=4 << 20)) for n in (1, 2)]
        rows += [lab_row(scenario="s11", round=n, tool="rsync", wall_seconds=.5, push=dict(wall_seconds=n, user_seconds=0,
                                                                                         sys_seconds=0, written_bytes=4 << 20))
                 for n in (1, 2)]
        page = self.render(rows, dict(kind="lab", quick=True))
        self.assertIn("## s11: The team's shared folder, local network (ext4)", page)
        self.assertIn("| tool | push median | range | vs fetchloom | CPU | peak memory | written | disk use |\n"
                      "|---|---:|---|---:|---:|---:|---:|---:|\n"
                      "| fetchloom | 2.00 s | 2.00 s to 2.00 s |  | 1.00 s | 1 MiB | 4 MiB | 4 MiB |\n"
                      "| rsync | 1.50 s | 1.00 s to 2.00 s | 0.71 (0.50 to 1.00) | 0 ms | n/a | 4 MiB | n/a |", page)
        self.assertIn("The lab's server answers neither", page)
        self.assertIn("Each push is described only, so its vs fetchloom is a bootstrap spread.", page)

    def test_a_full_check_runs_on_this_machines_disk_and_says_what_each_tool_runs(self):
        shaping = dict(lan=shape(0, 0, None), local=shape(0, 0, None))
        page = self.render([lab_row(scenario="s13", profile="local", count=1000, file_size=2 << 20),
                            lab_row(scenario="s13", profile="local", count=1000, file_size=2 << 20, tool="sha256sum", wall_seconds=2)],
                           dict(kind="lab", quick=True, network_profiles=shaping))
        self.assertIn("## s13: A full integrity check, this machine's disk (ext4)", page)
        self.assertIn("This machine's disk, no network: 1,000 files of 2 MiB each already in place, every byte checked against its "
                      "SHA-256 from a cold disk cache", page)
        self.assertIn("DVC has no command that hashes every file again", page)
        self.assertIn("| lan | local network |", page)
        self.assertNotIn("| local |", page)

    def test_a_resume_without_a_byte_count_says_so(self):
        page = self.render([lab_row(scenario="s7", profile="home")], dict(kind="lab", quick=True))
        self.assertIn("| tool | bytes served / dataset |\n|---|---:|\n| fetchloom | n/a |", page)
        self.assertIn("\n- Bytes served / dataset counts the body bytes of the server's whole and partial answers for the dataset's "
                      "files, over the dataset's size, so it says what a tool asked for again. The server can't see packets the "
                      "network sent twice.\n", page)
        self.assertEqual(page.count("Bytes served / dataset counts"), 1)

    def test_the_command_renders_its_results_into_this_repository(self):
        with mock.patch.object(render, "render") as rendered, mock.patch.object(sys, "argv", ["render.py", "results"]):
            render.main()
        rendered.assert_called_once_with(Path("results").resolve(), Path(render.__file__).resolve().parent.parent)


    def test_results_that_name_a_machine_are_refused(self):
        with tempfile.TemporaryDirectory() as folder:
            (Path(folder) / "runs.jsonl").write_text('{"argv": ["/home/grace/bin/fetchloom"]}\n')
            with mock.patch.object(render, "render") as rendered, mock.patch.object(sys, "argv", ["render.py", folder]), \
                 self.assertRaisesRegex(SystemExit, "/home/grace"):
                render.main()
            rendered.assert_not_called()


class VerdictTests(unittest.TestCase):
    def judged(self, rows, scenario="s1", profile="home", filesystem="ext4", comparator=None, planned=10, level=render.FAMILY):
        runs = {}
        for row in rows:
            runs.setdefault(row["tool"], []).append(row)
        case = dict(scenario=scenario, profile=profile, filesystem=filesystem, summaries=render.summaries(runs), planned=planned)
        return render.judge(case, runs, comparator, level)

    def test_a_headline_case_sets_fetchloom_against_the_comparator_frozen_before_its_runs(self):
        rows = headline_rows(curl=2, aria2c=1.5)
        # faster still, but it failed a run
        rows += [lab_row(profile="home", quick=False, round=n, tool="pooch", wall_seconds=1.2,
                         status="failed" if n == 3 else "passed") for n in range(1, 11)]
        judged = self.judged(rows, comparator="aria2c")
        self.assertEqual((judged["headline"], judged["rival"], judged["reason"], judged["comparator"]), (True, "aria2c", None, "aria2c"))
        # the data that judges a headline case never chooses its rival: not the fastest, and none at all unfrozen
        self.assertEqual(self.judged(rows, comparator="curl")["rival"], "curl")
        self.assertEqual(self.judged(rows)["reason"], "no comparator was frozen for it before its runs")
        self.assertEqual((self.judged(rows, comparator="pooch")["rival"], self.judged(rows, comparator="pooch")["reason"]),
                         (None, "pooch, the frozen comparator, failed 1 of 10 runs"))
        self.assertEqual(self.judged(rows, comparator="dvc")["reason"], "dvc, the frozen comparator, did not run")
        self.assertAlmostEqual(judged["level"], 1 - .05 / 9)
        aria2c = judged["comparisons"]["aria2c"]
        self.assertEqual((aria2c["pairs"], aria2c["word"]), (10, "fetchloom faster"))
        self.assertEqual([round(value, 9) for value in (aria2c["median_ratio"], *aria2c["interval"])], [1.5, 1.5, 1.5])
        self.assertEqual((judged["comparisons"]["pooch"]["failed"], judged["comparisons"]["pooch"]["word"]), (1, None))

    def test_the_control_arm_is_never_a_rival_and_its_noise_withholds_a_headline_verdict_without_loss(self):
        # on the poor link fetchloom against itself may spread as the network does, and is still no rival
        judged = self.judged(headline_rows(scenario="s2r", profile="poor", control=(.5,), curl=2), scenario="s2r", profile="poor",
                             comparator="curl")
        self.assertEqual((judged["headline"], judged["rival"], judged["reason"]), (True, "curl", None))
        noisy = self.judged(headline_rows(control=(.8, 1.25), curl=2), comparator="curl")
        self.assertIsNone(noisy["rival"])
        self.assertRegex(noisy["reason"], r"^the control arm's 95% interval, 0\.\d\d to 1\.\d\d, is not inside 0\.97 to 1\.03, so fetchloom's own runs varied too much to read a difference$")
        alone = self.judged(headline_rows(control=(), curl=2), comparator="curl")
        self.assertEqual((alone["rival"], alone["reason"]), (None, "no control arm measured this machine's noise"))
        # the control runs in the headline cases alone, so a case that only describes needs none
        described = self.judged(headline_rows(scenario="s3", profile="lan", control=(), curl=2), scenario="s3", profile="lan")
        self.assertEqual((described["rival"], described["reason"], described["withheld"]), ("curl", None, None))

    def test_a_verdict_needs_ten_paired_rounds_and_a_fetchloom_that_never_failed(self):
        poor = self.judged(headline_rows(rounds=9, scenario="s2r", profile="poor", curl=2), scenario="s2r", profile="poor",
                           comparator="curl", planned=9)
        self.assertEqual((poor["rival"], poor["reason"]), (None, "curl, the frozen comparator, has 9 paired rounds, fewer than 10"))
        rows = headline_rows(curl=2)
        rows[0] = dict(rows[0], status="failed")
        self.assertEqual(self.judged(rows)["reason"], "fetchloom failed 1 of 10 runs")

    def test_the_control_gate_needs_every_round_passed_and_paired_and_withholds_every_verdict_of_its_case(self):
        rows = headline_rows(curl=2)
        failed = [dict(row, status="failed") if (row["tool"], row["round"]) == ("fetchloom+control", 4) else row for row in rows]
        missing = [row for row in rows if (row["tool"], row["round"]) != ("fetchloom+control", 10)]
        for changed, planned, said in (
                (failed, 10, "the control arm failed 1 of 10 runs, so it cannot measure this machine's noise"),
                (missing, 10, "the control arm ran other rounds than fetchloom, so it cannot measure this machine's noise"),
                (headline_rows(rounds=9, curl=2), 9, "the control arm has 9 paired rounds, fewer than 10, so it cannot measure this machine's noise")):
            judged = self.judged(changed, comparator="curl", planned=planned)
            self.assertEqual((judged["rival"], judged["reason"], judged["withheld"]), (None, said, said))
            # the table's verdicts are withheld too, though curl's interval alone would say fetchloom faster
            self.assertIsNone(judged["comparisons"]["curl"]["word"])
            self.assertEqual(render.verdict_cell("curl", judged), "withheld")
        # on the lossy link the control arm reports the network's spread and gates nothing
        poor = self.judged([dict(row, scenario="s2r", profile="poor") for row in failed], scenario="s2r", profile="poor",
                           comparator="curl")
        self.assertEqual((poor["rival"], poor["withheld"]), ("curl", None))

    def test_every_arm_must_run_the_rounds_its_run_planned(self):
        # cut short together after 10 of 20 planned rounds, every arm still pairs with fetchloom
        cut = headline_rows(curl=2)
        judged = self.judged(cut, comparator="curl", planned=20)
        said = "fetchloom ran 10 of the 20 planned rounds"
        self.assertEqual((judged["rival"], judged["reason"], judged["withheld"]), (None, said, said))
        self.assertEqual((judged["comparisons"]["curl"]["word"], render.verdict_cell("curl", judged)), (None, "withheld"))
        self.assertIsNone(render.hero(dict(scenario="s1", profile="home", summaries={}, judged=judged)))
        self.assertEqual(self.judged(cut, comparator="curl")["rival"], "curl")
        # no plan on record, or rounds the plan never had, keep no plan either
        self.assertEqual(self.judged(cut, comparator="curl", planned=None)["reason"],
                         "its run's meta.json records no planned rounds for it")
        self.assertEqual(self.judged(cut, comparator="curl", planned=8)["reason"], "fetchloom ran rounds other than the 8 planned")
        # fetchloom ran its plan, the control arm stopped short with the comparator: still no verdict
        short = [row for row in headline_rows(rounds=20, curl=2) if row["tool"] == "fetchloom" or row["round"] <= 10]
        self.assertEqual(self.judged(short, comparator="curl", planned=20)["withheld"],
                         "the control arm ran other rounds than fetchloom, so it cannot measure this machine's noise")

    def test_a_run_over_the_budget_withholds_its_verdict_and_keeps_its_measurements(self):
        rows = headline_rows(curl=2, aria2c=1.5)
        impolite = [dict(row, over_budget=row["tool"] == "aria2c" and row["round"] == 3) for row in rows]
        judged = self.judged(impolite, comparator="aria2c")
        aria2c = judged["comparisons"]["aria2c"]
        # the frozen comparator was impolite once, so the case has no verdict, though its ratio stays
        self.assertEqual((judged["rival"], judged["reason"]), (None, "aria2c, the frozen comparator, went over the budget in 1 of 10 runs"))
        self.assertEqual((aria2c["word"], render.verdict_cell("aria2c", judged), round(aria2c["median_ratio"], 9)),
                         (None, "went over the budget in 1 of 10 runs", 1.5))
        own = self.judged([dict(row, over_budget=row["tool"] == "fetchloom" and row["round"] == 7) for row in rows], comparator="curl")
        self.assertEqual((own["rival"], own["reason"]),
                         (None, "fetchloom went over the budget in 1 of 10 runs, so no comparison is at the same politeness"))
        self.assertEqual([render.verdict_cell(tool, own) for tool in ("curl", "aria2c")], ["withheld", "withheld"])
        self.assertEqual(round(own["comparisons"]["curl"]["median_ratio"], 9), 2)

    def test_one_odd_round_among_ten_keeps_a_headline_interval_open_where_a_bootstrap_would_close_it(self):
        def curl(*walls):
            return headline_rows() + [lab_row(scenario="s1", profile="home", quick=False, round=n, tool="curl", wall_seconds=wall)
                                      for n, wall in enumerate(walls, 1)]
        # nine rounds say curl is faster by 10% and one says fetchloom is: a percentile bootstrap of the median reads
        # [0.9, 0.9] and calls curl faster, the exact interval runs from the smallest ratio to the largest
        odd = self.judged(curl(*[.9] * 9, 1.1), comparator="curl")
        comparison = odd["comparisons"]["curl"]
        self.assertEqual([round(bound, 9) for bound in comparison["interval"]], [.9, 1.1])
        self.assertEqual((comparison["word"], odd["rival"]), ("inconclusive", "curl"))
        self.assertEqual(render.interval_text(comparison), "0.90 to 1.10")
        self.assertEqual(comparison["spread"], [.9, .9])
        # a clear difference still wins, and so does a steady one that clears the 5% band by a little
        self.assertEqual(self.judged(curl(*[2] * 10), comparator="curl")["comparisons"]["curl"]["word"], "fetchloom faster")
        self.assertEqual(self.judged(curl(*[1.06] * 10), comparator="curl")["comparisons"]["curl"]["word"], "fetchloom faster")
        # one round of ten inside the band is enough to stop it
        self.assertEqual(self.judged(curl(*[1.5] * 9, 1.04), comparator="curl")["comparisons"]["curl"]["word"], "inconclusive")
        # too few pairs for the level give no interval and no verdict, never a narrower one
        base = {n: lab_row(round=n) for n in range(1, 9)}
        measured = {n: lab_row(tool="curl", round=n, wall_seconds=2) for n in range(1, 9)}
        eight = render.ab.paired(base, measured, level=render.FAMILY, seed="x")
        self.assertEqual((eight["pairs"], eight["interval"]), (8, None))
        self.assertEqual(render.standing(base, measured, eight, 2), "has 8 paired rounds, too few for a 99.444% interval")

    def test_a_pilot_freezes_the_fastest_polite_tool_that_passed_for_each_headline_case_alone(self):
        rows = headline_rows(rounds=1, curl=2, aria2c=1.5, pooch=1.2, dvc=1.1)
        rows = [dict(row, status="failed") if row["tool"] == "pooch" else dict(row, over_budget=True) if row["tool"] == "dvc" else row
                for row in rows]
        rows += headline_rows(rounds=1, scenario="s3", profile="lan", datalad=.5)
        # the control arm, faster than all, is fetchloom and never a comparator
        rows += [lab_row(profile="home", quick=False, tool="fetchloom+control", wall_seconds=.1, round=1)]
        self.assertEqual(render.pick([dict(row, warmup=False) for row in rows]), {"ext4/home/s1": ["aria2c"]})

    def test_a_pilot_freezes_two_comparators_whose_times_are_within_five_percent(self):
        for curl, frozen in ((1.55, ["aria2c", "curl"]), (1.575, ["aria2c", "curl"]), (1.6, ["aria2c"])):
            rows = headline_rows(rounds=1, curl=curl, aria2c=1.5, pooch=1.7)
            self.assertEqual(render.pick([dict(row, warmup=False) for row in rows]), {"ext4/home/s1": frozen}, curl)

    def test_runs_that_froze_different_comparators_cannot_be_read_as_one(self):
        self.assertEqual(render.frozen([dict(comparators={"ext4/home/s1": "curl"}), dict(comparators={"ext4/home/s1": ["curl"]}), {}]),
                         {"ext4/home/s1": ["curl"]})
        with self.assertRaisesRegex(ValueError, "froze different comparators for ext4/home/s1"):
            render.frozen([dict(comparators={"ext4/home/s1": "curl"}), dict(comparators={"ext4/home/s1": "aria2c"})])
        # a comparator counts only from the run that measured its case, never from a later chunk's record
        def measured(scenario):
            return [dict(filesystem="ext4", profile="home", id=scenario)]
        self.assertEqual(render.frozen([dict(cases=measured("s1")),
                                        dict(cases=measured("s2r"), comparators={"ext4/home/s1": "curl", "ext4/home/s2r": "aria2c"})]),
                         {"ext4/home/s2r": ["aria2c"]})

    def test_two_frozen_comparators_each_get_a_verdict_and_widen_the_headline_family(self):
        rows = headline_rows(curl=2, aria2c=1.5, pooch=.5)
        judged = self.judged(rows, comparator=["aria2c", "curl"], level=render.family({"ext4/home/s1": ["aria2c", "curl"]}))
        self.assertEqual({tool: comparison["word"] for tool, comparison in judged["comparisons"].items()},
                         {"fetchloom+control": None, "curl": "fetchloom faster", "aria2c": "fetchloom faster", "pooch": None})
        self.assertEqual([render.verdict_cell(tool, judged) for tool in ("aria2c", "curl", "pooch")],
                         ["fetchloom faster", "fetchloom faster", "described only"])
        # ten comparisons share the 5% error: the nine cases, and this case's second comparator
        self.assertAlmostEqual(judged["level"], 1 - .05 / 10)
        self.assertEqual(render.percent_text(judged["level"]), "99.5%")
        lines = render.verdict_lines(dict(scenario="s1", profile="home", summaries=render.summaries(
            {tool: [row for row in rows if row["tool"] == tool] for tool in ("fetchloom", "aria2c", "curl")}), judged=judged))
        self.assertEqual([line.split(":")[1].strip() for line in lines[:2]],
                         ["fetchloom 1.00 s against 1.50 s for aria2c, a comparator frozen before these runs; aria2c's time over "
                          "fetchloom's is 1.50, interval 1.50 to 1.50", "fetchloom 1.00 s against 2.00 s for curl, a comparator frozen "
                          "before these runs; curl's time over fetchloom's is 2.00, interval 2.00 to 2.00"])
        # one that failed has no verdict, and the other keeps its own
        failed = [dict(row, status="failed") if (row["tool"], row["round"]) == ("curl", 4) else row for row in rows]
        judged = self.judged(failed, comparator=["aria2c", "curl"])
        self.assertEqual((judged["rivals"], judged["comparisons"]["aria2c"]["word"]),
                         ({"aria2c": None, "curl": "curl, a frozen comparator, failed 1 of 10 runs"}, "fetchloom faster"))
        # a family never shrinks below the nine cases, whatever the pilot froze
        self.assertEqual(render.family({"ext4/home/s1": ["curl"]}), render.FAMILY)

    def test_only_the_frozen_comparator_gets_a_verdict_and_every_other_tool_describes(self):
        rows = headline_rows(curl=2, aria2c=1.5, pooch=.5)
        judged = self.judged(rows, comparator="curl")
        self.assertEqual({tool: comparison["word"] for tool, comparison in judged["comparisons"].items()},
                         {"fetchloom+control": None, "curl": "fetchloom faster", "aria2c": None, "pooch": None})
        self.assertEqual([render.verdict_cell(tool, judged) for tool in ("curl", "aria2c", "pooch")], ["fetchloom faster", "described only", "described only"])
        # a headline case with no comparator frozen before its runs has no verdict at all, nor any row
        unfrozen = self.judged(rows)
        self.assertEqual((unfrozen["rival"], unfrozen["withheld"]), (None, "no comparator was frozen for it before its runs"))
        self.assertEqual({comparison["word"] for comparison in unfrozen["comparisons"].values()}, {None})
        self.assertEqual({render.verdict_cell(tool, unfrozen) for tool in ("curl", "aria2c", "pooch")}, {"withheld"})
        self.assertIsNone(render.hero(dict(scenario="s1", profile="home", summaries={}, judged=unfrozen)))

    def test_a_headline_verdict_rests_on_ten_rounds_and_every_other_row_on_five(self):
        rows = headline_rows(curl=2) + [row for row in headline_rows(control=(), aria2c=1.5) if row["tool"] == "aria2c" and row["round"] <= 5]
        judged = self.judged(rows, comparator="curl")
        self.assertEqual((judged["rival"], judged["comparisons"]["curl"]["pairs"], judged["comparisons"]["curl"]["word"]),
                         ("curl", 10, "fetchloom faster"))
        aria2c = judged["comparisons"]["aria2c"]
        self.assertEqual((aria2c["pairs"], round(aria2c["median_ratio"], 9), aria2c["word"], render.verdict_cell("aria2c", judged)),
                         (5, 1.5, None, "described only"))
        # a case outside the headline set runs every tool 5 rounds, and still describes its fastest one
        described = self.judged([row for row in headline_rows(scenario="s3", profile="lan", control=(), curl=.5) if row["round"] <= 5],
                                scenario="s3", profile="lan", planned=5)
        self.assertEqual((described["rival"], described["reason"], described["comparisons"]["curl"]["pairs"]), ("curl", None, 5))

    def test_a_case_outside_the_headline_set_describes_its_fastest_tool_with_no_verdict(self):
        rows = headline_rows(scenario="s3", profile="lan", curl=.5, aria2c=.8)
        judged = self.judged(rows, scenario="s3", profile="lan")
        self.assertEqual((judged["headline"], judged["level"], judged["rival"], judged["reason"]), (False, .95, "curl", None))
        self.assertEqual({comparison["word"] for comparison in judged["comparisons"].values()}, {None})
        self.assertEqual([render.verdict_cell(tool, judged) for tool in ("curl", "aria2c")], ["described only", "described only"])
        self.assertIsNone(render.hero(dict(scenario="s3", profile="lan", summaries={}, judged=judged)))
        case = dict(scenario="s3", profile="lan", summaries=render.summaries({"fetchloom": rows[:1], "curl": rows[2:3]}), judged=judged)
        self.assertEqual(render.verdict_lines(case)[0],
                         "Described only, no verdict: fetchloom 1.00 s against 500 ms for curl, the fastest other tool "
                         "that passed every run; curl's time over fetchloom's is 0.50, bootstrap spread 0.50 to 0.50.")


class WordingTests(unittest.TestCase):
    def test_numbers_read_as_people_say_them(self):
        self.assertEqual([render.duration(value) for value in (None, .0042, 2.5, 90)], ["n/a", "4 ms", "2.50 s", "1.50 min"])
        self.assertEqual([render.byte_size(value) for value in (None, 512, 1536, 3 * 1024 ** 5)], ["n/a", "512 B", "1.5 KiB", "3072 TiB"])
        self.assertEqual([render.as_multiple(value) for value in (12.4, 1.6, 3.0)], ["12\u00d7", "1.6\u00d7", "3\u00d7"])

    def test_a_sentence_starts_with_a_capital_unless_it_starts_with_a_tools_name(self):
        self.assertEqual([render.sentence(text) for text in ("no verdict: why.", "pooch's import", "aria2c's run", "fetchloom again",
                                                              "zenodo_get ran", "home broadband", "1 file", "")],
                         ["No verdict: why.", "pooch's import", "aria2c's run", "fetchloom again", "zenodo_get ran",
                          "Home broadband", "1 file", ""])

    def test_a_link_reads_as_its_name_and_shaping(self):
        self.assertEqual([render.link_in_words(*pair) for pair in (("home", shape(20, 0, 100)), ("poor", shape(300, 3, 10)),
                                                         ("lan", shape(0, 0, None)), ("home", None), ("cable", shape(5, 0, None)))],
                         ["home broadband, about 100 Mbit and 20 ms", "poor connection, about 10 Mbit, 300 ms and 3% loss",
                          "local network, no added delay or limit", "home broadband", "cable, no rate limit and 5 ms"])

    def test_even_is_an_interval_inside_five_percent_and_anything_unclear_is_inconclusive(self):
        for interval, said in [([1.06, 1.2], "fetchloom faster"), ([.8, .94], "curl faster"), ([.95, 1.05], "even"),
                               ([.97, 1.02], "even"), ([.96, 1.06], "inconclusive"), ([1.05, 1.3], "inconclusive"),
                               ([.9, .95], "inconclusive"), ([.5, 2], "inconclusive")]:
            self.assertEqual(render.word(interval, "curl"), said, interval)
        self.assertEqual(render.empty_bar_word(dict(failures=0, timeouts=0)), "skipped")

    def test_nine_headline_comparisons_share_a_five_percent_error(self):
        self.assertEqual(sorted(render.HEADLINE), sorted([
            ("ext4", "home", "s1"), ("ext4", "poor", "s1"), ("ext4", "home", "s2r"), ("ext4", "poor", "s2r"),
            ("ext4", "lan", "s5"), ("ext4", "home", "s7"), ("ext4", "poor", "s14"), ("ext4", "home", "s10"),
            ("ext4", "home", "s12")]))
        self.assertAlmostEqual(render.FAMILY, 1 - .05 / 9)
        self.assertEqual((render.percent_text(render.FAMILY), render.percent_text(.95)), ("99.444%", "95%"))


if __name__ == "__main__":
    unittest.main()
