"""the same site build serves pull-request checks and pages deployment."""

import base64
import contextlib
import hashlib
import importlib.util
import io
import json
import re
import shutil
import struct
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
from xml.etree import ElementTree

import build_site
import check_site
from build_site import (
    add_head,
    add_home,
    add_icons,
    add_mermaid,
    add_pin,
    export_agents,
    page_url,
)

PAGES = "https://nikhil-yn-aix.github.io/fetchloom/"


class Folder(unittest.TestCase):
    def folder(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        return Path(folder.name)

    def write(self, path, text=""):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path


class Addresses(unittest.TestCase):
    def test_a_page_is_a_folder_and_a_readme_its_folders_page(self):
        for page, url in [("README.md", ""), ("user/README.md", "user/"), ("user/commands/add.md", "user/commands/add/"),
                          ("dev/style.md", "dev/style/"), ("user/READMEs.md", "user/READMEs/")]:
            with self.subTest(page=page):
                self.assertEqual(page_url(page), url)


class Exports(Folder):
    def checkout(self, root, summary):
        self.write(root / "skills/fetchloom/SKILL.md", "skill")
        self.write(root / "docs/user/one.md", "\nfirst\n\n")
        self.write(root / "docs/user/two.md", "second")
        self.write(root / "docs/SUMMARY.md", summary)
        self.write(root / "llms.txt",
                   "[one](docs/user/one.md#heading) [two](docs/user/two.md) [guide](docs/user/README.md) "
                   "[skill](skills/fetchloom/SKILL.md) [code](src/lib.rs) [chart](docs/assets/bench/chart.svg) "
                   "[site](https://example.org/a) [mail](mailto:a@b.c)\n\n")
        site = root / "site"
        site.mkdir()
        return site

    def test_exports_link_the_sites_pages_and_follow_summary_order(self):
        root = self.folder()
        site = self.checkout(root, "- [two](user/two.md)\n- [one](user/one.md)")
        printed = io.StringIO()
        with contextlib.redirect_stdout(printed):
            export_agents(root, site)
        self.assertEqual(printed.getvalue(), "llms-full.txt has 2 pages\n")
        blob = "https://github.com/nikhil-yn-aix/fetchloom/blob/main/"
        self.assertEqual((site / "llms.txt").read_text(encoding="utf-8"),
                         "[one](user/one/#heading) [two](user/two/) [guide](user/) [skill](skills/fetchloom/SKILL.md) "
                         f"[code]({blob}src/lib.rs) [chart]({blob}docs/assets/bench/chart.svg) "
                         "[site](https://example.org/a) [mail](mailto:a@b.c)\n\n"
                         "## Optional\n\n- [full user guide](llms-full.txt): every user guide page in one file\n")
        self.assertEqual((site / "llms-full.txt").read_text(encoding="utf-8"),
                         "# fetchloom user guide\n\n"
                         f"every page of the fetchloom user guide in reading order, from {PAGES}user/\n\n"
                         f"---\n\nsource: {PAGES}user/two/\n\nsecond\n\n"
                         f"---\n\nsource: {PAGES}user/one/\n\nfirst\n")
        self.assertEqual((site / "skills/fetchloom/SKILL.md").read_text(encoding="utf-8"), "skill")

    def test_a_summary_without_user_pages_is_refused(self):
        root = self.folder()
        site = self.checkout(root, "- [developer guide](dev/README.md)")
        with self.assertRaisesRegex(ValueError, "docs/SUMMARY.md lists no user guide pages"):
            export_agents(root, site)
        self.assertFalse((site / "llms-full.txt").exists())


class Marks(Folder):
    BLOCK = '<div class="language-text highlight{extra}"><pre><span></span><code>{body}</code></pre></div>'

    def test_a_session_copies_what_is_typed_and_output_alone_copies_nothing(self):
        session = ('<span class="fl-dim">$</span> <span class="fl-typed">cd a &amp;&amp; echo &quot;x&quot;</span>\n'
                   '<span class="fl-dim">$</span> <span class="fl-typed">fetchloom sync</span>\n'
                   '   <span class="fl-done">Synced</span> 1 dataset\n')
        shown = build_site.copy_commands(self.BLOCK.format(extra=" fl-transcript", body=session))
        self.assertIn('class="language-text highlight fl-transcript" data-copy="cd a &amp;&amp; echo &quot;x&quot;&#10;fetchloom sync">', shown)
        self.assertNotIn("fl-output", shown)
        windows = build_site.copy_commands(self.BLOCK.format(extra="", body="PS&gt; fetchloom completions powershell\nnot a prompt: $ x\n"))
        self.assertIn('data-copy="fetchloom completions powershell">', windows)
        output = build_site.copy_commands(self.BLOCK.format(extra=" fl-transcript", body='<span class="fl-fail">error:</span> no data.toml\n'))
        self.assertEqual(output, self.BLOCK.format(extra=" fl-transcript fl-output", body='<span class="fl-fail">error:</span> no data.toml\n'))

    def test_only_text_blocks_are_marked(self):
        shell = '<div class="language-sh highlight"><pre><span></span><code>$ not a session\n</code></pre></div>'
        self.assertEqual(build_site.copy_commands(shell), shell)

    def test_short_code_in_a_sentence_stays_whole_and_long_code_and_blocks_do_not(self):
        site = self.folder()
        long = "x" * 31
        self.write(site / "a/index.html", f"<p>use <code>--strict</code> or <code>{long}</code></p>"
                                         + self.BLOCK.format(extra="", body="no prompt"))
        build_site.mark_pages(site)
        self.assertEqual((site / "a/index.html").read_text(encoding="utf-8"),
                         f'<p>use <code class="fl-whole">--strict</code> or <code>{long}</code></p>'
                         + self.BLOCK.format(extra=" fl-output", body="no prompt"))

    def test_a_link_in_a_code_block_may_wrap_after_a_slash_and_copies_as_typed(self):
        page = ('<p><a href="https://a.example/b">https://a.example/b</a></p><pre><span></span><code>'
                '<span class="fl-typed">curl https://a.example/b/c | sh</span>\n</code></pre>')
        self.assertEqual(build_site.break_links(page),
                         page.replace("curl https://a.example/b/c", "curl https://a.example/<wbr>b/<wbr>c"))

    def test_a_long_name_in_a_table_may_wrap_after_its_separators(self):
        page = "<p><code>a_b</code></p><table><tr><td><code>FETCHLOOM_JOBS</code> and <code>hf:a/b</code></td></tr></table>"
        self.assertEqual(build_site.break_names(page),
                         page.replace("FETCHLOOM_JOBS", "FETCHLOOM_<wbr>JOBS").replace("hf:a/b", "hf:<wbr>a/<wbr>b"))

    def test_where_next_sections_leave_the_search_index(self):
        site = self.folder()
        items = [dict(location="user/sync/", title="Sync"), dict(location="user/sync/#where-next", title="Where next"),
                 dict(location="dev/#next", title="Next")]
        self.write(site / "search.json", json.dumps(dict(config={}, items=items)))
        build_site.trim_search(site)
        kept = json.loads((site / "search.json").read_text(encoding="utf-8"))
        self.assertEqual([item["location"] for item in kept["items"]], ["user/sync/", "dev/#next"])


class Mermaid(Folder):
    def package(self, script=b"mermaid"):
        data = io.BytesIO()
        with tarfile.open(fileobj=data, mode="w:gz") as archive:
            for name, body in (("package/dist/mermaid.tiny.js", script), ("package/LICENSE", b"MIT")):
                member = tarfile.TarInfo(name)
                member.size = len(body)
                archive.addfile(member, io.BytesIO(body))
        return data.getvalue()

    def pinned(self, data):
        return ("https://registry.npmjs.org/@mermaid-js/tiny/-/tiny-0.tgz",
                "sha512-" + base64.b64encode(hashlib.sha512(data).digest()).decode())

    def test_the_script_and_its_licence_come_from_the_pinned_package(self):
        site, cache = self.folder(), self.folder()
        (site / "assets/javascripts").mkdir(parents=True)
        data = self.package()
        (cache / "tiny-0.tgz").write_bytes(data)
        with patch.object(build_site, "MERMAID", self.pinned(data)), patch.object(build_site.urllib.request, "urlopen") as fetch:
            add_mermaid(site, cache)
        fetch.assert_not_called()
        self.assertEqual((site / "assets/javascripts/mermaid.tiny.js").read_bytes(), b"mermaid")
        self.assertEqual((site / "assets/javascripts/mermaid.LICENSE.txt").read_bytes(), b"MIT")

    def test_a_download_unlike_the_pin_is_refused(self):
        site, cache = self.folder(), self.folder()
        (site / "assets/javascripts").mkdir(parents=True)
        pinned = self.pinned(self.package())
        response = io.BytesIO(self.package(b"something else"))
        with patch.object(build_site, "MERMAID", pinned), patch.object(build_site.urllib.request, "urlopen", return_value=response):
            with self.assertRaisesRegex(ValueError, "does not have the integrity pinned for it"):
                add_mermaid(site, cache)
        self.assertEqual(list(cache.iterdir()), [])
        self.assertFalse((site / "assets/javascripts/mermaid.tiny.js").exists())


class Pin(Folder):
    def source(self, head="\u2022"):
        """a repository whose src/output.rs prints ``head`` as the pin's, with the site's two schemes
        and the line fetchloom's welcome says it is for."""
        root = self.folder()
        self.write(root / "src/output.rs", f'const PIN: (&str, &str) = ("{head}", "");\n')
        self.write(root / "src/cli/args.rs", 'pub(crate) const PURPOSE: &str = "exact research data";\n')
        self.write(root / build_site.STYLESHEET,
                   '[data-md-color-scheme="default"] {\n  --fl-paper: #fbfdfc;\n  --fl-surface: #f7f9f8;\n'
                   '  --fl-ink: #121613;\n  --fl-muted: #4d5650;\n  --fl-accent: #296a42;\n}\n'
                   '[data-md-color-scheme="slate"] {\n  --fl-paper: #121613;\n  --fl-surface: #1b221d;\n'
                   '  --fl-ink: #e4e9e4;\n  --fl-muted: #9ba69e;\n  --fl-accent: #97cfa8;\n}\n')
        return root

    def test_the_site_writes_its_pin_drawings_as_svg(self):
        root, site = self.source(), self.folder()
        add_pin(root, site)
        for name in ("pin", "favicon", "pin-default", "pin-slate"):
            with self.subTest(name=name):
                drawing = ElementTree.parse(site / f"assets/images/{name}.svg").getroot()
                self.assertEqual(drawing.tag, "{http://www.w3.org/2000/svg}svg")

    def test_a_head_the_site_does_not_draw_is_refused(self):
        for head in ("\u25cf", "o", ""):
            with self.subTest(head=head), self.assertRaisesRegex(ValueError, "not the"):
                add_pin(self.source(head), self.folder())
        root = self.source()
        self.write(root / "src/output.rs", "const MARK: &str = \"\u2022\";\n")
        with self.assertRaisesRegex(ValueError, "src/output.rs has no PIN"):
            add_pin(root, self.folder())

    def test_the_repository_prints_the_head_the_site_draws(self):
        self.assertEqual(build_site.pin_head(build_site.ROOT), "\u2022")

    @unittest.skipUnless(importlib.util.find_spec("PIL"), "pillow comes with the site's toolchain")
    def test_the_browsers_icons_and_link_card_come_in_the_sizes_they_ask_for(self):
        from PIL import Image
        root, site = self.source(), self.folder()
        fonts = "docs-site/theme/assets/fonts"
        (root / fonts).mkdir(parents=True)
        for face in ("source-serif-4-latin-opsz-normal.woff2", "source-sans-3-latin-wght-normal.woff2"):
            shutil.copy(build_site.ROOT / fonts / face, root / fonts)
        add_icons(root, site)
        images = site / "assets/images"
        icon = (images / "favicon.ico").read_bytes()
        self.assertEqual(struct.unpack("<HHH", icon[:6]), (0, 1, 2))
        sizes = []
        for index in range(2):
            width, height, *_, length, offset = struct.unpack("<BBBBHHII", icon[6 + 16 * index:22 + 16 * index])
            drawn = Image.open(io.BytesIO(icon[offset:offset + length])).convert("RGBA")
            sizes.append((width, height, drawn.size))
        self.assertEqual(sizes, [(16, 16, (16, 16)), (32, 32, (32, 32))])
        for name, size in (("apple-touch-icon.png", (180, 180)), ("icon-192.png", (192, 192)),
                           ("icon-512.png", (512, 512)), ("icon-mask.png", (512, 512)), ("preview.png", (1200, 630))):
            with self.subTest(name=name):
                drawn = Image.open(images / name).convert("RGB")
                self.assertEqual(drawn.size, size)
        manifest = json.loads((site / "manifest.webmanifest").read_text(encoding="utf-8"))
        self.assertEqual(manifest["description"], "exact research data")
        self.assertEqual([(icon["src"], icon["sizes"], icon.get("purpose")) for icon in manifest["icons"]],
                         [("assets/images/icon-192.png", "192x192", None), ("assets/images/icon-512.png", "512x512", None),
                          ("assets/images/icon-mask.png", "512x512", "maskable")])

    def test_every_page_names_its_icons_colors_and_link_card(self):
        root, site = self.source(), self.folder()
        page = '<html><head><title>add · fetchloom</title><meta name="description" content="exact data"></head></html>'
        self.write(site / "user/commands/add/index.html", page)
        self.write(site / "404.html", "<html><head><title>fetchloom</title></head></html>")
        add_head(root, site)
        added = (site / "user/commands/add/index.html").read_text(encoding="utf-8")
        for tag in ('<link rel="icon" href="../../../assets/images/favicon.ico" sizes="32x32">',
                    '<link rel="apple-touch-icon" href="../../../assets/images/apple-touch-icon.png">',
                    '<link rel="manifest" href="../../../manifest.webmanifest">',
                    '<meta name="theme-color" media="all" content="#fbfdfc">',
                    '<meta property="og:title" content="add · fetchloom">',
                    '<meta property="og:description" content="exact data">',
                    f'<meta property="og:url" content="{PAGES}user/commands/add/">',
                    f'<meta property="og:image" content="{PAGES}assets/images/preview.png">',
                    '<meta name="twitter:card" content="summary_large_image">'):
            self.assertIn(tag, added)
        self.assertIn('<link rel="manifest" href="/fetchloom/manifest.webmanifest">',
                      (site / "404.html").read_text(encoding="utf-8"))


class Home(Folder):
    LOCK = """version = 1

[[dataset]]
name = "iris"
ref = "hf:datasets/scikit-learn/iris"
resolved = "hf:datasets/scikit-learn/iris@0bda0ce801be0fa2f464ff845a9d5ceae99aad7d"
license = "cc0-1.0"
locked = "2026-11-03T20:44:29Z"
files = [
  { path = "README.md", size = 1660, sha256 = "6926d2afbdc9e1f695f22f33a9351c3bd302ebbac6e7f66f066d013a8b0e713d", url = "https://x/README.md" },
  { path = "Iris.csv", size = 5107, sha256 = "600ac44f23c2e6e0ae37daac8ceb2baba4df963efa580eb31b3b576b28e34c55", url = "https://x/Iris.csv" },
]
"""

    def source(self):
        """a repository with a recorded add and sync, and the data.lock the add wrote."""
        root = self.folder()
        self.write(root / "docs-site/home/data.lock", self.LOCK)
        self.write(root / "docs-site/home/add.txt",
                   "$ fetchloom add iris\n  Resolving iris\n   Resolved iris · 2 files\n      Added iris, its files are in data/iris\n")
        self.write(root / "docs-site/home/sync.txt", "$ fetchloom sync\n     Synced 1 dataset into data\n")
        return root

    def page(self, site, label='<figure class="fl-label" data-file="Iris.csv">'):
        block = '<div class="language-text highlight"><pre><span></span><code>{}\n</code></pre></div>'
        self.write(site / "index.html", f"{label}<figcaption>pinned</figcaption></figure>"
                                        + block.format("$ fetchloom add iris") + block.format("$ fetchloom sync")
                                        + block.format("$ fetchloom status"))

    def test_the_label_and_transcripts_come_from_the_recorded_run(self):
        root, site = self.source(), self.folder()
        self.page(site)
        add_home(root, site)
        page = (site / "index.html").read_text(encoding="utf-8")
        for shown in ('<p class="fl-label-name">iris</p>', "<dd>Iris.csv, 5,107 bytes</dd>",
                      "<dd>hf:datasets/scikit-learn/iris at 0bda0ce</dd>", "<dd>3 November 2026</dd>",
                      "<dd>cc0-1.0</dd>", "<span>600ac44f</span><span>23c2e6e0</span>",
                      "<figcaption>pinned</figcaption>", '<span class="fl-done">Synced</span>',
                      '<span class="fl-line">   <span class="fl-done">Resolved</span>'):
            self.assertIn(shown, page)
        self.assertNotIn("Resolving", page)
        self.assertNotIn("README.md", page)
        self.assertIn("$ fetchloom status\n</code>", page, "a command the run did not record stays as written")

    def test_a_home_page_without_its_label_or_runs_is_refused(self):
        root = self.source()
        for label in ("<figure>", '<figure class="fl-label" data-file="missing.csv">'):
            site = self.folder()
            self.page(site, label)
            with self.subTest(label=label), self.assertRaises(ValueError):
                add_home(root, site)


def luminance(color):
    """the relative luminance WCAG 2 gives a #rrggbb color."""
    channels = [int(color[i:i + 2], 16) / 255 for i in (1, 3, 5)]
    red, green, blue = [c / 12.92 if c <= .03928 else ((c + .055) / 1.055) ** 2.4 for c in channels]
    return .2126 * red + .7152 * green + .0722 * blue


def schemes():
    return build_site.palette(build_site.ROOT)


class Colors(unittest.TestCase):
    def test_every_text_color_of_the_site_reads_on_its_paper(self):
        """WCAG AA for small text, 4.5 to 1, in the light colors and the dark ones, on the paper, on
        the surface of labels, code and tables, and on the band of a table's head."""
        for scheme, colors in schemes().items():
            grounds = [("paper", name) for name in ("ink", "muted", "accent", "done", "warn", "fail")]
            grounds += [("surface", name) for name in ("ink", "muted", "accent", "done", "warn", "fail")]
            grounds += [("code", name) for name in ("ink", "muted", "accent", "done", "warn", "fail")]
            grounds += [("band", "ink")]
            for ground, name in grounds:
                with self.subTest(scheme=scheme, ground=ground, name=name):
                    lighter, darker = sorted((luminance(colors[name]), luminance(colors[ground])), reverse=True)
                    self.assertGreaterEqual((lighter + .05) / (darker + .05), 4.5)


class Fonts(unittest.TestCase):
    # the characters @fontsource-variable/source-code-pro's latin subset, the site's code face, has
    LATIN = [(0x0, 0xff), (0x131, 0x131), (0x152, 0x153), (0x2bb, 0x2bc), (0x2c6, 0x2c6), (0x2da, 0x2da),
             (0x2dc, 0x2dc), (0x304, 0x304), (0x308, 0x308), (0x329, 0x329), (0x2000, 0x206f), (0x20ac, 0x20ac),
             (0x2122, 0x2122), (0x2191, 0x2191), (0x2193, 0x2193), (0x2212, 0x2212), (0x2215, 0x2215),
             (0xfeff, 0xfeff), (0xfffd, 0xfffd)]

    def test_code_the_latin_subset_cannot_draw_has_a_code_face_of_its_own(self):
        """every character of the docs' code outside the latin subset is in the unicode-range of
        another face of the code family, a file the site ships, so the system's mono never draws it."""
        css = (build_site.ROOT / build_site.STYLESHEET).read_text(encoding="utf-8")
        claimed = []
        for face in re.findall(r"@font-face \{([^}]*)\}", css):
            if '"Source Code Pro"' not in face or "unicode-range" not in face:
                continue
            source = re.search(r'url\("\.\./fonts/([^"]+)"\)', face)[1]
            self.assertTrue((build_site.ROOT / "docs-site/theme/assets/fonts" / source).is_file(), source)
            for low, _, high in re.findall(r"U\+([0-9A-F]+)(-([0-9A-F]+))?", re.search(r"unicode-range: ([^;]+);", face)[1]):
                claimed.append((int(low, 16), int(high or low, 16)))
        drawn = set()
        for page in (build_site.ROOT / "docs").rglob("*.md"):
            text = page.read_text(encoding="utf-8")
            blocks = re.findall(r"^```[^\n]*\n(.*?)^```", text, re.S | re.M)
            spans = re.findall(r"`([^`\n]+)`", re.sub(r"^```[^\n]*\n.*?^```", "", text, flags=re.S | re.M))
            drawn.update(character for code in blocks + spans for character in code)
        lacking = sorted(character for character in drawn
                         if not any(low <= ord(character) <= high for low, high in self.LATIN))
        for character in lacking:
            with self.subTest(character=f"U+{ord(character):04X}"):
                self.assertTrue(any(low <= ord(character) <= high for low, high in claimed))


class Build(unittest.TestCase):
    def test_zensical_builds_the_site_before_the_steps_that_finish_it(self):
        steps = []
        names = ("add_home", "color_transcripts", "mark_pages", "trim_search", "add_pin", "add_icons", "add_head", "add_mermaid", "export_agents")
        with patch.object(build_site.subprocess, "run", side_effect=lambda *a, **k: steps.append("zensical")) as run, \
             patch.object(build_site.shutil, "rmtree", side_effect=lambda *a, **k: steps.append("clean")), \
             contextlib.ExitStack() as stack:
            for name in names:
                stack.enter_context(patch.object(build_site, name, side_effect=lambda *a, name=name: steps.append(name)))
            build_site.main()
        self.assertEqual(steps, ["clean", "zensical", *names])
        run.assert_called_once_with([sys.executable, "-m", "zensical", "build", "--clean", "--strict"],
                                    cwd=build_site.ROOT, check=True)


class BuiltSite(Folder):
    """the checks python/check_site.py runs on a built site, on small sites."""

    def page(self, site, path, body="", head=""):
        return self.write(site / path, f"<html><head>{head}</head><body>{body}</body></html>")

    def test_the_addresses_fetchloom_prints_are_found_in_its_sources(self):
        root = self.folder()
        self.write(root / "docs/user/commands/add.md")
        self.write(root / "docs/user/commands/sync.md")
        self.write(root / "docs/user/commands/README.md")
        self.write(root / "src/error.rs", 'macro_rules! site { ($page:literal) => { concat!("https://nikhil-yn-aix.github.io/fetchloom/", $page) }; }\n'
                                          'const GUIDE: &str = site!("user/guides/clusters/");')
        self.write(root / "src/cli/args.rs", 'use crate::error::{SITE, site};\n'
                                             'format!("{SITE}user/commands/"); format!("{SITE}user/commands/{name}/");\n'
                                             'format!("docs: {SITE}\\nreport a bug: {}", ISSUES)')
        self.write(root / "src/source/gitlab.rs", 'const SITE: &str = "https://gitlab.com";\nformat!("{SITE}/api/v4/projects")')
        self.write(root / "src/place.rs", 'format!("see {}", site!("user/guides/private-cloud-storage/#private-google-drive-files"))')
        self.write(root / "tests/cli/snapshots/help.snap",
                   "docs: https://nikhil-yn-aix.github.io/fetchloom/user/guides/private-cloud-storage/#private-s3-buckets.\n")
        self.write(root / "README.md", "[install](https://nikhil-yn-aix.github.io/fetchloom/user/start/install/)\n")
        self.write(root / "llms.txt", "- [JSON](https://nikhil-yn-aix.github.io/fetchloom/user/reference/json-output/)\n")
        self.write(root / ".github/SECURITY.md", "see https://nikhil-yn-aix.github.io/fetchloom/dev/security/.\n")
        self.write(root / ".github/ISSUE_TEMPLATE/bug_report.md",
                   "[report](https://nikhil-yn-aix.github.io/fetchloom/user/troubleshooting/#collect-a-debug-report)\n")
        self.write(root / ".github/workflows/pages.yml", "# deb https://nikhil-yn-aix.github.io/fetchloom/apt ./\n")
        self.write(root / "python/fetchloom/__init__.py",
                   '"""https://nikhil-yn-aix.github.io/fetchloom/user/reference/python-and-r/ describes them."""\n')
        self.assertEqual(check_site.printed(root), {
            "https://nikhil-yn-aix.github.io/fetchloom/",
            "https://nikhil-yn-aix.github.io/fetchloom/user/commands/",
            "https://nikhil-yn-aix.github.io/fetchloom/user/commands/add/",
            "https://nikhil-yn-aix.github.io/fetchloom/user/commands/sync/",
            "https://nikhil-yn-aix.github.io/fetchloom/user/guides/clusters/",
            "https://nikhil-yn-aix.github.io/fetchloom/user/guides/private-cloud-storage/#private-google-drive-files",
            "https://nikhil-yn-aix.github.io/fetchloom/user/guides/private-cloud-storage/#private-s3-buckets",
            "https://nikhil-yn-aix.github.io/fetchloom/user/start/install/",
            "https://nikhil-yn-aix.github.io/fetchloom/user/reference/python-and-r/",
            "https://nikhil-yn-aix.github.io/fetchloom/user/reference/json-output/",
            "https://nikhil-yn-aix.github.io/fetchloom/dev/security/",
            "https://nikhil-yn-aix.github.io/fetchloom/user/troubleshooting/#collect-a-debug-report",
        })

    def test_an_address_reaches_its_page_and_heading(self):
        site = self.folder()
        self.page(site, "index.html")
        self.page(site, "user/guides/clusters/index.html", '<h2 id="scratch">scratch</h2>')
        self.write(site / "llms.txt")
        for address in ("/", "/user/guides/clusters/", "/user/guides/clusters/#scratch", "/llms.txt"):
            with self.subTest(address=address):
                self.assertIsNone(check_site.unreached(site, check_site.SITE_URL + address))
        self.assertEqual(check_site.unreached(site, check_site.SITE_URL + "/user/gone/"),
                         f"{check_site.SITE_URL}/user/gone/ reaches no page")
        self.assertEqual(check_site.unreached(site, check_site.SITE_URL + "/user/guides/clusters/#nodes"),
                         f"{check_site.SITE_URL}/user/guides/clusters/ has no #nodes on user/guides/clusters/index.html")

    def test_a_folders_address_without_its_slash_is_a_redirect(self):
        site = self.folder()
        self.page(site, "index.html")
        self.page(site, "user/guides/clusters/index.html", '<h2 id="scratch">scratch</h2>')
        for address in ("", "/user/guides/clusters", "/user/guides/clusters#scratch"):
            with self.subTest(address=address):
                folder = check_site.SITE_URL + address.partition("#")[0]
                self.assertEqual(check_site.unreached(site, check_site.SITE_URL + address),
                                 f"{folder} redirects to {folder}/")

    def test_a_link_to_a_markdown_file_is_found(self):
        site = self.folder()
        self.page(site, "user/index.html", '<a href="../dev/style.md#prose">style</a><a href="add/">add</a>'
                                           '<a href="https://github.com/nikhil-yn-aix/fetchloom/blob/main/README.md">readme</a>')
        self.assertEqual(check_site.markdown_links(site), ["user/index.html links ../dev/style.md#prose"])

    def test_a_heading_without_its_github_id_is_found(self):
        root, site = self.folder(), self.folder()
        self.write(root / "docs/README.md", "# docs\n## the `sync` command\n")
        self.write(root / "docs/user/a.md", "# a\n## what's new?\n")
        self.page(site, "index.html", '<h1 id="docs">docs</h1><h2 id="the-sync-command">the sync command</h2>')
        self.page(site, "user/a/index.html", '<h1 id="a">a</h1><h2 id="whats_new">what\'s new?</h2>')
        self.assertEqual(check_site.github_ids(root, site), ["user/a.md has no id whats-new on user/a/index.html"])

    def test_anything_a_page_loads_from_another_host_is_found(self):
        site = self.folder()
        self.page(site, "index.html",
                  '<a href="https://example.org/">a link</a><img src="assets/a.png">'
                  '<script src="https://unpkg.com/mermaid@12/dist/mermaid.min.js"></script>',
                  '<link rel="canonical" href="https://nikhil-yn-aix.github.io/fetchloom/">'
                  '<link rel="stylesheet" href="//fonts.googleapis.com/css">')
        self.write(site / "assets/a.css", '@font-face{src:url("../fonts/a.woff2")}'
                                          'a{background:url(https://example.org/b.png)}@import "https://example.org/c.css";')
        self.assertEqual(check_site.external(site), [
            "assets/a.css loads https://example.org/b.png",
            "assets/a.css loads https://example.org/c.css",
            "index.html loads //fonts.googleapis.com/css",
            "index.html loads https://unpkg.com/mermaid@12/dist/mermaid.min.js",
        ])

    def test_a_site_that_takes_the_apt_folder_is_refused(self):
        site = self.folder()
        self.page(site, "index.html")
        self.assertEqual(check_site.apt_folder(site), [])
        for case in ["folder", "file", "link"]:
            with self.subTest(case):
                apt = site / "apt"
                if case == "folder":
                    self.write(apt / "fetchloom_0.1.0_amd64.deb")
                elif case == "file":
                    shutil.rmtree(apt)
                    self.write(apt)
                else:
                    apt.unlink()
                    if sys.platform == "win32":
                        self.skipTest("makes a symlink")
                    apt.symlink_to(site / "elsewhere")
                self.assertEqual(check_site.apt_folder(site),
                                 ["apt/ is made by the job that signs the apt repository, not the site build"])


if __name__ == "__main__":
    unittest.main()
