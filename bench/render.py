"""render measured results as light and dark SVG cards and a markdown page."""
import argparse
import base64
from collections import Counter, defaultdict
from functools import cache
import html
import json
from pathlib import Path
import re
from statistics import median

import ab
import fixtures
import private

# what each network profile stands for, in words a reader knows from their own connection, in the
# order the results lead with: the links most people have before the lab's own
LINKS = {"home": "home broadband", "poor": "poor connection", "lan": "local network", "local": "this machine's disk"}
TITLES = {"s1": "one large file", "s2r": "many files through a redirect", "s3": "tiny files",
          "s4": "download and unpack", "s5": "same data, new project", "s6": "sync again, nothing changed",
          "s7": "resume after an interruption", "s8": "a compressed archive", "s10": "the link drops for 10 s",
          "s11": "the team's shared folder", "s12": "the next version", "s13": "a full integrity check",
          "s14": "resume after a hard kill"}


# the clock of a library timed around its calls, as tools.py names it
WARM_CALL = "call inside a warm interpreter"


def summarize(rows):
    """one tool's runs in one case. it gives the median, the fastest and slowest passed run, the failure
    counts, and the medians of the other measures. it also gives the most requests any run had in flight to
    one host, and how many runs went over the budget."""
    successful = [r for r in rows if r.get("status") == "passed"]
    times = [r["wall_seconds"] for r in successful]

    def metric(name):
        values = [r[name] for r in successful if r.get(name) is not None]
        return median(values) if values else None
    cpu = [r.get("user_seconds", 0) + r.get("sys_seconds", 0) for r in successful]
    peaks = [max(r["peak_in_flight"].values(), default=0) for r in rows if r.get("peak_in_flight") is not None]
    floors = [r.get("in_flight_floor_ms") or 0 for r in rows if r.get("peak_in_flight") is not None]
    process = [r["process"]["wall_seconds"] for r in successful if r.get("process")]
    return dict(clock=next((r["clock"] for r in successful if r.get("clock")), None),
                import_seconds=metric("import_seconds"), process=median(process) if process else None,
                median=median(times) if times else None, low=min(times) if times else None,
                high=max(times) if times else None, failures=sum(r.get("status") == "failed" for r in rows),
                timeouts=sum(r.get("status") == "failed" and bool(r.get("timeout")) for r in rows),
                skipped=sum(r.get("status") == "skipped" for r in rows), rounds=len(rows),
                cpu=median(cpu) if cpu else None, memory=metric("memory_bytes"), largest=metric("maxrss_bytes"),
                written=metric("written_bytes"), disk=metric("disk_bytes"),
                requests=metric("requests"), connections=metric("connections"), body_bytes_ratio=metric("body_bytes_ratio"),
                in_flight=max(peaks) if peaks else None, in_flight_floor_ms=max(floors, default=0),
                over_budget=sum(bool(r.get("over_budget")) for r in rows))


def link_in_words(profile, shaping=None):
    """a network profile in plain words, with its rate, round trip and loss when its shaping is
    known, such as home broadband, about 100 Mbit and 20 ms."""
    name = LINKS.get(profile, profile)
    if not shaping:
        return name
    if profile == "local":
        return f"{name}, no network"
    delay, loss, rate = shaping["delay_ms"], shaping["loss_percent"], shaping["rate_mbit"]
    if not (delay or loss or rate):
        return f"{name}, no added delay or limit"
    facts = [f"{rate} Mbit" if rate else "no rate limit", f"{delay} ms"] + ([f"{loss}% loss"] if loss else [])
    return f"{name}, {'about ' if rate else ''}{', '.join(facts[:-1])} and {facts[-1]}"


def link_order(profile):
    """where a profile's results go on the page: the links in LINKS in their order, then the rest by
    name."""
    order = list(LINKS)
    return (order.index(profile), "") if profile in LINKS else (len(order), profile)


def empty_bar_word(result):
    """what a chart row without a bar says: a tool that only ran out of time did not fail."""
    if not result["failures"]:
        return "skipped"
    return "timed out" if result.get("timeouts") == result["failures"] else "failed"


def value_or_na(value):
    """a value as the table shows it, or n/a."""
    return "n/a" if value is None else value


def in_flight_text(entry):
    """the most requests a tool's runs had in flight to one host, and how many runs went over the
    budget, or n/a without a server log."""
    if entry.get("in_flight") is None:
        return "n/a"
    over = entry.get("over_budget")
    return f"{entry['in_flight']}" + (f", over the budget in {over} of {entry['rounds']} runs" if over else "")


def span(low, high):
    """the fastest to the slowest run, with one unit where both share it: 22.85–22.89 s."""
    first, last = duration(low), duration(high)
    if first == "n/a" or last == "n/a":
        return f"{first} to {last}"
    (value, unit), (other, unit_too) = first.split(" "), last.split(" ")
    return f"{value}–{other} {unit}" if unit == unit_too else f"{first}–{last}"


def failure_text(entry):
    """failures over rounds, such as 2/5, with timed out when every failure was one."""
    text = f"{entry['failures']}/{entry['rounds']}"
    return text + " timed out" if entry["failures"] and entry.get("timeouts") == entry["failures"] else text


def duration(value):
    """a duration in ms, s or min, or n/a."""
    if value is None:
        return "n/a"
    if value < 1:
        return f"{value * 1000:.0f} ms"
    if value < 60:
        return f"{value:.2f} s"
    return f"{value / 60:.2f} min"


def byte_size(value):
    """a byte count in binary units, such as 1.5 KiB, or n/a."""
    if value is None:
        return "n/a"
    for unit in ("B", "KiB", "MiB", "GiB", "TiB"):
        if abs(value) < 1024 or unit == "TiB":
            return f"{value:.1f}".removesuffix(".0") + f" {unit}"
        value /= 1024


# the site's serif, the latin subset @fontsource-variable/source-serif-4 5.3.1 publishes, with its OFL
# in fonts/. each svg carries it inline, since github shows svgs as images that load nothing else
FONTS = Path(__file__).with_name("fonts")
SERIF = "'Source Serif 4', Georgia, serif"

# what each scenario does, in words a reader needs no benchmark design for
STORIES = {"s1": "{files} of {size}, downloaded and checked",
           "s2r": "{files} of {size} each, each link sent on to a second host, downloaded and checked",
           "s3": "{files} of {size} each, downloaded and checked",
           "s4": "a zip of {files} of {size} each, downloaded, checked and unpacked",
           "s5": "{files} already in the cache, placed into a new project",
           "s6": "{files} already in place, each tool confirms nothing changed",
           "s7": "a {size} download stopped at 10 s, then run again to finish",
           "s8": "a tar.gz of {files} of csv, about {size} each, downloaded, checked and unpacked",
           "s10": "a {size} download whose link drops at 10 s for 10 s, with nothing stopped",
           "s11": "{files} of {size} each, pushed by one teammate to a shared folder and got from it by another with an empty cache; the table times the get",
           "s12": "{files} of {size} each already in place, brought to the dataset's next version, in which one file in ten changed",
           "s13": "{files} of {size} each already in place, every byte checked against its SHA-256 from a cold disk cache",
           "s14": "a {size} download killed with SIGKILL after about half of it has arrived, then run again to finish"}

# the site's stylesheet, whose colors the cli's themes share and the cards take
STYLESHEET = Path(__file__).resolve().parents[1] / "docs-site/theme/assets/stylesheets/fetchloom.css"


def mix(color, ground, share):
    """``share`` of ``color`` laid over ``ground``, both #rrggbb."""
    channels = [round(share * int(color[i:i + 2], 16) + (1 - share) * int(ground[i:i + 2], 16)) for i in (1, 3, 5)]
    return "#" + "".join(f"{channel:02x}" for channel in channels)


@cache
def palette(dark):
    """the card's colors from the site's light or dark scheme. they are a label's paper, its ink and muted
    text, an accent for fetchloom, and for every other tool a grey between the muted text and the track."""
    css = STYLESHEET.read_text(encoding="utf-8")
    scheme = "slate" if dark else "default"
    block = re.search(r'\[data-md-color-scheme="' + scheme + r'"\] \{([^}]*)\}', css)[1]
    site = dict(re.findall(r"--fl-(\w+): (#[0-9a-f]{6});", block))
    return dict(card=site["surface"], edge=site["hair"], text=site["ink"], muted=site["muted"], track=site["track"],
                accent=site["accent"], other=mix(site["muted"], site["track"], .45), range=site["ink"])

WIDTH = 760
PAD = 32
# wide enough for the longest name a card shows, "fetchloom again", with room before its bar
NAMES = 156
ROW = 38
BAR = 12
TIMES = 64


def font_faces():
    """the card's font as an @font-face rule carrying the file inline, with figures that line up."""
    data = base64.b64encode((FONTS / "source-serif-4-latin-wght-normal.woff2").read_bytes()).decode()
    return ("@font-face{font-family:'Source Serif 4';font-weight:200 900;"
            f"src:url(data:font/woff2;base64,{data}) format('woff2')}}"
            "text{font-variant-numeric:lining-nums tabular-nums}")


def as_multiple(result):
    """a ratio as people say it: 3x, 1.6x, 95x."""
    shown = f"{result:.0f}" if result >= 10 else f"{result:.1f}".removesuffix(".0")
    return f"{shown}\u00d7"


def ordered(summaries):
    """tools fastest first, those with a failure or no median last."""
    return sorted(summaries.items(), key=lambda pair: (bool(pair[1]["failures"]) or pair[1]["median"] is None,
                                                       pair[1]["median"] or float("inf"), pair[0]))


def charted(summaries):
    """a card's rows: fastest first, with the control arm right under fetchloom, since it is fetchloom
    again and never a rival."""
    rows = [row for row in ordered(summaries) if row[0] != CONTROL]
    if CONTROL in summaries:
        at = next((index + 1 for index, (name, _) in enumerate(rows) if name == ab.BASE), len(rows))
        rows.insert(at, (CONTROL, summaries[CONTROL]))
    return rows


# the analysis plan, fixed before any data: a ratio is another tool's time over fetchloom's in the same
# round, and its interval decides. even means the whole interval sits inside EVEN
EVEN = (.95, 1.05)
# the control arm, the same fetchloom run again in each headline case, never a rival; on the links
# without loss its interval must sit inside CONTROL_GATE, or fetchloom varied too much against itself for a verdict.
# on the lossy link its width is the network's own
CONTROL = "fetchloom+control"
# what a card calls the arms whose names are made for the tables
CHART_NAMES = {CONTROL: "fetchloom again", "curl+sync": "curl + flush", "rsync+fsync": "rsync + flush"}
CONTROL_GATE = (.97, 1.03)
GATED = ("lan", "home", "local")
# names that keep their lowercase at the start of a sentence
TOOL_WORDS = ("fetchloom", "curl", "pooch", "aria2c", "dvc", "datalad", "rsync", "cp", "sha256sum", "zenodo_get", "hf",
              "aws", "kagglehub")


def sentence(text):
    """text with its first letter capitalized, unless it starts with a tool's lowercase name."""
    first = re.match(r"\w+", text)
    if not first or first[0] in TOOL_WORDS:
        return text
    return text[:first.start()] + text[first.start()].upper() + text[first.start() + 1:]


def shown_name(tool):
    """a tool as the tables and cards name it: an arm by its plain name, any other tool as it is."""
    return CHART_NAMES.get(tool, tool)
# the only cases a claim comes from, each fetchloom against one tool frozen from the pilot before
# the runs: comparisons sharing a 5% error, bonferroni-adjusted
HEADLINE = fixtures.HEADLINE
FAMILY = 1 - .05 / len(HEADLINE)
# two tools whose pilot times are this close are both frozen as a case's rivals, declared before any data
TIE = 1.05
# a row that only describes needs no 10 pairs, only two for an interval at all
DESCRIBED = 2
SEED = 1729


def word(interval, rival):
    """what an interval of a rival's time over fetchloom's says: fetchloom faster, the rival faster,
    even, or inconclusive."""
    low, high = interval
    if low > EVEN[1]:
        return "fetchloom faster"
    if high < EVEN[0]:
        return f"{rival} faster"
    if EVEN[0] <= low and high <= EVEN[1]:
        return "even"
    return "inconclusive"


def over_budget(measured):
    """why runs were not at the same politeness, as a phrase after the tool's name, or None."""
    over = sum(bool(row.get("over_budget")) for row in measured.values())
    return f"went over the budget in {over} of {len(measured)} runs" if over else None


def standing(base, measured, comparison, minimum=ab.MIN_PAIRS, within=False):
    """why a comparison with fetchloom cannot stand, as a phrase after the tool's name, or None. the reasons
    are a failed run, a run over the politeness budget, rounds other than fetchloom's, and fewer than
    `minimum` paired rounds.

    with `within`, a tool may run only some of fetchloom's rounds, as a description in a headline case does,
    and only rounds fetchloom did not run count against it. the measurements stay in the table either way."""
    failed = sum(row.get("status") != "passed" for row in measured.values())
    if failed:
        return f"failed {failed} of {len(measured)} runs"
    if over_budget(measured):
        return over_budget(measured)
    if (not measured.keys() <= base.keys()) if within else (measured.keys() != base.keys()):
        return "ran other rounds than fetchloom"
    if comparison["pairs"] < minimum:
        return f"has {comparison['pairs']} paired rounds, fewer than {minimum}"
    if comparison["interval"] is None or None in comparison["interval"]:
        return f"has {comparison['pairs']} paired rounds, too few for a {percent_text(comparison['level'])} interval"
    return None


def described(comparison):
    """a comparison that only describes: the bootstrap spread of its few rounds in place of an
    interval, which 5 rounds cannot give at 95% and which claims no coverage."""
    return dict(comparison, interval=comparison["spread"], level=.95, described=True)


def judge(case, runs, comparators=None, level=FAMILY):
    """a case's comparisons and verdicts. each other tool's time is set over fetchloom's, rounds paired.

    a comparator frozen for a headline case gets an exact interval at `level` on the headline rounds, and the
    control arm one at 95% on those rounds. every other tool gets a bootstrap spread on the rounds a
    description needs. a headline case also gets a verdict against each frozen comparator, or the reason there
    is none.

    every other comparison only describes: a case outside the headline set describes the fastest other tool
    that passed every run. a reason that holds for the whole case withholds every verdict. such reasons are a
    noisy machine, a run cut short of its planned rounds, or no frozen comparator."""
    if isinstance(comparators, str):
        comparators = [comparators]
    key = (case["filesystem"], case["profile"], case["scenario"])
    headline = key in HEADLINE
    level = level if headline else .95
    planned = case.get("planned")
    plan = set(range(1, planned + 1)) if isinstance(planned, int) and planned > 0 else None
    rounds = {tool: {row["round"]: row for row in rows if isinstance(row.get("round"), int)} for tool, rows in runs.items()}
    base = rounds.get(ab.BASE, {})
    frozen_here = set(comparators or []) if headline else set()
    comparisons = {}
    for tool, measured in rounds.items():
        if tool == ab.BASE:
            continue
        comparison = ab.paired(base, measured, level=level if tool in frozen_here else .95, seed=f"{SEED}/{'/'.join(key)}/{tool}")
        # the control arm gates a headline verdict, so it needs the headline rounds as the comparator does
        full = tool in frozen_here or (headline and tool == CONTROL)
        if not full:
            comparison = described(comparison)
        comparisons[tool] = dict(comparison, failed=sum(row.get("status") != "passed" for row in measured.values()),
                                 rounds=len(measured),
                                 unmet=standing(base, measured, comparison, ab.MIN_PAIRS if full else DESCRIBED, within=headline and not full))
    control = comparisons.get(CONTROL)
    own_failed = sum(row.get("status") != "passed" for row in base.values())
    if not base:
        withheld = "fetchloom did not run"
    elif plan is None:
        withheld = "its run's meta.json records no planned rounds for it"
    elif base.keys() != plan:
        # a run stopped early stops every arm alike, so its rounds still pair; only the plan shows it
        withheld = (f"fetchloom ran {len(base)} of the {planned} planned rounds" if base.keys() < plan
                    else f"fetchloom ran rounds other than the {planned} planned")
    elif own_failed:
        withheld = f"fetchloom failed {own_failed} of {len(base)} runs"
    elif over_budget(base) or (CONTROL in rounds and over_budget(rounds[CONTROL])):
        withheld = f"fetchloom {over_budget(base) or over_budget(rounds[CONTROL])}, so no comparison is at the same politeness"
    elif headline and case["profile"] in GATED and control is None:
        withheld = "no control arm measured this machine's noise"
    elif headline and case["profile"] in GATED and control["unmet"]:
        withheld = f"the control arm {control['unmet']}, so it cannot measure this machine's noise"
    elif headline and case["profile"] in GATED and not (CONTROL_GATE[0] <= control["interval"][0]
                                                         and control["interval"][1] <= CONTROL_GATE[1]):
        withheld = (f"the control arm's 95% interval, {interval_text(control)}, is not inside {CONTROL_GATE[0]} to {CONTROL_GATE[1]}, "
                    "so fetchloom's own runs varied too much to read a difference")
    elif headline and not comparators:
        withheld = "no comparator was frozen for it before its runs"
    else:
        withheld = None
    summaries = case["summaries"]
    passing = [tool for tool, comparison in comparisons.items()
               if not tool.startswith(ab.BASE + "+") and fixtures.may_rival(tool)
               and not comparison["failed"] and summaries[tool]["median"] is not None]
    # a headline case's rivals are never chosen from the data that judges them
    chosen = list(comparators or []) if headline else [min(passing, key=lambda tool: (summaries[tool]["median"], tool))] if passing else []
    rivals = {}
    for rival in chosen:
        named = (f"{rival}, the frozen comparator," if len(chosen) == 1 else f"{rival}, a frozen comparator,") if headline else rival
        if withheld:
            rivals[rival] = withheld
        elif rival not in comparisons:
            rivals[rival] = f"{named} did not run"
        elif comparisons[rival]["unmet"]:
            rivals[rival] = f"{named} {comparisons[rival]['unmet']}"
        else:
            rivals[rival] = None
    # only a frozen comparator's verdict is one of the headline comparisons the 5% family error covers
    for tool, comparison in comparisons.items():
        comparison["word"] = word(comparison["interval"], tool) if headline and tool in rivals and rivals[tool] is None else None
    first = chosen[0] if chosen else None
    reason = withheld or (rivals[first] if first else "no other tool passed every run")
    return dict(headline=headline, level=level, comparisons=comparisons, control=control, reason=reason, withheld=withheld,
                rivals=rivals, rival=first if reason is None else None, comparator=first if headline else None,
                comparators=chosen if headline else [])


def planned(metas):
    """the measured rounds each case's whole run planned before its runs, from its meta.json, as
    fs/profile/scenario."""
    return {f"{case['filesystem']}/{case['profile']}/{case['id']}": case.get("rounds")
            for meta in metas for case in meta.get("cases") or []}


def frozen(metas):
    """the comparators each headline case was frozen with before its runs, read from the meta.json of the lab
    run that measured it. a comparator a later chunk recorded never judges the case, and a tool that only
    describes in its case is left out. ValueError when two runs froze different comparators for a case."""
    chosen, recorded = {}, {}
    for meta in metas:
        cases = meta.get("cases")
        own = {f"{case['filesystem']}/{case['profile']}/{case['id']}" for case in cases or []}
        for case, tools in (meta.get("comparators") or {}).items():
            tools = [tools] if isinstance(tools, str) else list(tools)
            if recorded.setdefault(case, tools) != tools:
                raise ValueError(f"lab runs froze different comparators for {case}; render them separately")
            # archived metadata may name a tool that only describes in the case; it is never a rival here either
            tools = [tool for tool in tools if fixtures.may_rival(tool)]
            if tools and (not cases or case in own):
                chosen[case] = tools
    return chosen


def headline_comparisons(comparators):
    """how many comparisons the headline family holds: one a headline case, and one more for each
    comparator past the first that a case froze."""
    return len(HEADLINE) + sum(len(tools) - 1 for case, tools in comparators.items() if tuple(case.split("/")) in HEADLINE and tools)


def family(comparators):
    """the level of each headline interval: a 5% error, bonferroni-adjusted for every headline
    comparison."""
    return 1 - .05 / headline_comparisons(comparators)


def pick(rows):
    """the comparators to freeze for each headline case a pilot measured. that is the fastest other tool that
    passed every run within the budget, and the next fastest too when its time is within TIE of it. the
    control arm and fetchloom's variants are never among them."""
    runs = defaultdict(lambda: defaultdict(list))
    for row in rows:
        if row.get("kind") == "lab" and not row.get("warmup") and "tool" in row:
            runs[row["filesystem"], row["profile"], row["scenario"]][row["tool"]].append(row)
    chosen = {}
    for key in HEADLINE:
        measured = {tool: summarize(values) for tool, values in runs.get(key, {}).items()
                    if not tool.startswith(ab.BASE) and fixtures.may_rival(tool)
                    and not any(row.get("over_budget") for row in values)}
        passing = sorted((tool for tool, entry in measured.items() if not entry["failures"] and entry["median"] is not None),
                         key=lambda tool: (measured[tool]["median"], tool))
        if passing:
            close = len(passing) > 1 and measured[passing[1]]["median"] <= TIE * measured[passing[0]]["median"]
            chosen["/".join(key)] = passing[:2 if close else 1]
    return chosen


def interval_text(comparison):
    """an interval as the page says it, such as 0.98 to 1.04."""
    low, high = comparison["interval"]
    return f"{low:.2f} to {high:.2f}"


def percent_text(level):
    """a confidence level as the page says it, such as 95% or 99.375%."""
    return f"{100 * level:.3f}".rstrip("0").removesuffix(".") + "%"


def hero(case):
    """a headline case's verdict on a card, the seconds first: the label, the title and the rival's
    flush policy, or None when the case has no verdict or an inconclusive one."""
    judged = case["judged"]
    rival = judged["rival"]
    if not judged["headline"] or rival is None:
        return None
    comparison = judged["comparisons"][rival]
    said = comparison["word"]
    if said == "inconclusive":
        return None
    summaries = case["summaries"]
    label = (f"{TITLES[case['scenario']]}, {link_in_words(case['profile'])}: {duration(summaries[ab.BASE]['median'])} against "
             f"{duration(summaries[rival]['median'])} for {rival}")
    # the rival's own flush policy, since flushing costs the time the card sets side by side
    note = f"{rival} {flush_policy(rival)}"
    if summaries[rival].get("clock") == WARM_CALL:
        note += "; its time is its calls in a warm interpreter, import left out"
    if said == "even":
        return label, "even", note
    result = comparison["median_ratio"]
    return label, f"{as_multiple(result)} faster" if said == "fetchloom faster" else f"{as_multiple(1 / result)} slower", note


def story(scenario, count, file_size):
    """what a scenario does in words, with its file count and size."""
    files = f"{count:,} file" + ("" if count == 1 else "s")
    return STORIES.get(scenario, "{files}").format(files=files, size=byte_size(file_size))


def svg_text(x, y, value, colors, role="text", size=13, weight=400, anchor="start"):
    """an svg text element; the value is escaped."""
    return (f'<text x="{x:.1f}" y="{y:.1f}" fill="{colors[role]}" font-family="{SERIF}" font-size="{size}" '
            f'font-weight="{weight}" text-anchor="{anchor}">{html.escape(value)}</text>')


def chart(path, title, subtitle, summaries, dark=False, label=None, note=None):
    """a card of tools, fastest first. with a label it is a hero card: label, verdict, the note under
    it, bars."""
    colors = palette(dark)
    rows = charted(summaries)
    reach = max((s["high"] for _, s in rows if s["median"] is not None and not s["failures"]), default=1)
    left = PAD + NAMES
    span = WIDTH - left - PAD - TIMES - 18
    head = (124 if note else 104) if label else 92
    top = head + 22
    height = top + ROW * len(rows) + 24
    parts = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}" height="{height}" '
             f'viewBox="0 0 {WIDTH} {height}" role="img" aria-label="{html.escape(title, quote=True)}">',
             f"<style>{font_faces()}</style>",
             f'<rect x=".5" y=".5" width="{WIDTH - 1}" height="{height - 1}" fill="{colors["card"]}" '
             f'stroke="{colors["edge"]}"/>']
    if label:
        parts += [svg_text(PAD, 42, label, colors, "muted", 14),
                  svg_text(PAD, 86, title, colors, size=40, weight=560)]
        if note:
            parts.append(svg_text(PAD, 110, note, colors, "muted", 12))
    else:
        parts += [svg_text(PAD, 56, title, colors, size=30, weight=560),
                  svg_text(PAD, 80, subtitle, colors, "muted", 13)]
    for index, (name, result) in enumerate(rows):
        middle = top + ROW * index + ROW / 2
        mine = name == "fetchloom"
        role = "accent" if mine else "muted" if name == CONTROL else "text"
        parts.append(svg_text(PAD, middle + 4, CHART_NAMES.get(name, name), colors, role, 14, 600 if mine else 400))
        parts.append(f'<rect x="{left}" y="{middle - BAR / 2:.1f}" width="{span}" height="{BAR}" '
                     f'fill="{colors["track"]}"/>')
        right = WIDTH - PAD
        if result["median"] is None or result["failures"]:
            parts.append(svg_text(right, middle + 4, empty_bar_word(result), colors, "muted", 14, anchor="end"))
            continue
        width = max(span * result["median"] / reach, BAR)
        parts.append(f'<rect x="{left}" y="{middle - BAR / 2:.1f}" width="{width:.1f}" height="{BAR}" '
                     f'fill="{colors["accent" if mine else "other"]}"/>')
        if result["high"] > result["low"]:
            low = left + span * result["low"] / reach
            high = left + span * result["high"] / reach
            parts.append(f'<line x1="{low:.1f}" x2="{high:.1f}" y1="{middle:.1f}" y2="{middle:.1f}" '
                         f'stroke="{colors["range"]}" stroke-opacity=".3" stroke-width="1.5"/>')
        parts.append(svg_text(right, middle + 4, duration(result["median"]), colors, "text", 14, 600 if mine else 400,
                          anchor="end"))
    parts.append("</svg>")
    Path(path).write_text("\n".join(parts) + "\n")


def card_picture(name, title):
    """markdown for a card that follows the reader's light or dark theme."""
    escaped = html.escape(title, quote=True)
    return (f'<picture>\n  <source media="(prefers-color-scheme: dark)" srcset="../../assets/bench/{name}-dark.svg">\n'
            f'  <img src="../../assets/bench/{name}.svg" alt="{escaped}">\n</picture>\n')


def load_results(results):
    """the rows of every runs.jsonl under results and their meta.json, oldest first; ValueError for
    mixed conditions, a run recorded twice or live bytes off the reference."""
    paths = sorted(results.rglob("runs.jsonl"))
    if not paths:
        raise ValueError("no runs.jsonl found")
    all_rows, metas = [], []
    live_origins = {}
    for path in paths:
        meta, records = read_whole_run(path)
        # a case's plan is read from the run that lists it, so its rows must be that run's
        listed = {(case.get("filesystem"), case.get("profile"), case.get("id")) for case in meta.get("cases") or []}
        datasets = {dataset["service"]: dataset for dataset in meta.get("datasets", [])}
        if len(datasets) != len(meta.get("datasets", [])):
            raise ValueError(f"live metadata repeats a service in {path.with_name('meta.json')}")
        seen = set()
        for row in records:
            if row.get("kind") == "comparison" and meta["kind"] == "live":
                continue
            if row.get("kind") != meta["kind"] or row.get("quick") != meta["quick"]:
                raise ValueError(f"mixed benchmark conditions in {path}")
            if listed and row["kind"] == "lab" and (row.get("filesystem"), row.get("profile"), row.get("scenario")) not in listed:
                raise ValueError(f"a row of a case its run never listed in {path}")
            if "tool" not in row:
                if meta["kind"] == "live" and row.get("status") == "skipped":
                    continue
                raise ValueError(f"a measured row has no tool in {path}")
            if "round" in row:
                identity = (row["kind"], row.get("filesystem"), row.get("profile"), row.get("scenario", row.get("service")),
                            row["tool"], row["round"])
                if identity in seen:
                    raise ValueError(f"duplicate measured row in {path}: {identity}")
                seen.add(identity)
            if row["kind"] == "live":
                check_live(row, path, datasets, live_origins)
        all_rows.extend(records)
        metas.append(meta)
    return all_rows, sorted(metas, key=lambda meta: meta.get("date", ""))


def read_whole_run(path):
    """the metadata beside a runs.jsonl and its rows; ValueError when the metadata is missing or
    names no kind and no quick setting."""
    meta_path = path.with_name("meta.json")
    if not meta_path.is_file():
        raise ValueError(f"missing metadata for {path}")
    meta = json.loads(meta_path.read_text())
    if not isinstance(meta, dict) or meta.get("kind") not in ("lab", "live", "capability") or not isinstance(meta.get("quick"), bool):
        raise ValueError(f"invalid run metadata in {meta_path}")
    return meta, [json.loads(line) for line in path.read_text().splitlines() if line.strip()]


def check_live(row, path, datasets, origins):
    """ValueError unless a live row comes from the one run of its service and matches that
    run's reference dataset; records the run in origins."""
    service = row["service"]
    if service in origins and origins[service] != path:
        raise ValueError(f"live service {service} was measured twice; render runs separately")
    origins[service] = path
    dataset = datasets.get(service)
    if dataset is None or not dataset.get("expected_sha256"):
        raise ValueError(f"live metadata has no reference dataset for {service}")
    expected = dataset["expected_sha256"]
    if (row.get("count"), row.get("file_size")) != (len(expected), dataset.get("bytes")):
        raise ValueError(f"mixed live benchmark conditions for {service}")
    if row.get("status") == "passed" and "files" in row and Counter(row["files"].values()) != Counter(expected.values()):
        raise ValueError(f"live checked bytes do not match metadata for {service}")


def group_cases(rows, metas):
    """lab cases in page order and live services by name, each with its file count, size and tool
    summaries, warmups left out; ValueError when a case mixes sizes or is measured twice."""
    conditions = {}
    lab = defaultdict(lambda: defaultdict(list))
    live = defaultdict(lambda: defaultdict(list))
    for row in rows:
        if row.get("warmup") or row.get("kind") not in ("lab", "live"):
            continue
        if row["kind"] == "live":
            if "tool" in row:
                live[row["service"]][row["tool"]].append(row)
            continue
        key = (row["scenario"], row["profile"], row["filesystem"])
        condition = (row.get("quick"), row.get("count"), row.get("file_size"))
        if conditions.setdefault(key, condition) != condition:
            raise ValueError(f"mixed benchmark conditions for {key}; render runs separately")
        lab[key][row["tool"]].append(row)
    lab_runs = [meta for meta in metas if meta.get("kind") == "lab"]
    check_chunks(lab_runs)
    comparators = frozen(lab_runs)
    level = family(comparators)
    plans = planned(lab_runs)
    shaping = network_profiles(metas)
    cases = []
    for scenario, profile, filesystem in sorted(lab, key=lambda key: (link_order(key[1]), key)):
        _, count, file_size = conditions[scenario, profile, filesystem]
        case = dict(scenario=scenario, profile=profile, filesystem=filesystem, count=count, file_size=file_size,
                    link=link_in_words(profile, shaping.get(profile)), summaries=summaries(lab[scenario, profile, filesystem]),
                    planned=plans.get(f"{filesystem}/{profile}/{scenario}"), runs=lab[scenario, profile, filesystem])
        cases.append(dict(case, judged=judge(case, lab[scenario, profile, filesystem], comparators.get(f"{filesystem}/{profile}/{scenario}"), level)))
    # a dropped link's cost is set against the same tool's s1, the same file on the same link
    for case in cases:
        if case["scenario"] == "s10" and conditions.get(("s1", case["profile"], case["filesystem"]), ())[1:] == (
                case["count"], case["file_size"]):
            case["unbroken"] = summaries(lab["s1", case["profile"], case["filesystem"]])
    services = {}
    for service in sorted(live):
        sample = next(iter(live[service].values()))[0]
        services[service] = dict(count=sample["count"], file_size=sample["file_size"],
                                 summaries=summaries(live[service]), judged=live_ratios(service, live[service]))
    return cases, services


def live_ratios(service, runs):
    """a live service's own tool's time over fetchloom's, rounds paired, with its 95% interval: a
    ratio that holds for that run alone, so it gets no verdict."""
    rounds = {tool: {row["round"]: row for row in rows if isinstance(row.get("round"), int)} for tool, rows in runs.items()}
    base = rounds.get(ab.BASE, {})
    return dict(comparisons={tool: dict(ab.paired(base, measured, seed=f"{SEED}/live/{service}/{tool}"), rounds=len(measured),
                                        failed=sum(row.get("status") == "failed" for row in measured.values()))
                             for tool, measured in rounds.items() if tool != ab.BASE})


def check_chunks(lab_runs):
    """ValueError unless lab runs read as one. a run may be measured in chunks, as long as each lists its
    cases, no case is measured twice and none mixes smoke and full runs."""
    measured = [(case["filesystem"], case["profile"], case["id"]) for meta in lab_runs for case in meta.get("cases") or []]
    if len(lab_runs) > 1 and (any(not meta.get("cases") for meta in lab_runs)
                               or len(measured) != len(set(measured))
                               or len({meta.get("quick") for meta in lab_runs}) > 1):
        raise ValueError("lab runs measure a case twice or mix smoke and full runs; render them separately")


def summaries(runs):
    """each tool's runs summarized, in the order the tools first ran."""
    return {tool: summarize(values) for tool, values in runs.items()}


def file_count(count):
    """a file count in words, such as 1 file or 1,000 files."""
    return f"{count:,} file" + ("" if count == 1 else "s")


def card_name(case):
    return f"{case['scenario']}-{case['profile']}-{case['filesystem']}"


def subtitle(case):
    return f"{file_count(case['count'])} of {byte_size(case['file_size'])}, {case['link']}, {case['filesystem']}"


def network_profiles(metas):
    """each profile's recorded shaping, delay, loss and rate first, from the first whole run that
    records them."""
    return next((meta["network_profiles"] for meta in metas if meta.get("network_profiles")), {})


def draw(charts, cases, services):
    """every card, light and dark, in place of an earlier render's: one per case and live service, and
    a hero for each headline case with a verdict that is not inconclusive."""
    charts.mkdir(parents=True, exist_ok=True)
    # every card here is generated, so a card the new results do not produce, such as a hero
    # without a verdict, must not survive from an earlier render
    for card in charts.glob("*.svg"):
        card.unlink()
    for case in cases:
        claimed = hero(case)
        for suffix, dark in (("", False), ("-dark", True)):
            chart(charts / f"{card_name(case)}{suffix}.svg", TITLES[case["scenario"]], subtitle(case), case["summaries"], dark)
            if claimed:
                label, said, note = claimed
                chart(charts / f"hero-{card_name(case)}{suffix}.svg", said, "", case["summaries"], dark, label=label, note=note)
    for service, measured in services.items():
        for suffix, dark in (("", False), ("-dark", True)):
            chart(charts / f"live-{service}{suffix}.svg", service,
                  f"{measured['count']:,} file{'' if measured['count'] == 1 else 's'} of {byte_size(measured['file_size'])}, over the internet", measured["summaries"], dark)


# what each tool checks when nothing changed, which differs, so a no-op's times are never a win at
# equal checking
NOOP_CHECKS = ("Each tool checks something else when nothing changed: fetchloom trusts each file's size and modification "
               "time, hashing a file whose time is too recent to trust, DVC trusts its own record of each file, datalad "
               "that each file is in its store, curl asks the server with `-z` and then hashes every file with `sha256sum -c`, and "
               "aria2c and pooch hash every file again.")
# what each tool flushes to disk before it says done, as strace shows; the rest flush nothing
FLUSHES = {"fetchloom": "flushes each file before it takes its name in the cache",
           "aria2c": "flushes each file as it finishes, though it writes the file under its final name from the start",
           "curl+sync": "flushes the whole filesystem once curl is done",
           "rsync+fsync": "flushes each file it writes"}
RECORDS = ("dvc", "datalad")
# the cases whose tools write no file
UNWRITTEN = (fixtures.NOOP, "s13")
# where each tool gets s5's files from instead of the server
LOCAL = {"fetchloom": "from its cache", "dvc": "from its cache",
         "datalad": "from a clone of the first project",
         "cp": "by copying the first project's files, a workflow baseline whose source is seeded from the fixture, not checked, "
               "and which it does not hash again"}


def headline_rounds(lab_metas):
    """the rounds a headline case's longer arms ran, as the pilot decided once and each run recorded: 10 for a
    run that records none; ValueError when runs recorded different ones."""
    chosen = {meta.get("headline_rounds", 10) for meta in lab_metas}
    if len(chosen) > 1:
        raise ValueError("lab runs recorded different headline rounds; the pilot decides them once, so render them separately")
    return chosen.pop() if chosen else 10


def rank_name(rank):
    """what a sign-test rank is called on the page: the smallest, the second smallest, and so on."""
    return "smallest" if rank == 1 else f"{ {2: '2nd', 3: '3rd'}.get(rank, f'{rank}th') } smallest"


def how_to_read(comparators, rounds=10, cases=()):
    """the section that says, once for every case, how the page measures and judges, with the headline
    family the frozen comparators make, the rounds its headline cases ran, and the notes that hold for
    every case: what each tool flushes, the in-flight estimate and the bytes a server sent."""
    count = headline_comparisons(comparators)
    rank = ab.sign_rank(rounds, family(comparators))
    reach = ("from the smallest of the ratios to the largest, so a verdict needs every round to agree" if rank == 1
             else f"from the {rank_name(rank)} ratio to the {rank_name(rank).replace('smallest', 'largest')}, so a verdict "
                  f"tolerates {rank - 1} round{'s' * (rank > 2)} on the wrong side")
    floored = any(entry.get("in_flight_floor_ms") and entry.get("requests") for case in cases for entry in case["summaries"].values())
    written = [tool for case in cases if case["scenario"] not in UNWRITTEN for tool in case["summaries"]]
    bullets = [
        "Each row is one tool in one case. Every figure is the median of the tool's passed runs, and warmups are left out. "
        "Failed is the failed runs out of all runs. A run past its deadline counts as timed out.",
        "Median and range are wall time. A command-line tool's clock runs from its start to its exit, including interpreter "
        "startup, resolution and verification.",
        "pooch is a library, so it's timed around its calls inside an interpreter that has already imported it, as a notebook "
        "makes them, and its CPU is its calls' own. Each case gives its import time and its whole process's time.",
        "CPU is user plus system time of every process a command started, from the cgroup each run has to itself, so helpers "
        "and workers count.",
        "Peak memory is the most anonymous memory those processes held at once, read from the cgroup every 20 ms. Largest "
        "process is the biggest single process's peak, as GNU time reports it.",
        "Written is what a run wrote to the measured disk, from the cgroup's io.stat after a flush. Disk use is the change in "
        "free space, so a link or reflink counts once.",
        "Requests, connections and most at once come from the server's log. Most at once is the most requests a run had in "
        "flight to one host, HTTP/2 streams included. A run over the politeness budget is counted beside the tool, not failed.",
        "Most at once is an estimate on every link. The lab's nginx can't see a request still outstanding at the client, before "
        "it arrives or once its answer has left. So each request counts from its arrival until nginx logged it, and for at "
        "least the link's round trip, since a client sends its next request on a slot only after the last answer reaches it.",
    ]
    if floored:
        bullets.append("On a link with no round trip to wait for, a request counts only while nginx served it, less a floor for its "
                       "log's millisecond clock. A request answered within the floor isn't counted, so a tool over the budget "
                       "by such short requests can go unflagged. Each case on such a link gives its floor.")
    if any(case["scenario"] in fixtures.REFETCHED for case in cases):
        bullets.append("Bytes served / dataset counts the body bytes of the server's whole and partial answers for the "
                       "dataset's files, over the dataset's size, so it says what a tool asked for again. The server can't "
                       "see packets the network sent twice.")
    measured = bullets
    bullets = [
        "On the cards, each bar is a tool's median and the thin line on it spans the fastest and slowest run. A tool with any "
        "failed or timed-out run has no bar.",
        "Every tool runs 5 rounds. Vs fetchloom is the tool's time over fetchloom's in the same round: the median of those "
        "ratios, then its interval in parentheses. A tool with a failed run shows failed n of m instead.",
        "The interval is the sign test's exact, distribution-free interval for that median, from the ordered ratios: the k-th "
        "smallest to the k-th largest, with k the largest rank whose sign-test tail is at most half of 1 minus the level. It "
        "covers the true median at least at its level when the rounds are independent draws. With too few pairs for its "
        "level there's no interval and no verdict, never a narrower one.",
        f"A frozen comparator's row carries a {percent_text(family(comparators))} interval. The {count} comparisons split a "
        "5% error by Bonferroni, so when the rounds are independent the chance that any of these intervals misses its true "
        f"median is at most 5%. With {rounds} pairs it runs {reach}.",
        f"The fetchloom again row carries a 95% interval, from its {rounds} pairs.",
        "Every other row is described only. It rests on 5 rounds, which no 95% interval fits, so it carries a paired "
        "percentile bootstrap spread of its ratios, 20,000 resamples from seed 1729. The spread shows the rounds' scatter and "
        "claims no coverage.",
        f"Only the {len(HEADLINE)} headline cases can make a claim: s1 and s2r at home, s1, s2r and s14 on the poor link, s5 "
        "on the local network, and s7, s10 and s12 at home. In them, fetchloom, fetchloom again and each frozen comparator "
        f"run {rounds - 5} rounds more, so each verdict rests on {rounds} pairs. The pilot's projection decided that number "
        "once, before any main-run result, and no round is added after one. The other tools there run 5 rounds and are "
        "described only.",
        "A case freezes the pilot's fastest other tool that passed every run within the budget, and the next fastest too "
        "when its time was within 5% of it. A flush control is never frozen.",
        "Only a frozen comparator's row in a headline case gets a verdict: fetchloom faster when the interval's lower end is "
        "above 1.05, the other tool faster when its upper end is below 0.95, even when the whole interval sits inside 0.95 to "
        "1.05, and inconclusive otherwise. Every other row is described only and claims nothing.",
        "fetchloom again is the control arm: the same fetchloom, run again. It's never a rival, and nor is a fetchloom variant. "
        "On every link without loss, its 95% interval must sit inside 0.97 to 1.03. Otherwise fetchloom's runs "
        "varied too much against each other, from the machine or from its own waits on the disk, and the case has no "
        "verdict. On the poor link its width is the network's own.",
        "Withheld means the whole case has no verdict, and the line under its table says why. A case where fetchloom failed "
        "a run has no verdict either.",
    ]
    judging = bullets[1:]
    cards = [bullets[0], "The `hero-*` cards repeat the headline verdicts that aren't inconclusive. The "
             "[speed page](../../user/speed.md) uses them."]
    groups = [("What each column measures", measured), ("Ratios, intervals and verdicts", judging)]
    if written:
        groups.append(("Flushing", [flushing(written)]))
    groups.append(("The cards", cards))
    lines = ["## How to read the tables\n"]
    for heading, group in groups:
        lines += [f"### {heading}\n", *(f"- {bullet}" for bullet in group), ""]
    return lines


def page(rows, metas, cases, services):
    """the results page in markdown: the conditions, a section per lab case, the live services and
    the notes each run left."""
    lines = ["# Benchmarks\n", "Measurements from the recorded commands and checked outputs. The conditions say which binary and machines they ran on.\n", "## Conditions\n"]
    if any(meta.get("quick") for meta in metas):
        lines.append("These are smoke-test sizes and rounds, not full benchmark results.\n")
    lines += machines(metas)
    lines += networks(metas)
    warmup_failures = sum(bool(row.get("warmup")) and row.get("status") == "failed" for row in rows)
    if warmup_failures:
        lines.append(f"{warmup_failures} warmup commands failed; their records remain in runs.jsonl.\n")
    lab_metas = [meta for meta in metas if meta.get("kind") == "lab"]
    lines += how_to_read(frozen(lab_metas), headline_rounds(lab_metas), cases)
    for case in cases:
        lines += case_section(case)
    lines += capabilities(rows)
    if any(row.get("kind") == "live" for row in rows):
        lines += ["## Live services, over the internet\n",
                  "Absolute times depend on the connection, so only the paired ratios are compared.\n",
                  "Each service's own tool runs beside fetchloom in every round, in alternating order (ABBA), so a service's "
                  "slow minute meets both alike, and its time over fetchloom's pairs the rounds. Vs fetchloom carries a 95% "
                  "interval. The ratios hold for that run alone, so they get no verdict and confirm none of the lab's. File "
                  "comparisons retain layout and content differences, and a content difference fails the run.\n",
                  "Dataverse's full dataset isn't in the real run: it holds a tabular file that Dataverse ingested, which "
                  "fetchloom takes as the original TSV and datahugger as the ingested TAB, so no pair of runs could pass the shared "
                  "check. The figshare article isn't in it either: the live budget of 1.3 hours has room for four services at 20 "
                  "minutes each, and it would be a fifth.\n"]
    for service, measured in services.items():
        lines += live_section(service, measured)
    lines += notes(rows)
    lines += ["", "Sources: `meta.json` and `runs.jsonl` in the supplied results directory.\n", "## Where next\n",
              "[Performance](README.md) says how to run the benchmark. [Method](method.md) defines the cases and the fairness rules.\n"]
    return "\n".join(lines)


# what an offline check's row says, in the table
VERDICTS = {"passed": "pass", "failed": "fail"}
OFFLINE_NOTE = ("Each check ran with the network and name lookups shut: the command ran in a network namespace that holds only "
                "loopback and a mount namespace that hides the resolver's file and sockets. Before the checks, a public name had to "
                "fail at the resolver and the lab server, found by its hosts entry, at the connection inside it, while the lab "
                "server answered outside it. They're checks that pass or fail, not speeds. A cell reads n/a when the tool keeps "
                "no cache to restore from, or when only fetchloom is checked.\n")
OFFLINE_CHECKS = ("- Warm cache restore: a second project is restored from what the first one's run left, with fetchloom's "
                  "`sync --offline`, DVC's `checkout`, pooch's `retrieve` from its cache and datalad's `get` from a clone of the "
                  "first project; curl and aria2c keep no cache.",
                  "- Folder mirror restore: a teammate with an empty cache runs fetchloom's `sync --locked --mirror` on the folder "
                  "the first teammate pushed to, as in s11.",
                  "- Missing pin: fetchloom's `--offline sync` of a project with a dataset that data.lock does not pin must fail "
                  "with exit 20, saying it needs a new entry in data.lock.\n")


def capabilities(rows):
    """the offline checks as a table of tools by check, each pass, fail or n/a, then why each failed;
    nothing when no check ran."""
    checks = [row for row in rows if row.get("kind") == "capability"]
    if not checks:
        return []
    names = list(dict.fromkeys(row["check"] for row in checks))
    found = {(row["tool"], row["check"]): row for row in checks}
    lines = ["## Offline checks\n", f"{checks[0]['count']:,} files of {byte_size(checks[0]['file_size'])} each. {OFFLINE_NOTE}",
             *OFFLINE_CHECKS, f"| tool | {' | '.join(names)} |", "|---|" + "---|" * len(names)]
    for tool in dict.fromkeys(row["tool"] for row in checks):
        cells = [VERDICTS.get((found.get((tool, name)) or {}).get("status"), "n/a") for name in names]
        lines.append(f"| {tool} | {' | '.join(cells)} |")
    lines += [f"- {sentence(row['check'])}, {row['tool']}: {'; '.join(row['reasons'])}" for row in checks if row["status"] == "failed"]
    return lines + [""]


def networks(metas):
    """the shaping of each network profile as a table, home and poor links first."""
    shaping = network_profiles(metas)
    if not shaping:
        return []
    lines = ["| profile | stands for | round trip | loss each way | server rate | queue at the server |",
             "|---|---|---:|---:|---:|---:|"]
    # this machine's own disk is no network
    for name in sorted((name for name in shaping if name != "local"), key=link_order):
        shape = shaping[name]
        rate = f"{shape['rate_mbit']} Mbit/s" if shape["rate_mbit"] else "unlimited"
        queue = f"{shape['queue_ms'] / 1000:g} s, {shape['limit_packets']:,} packets" if shape.get("limit_packets") else "none"
        lines.append(f"| {name} | {link_in_words(name)} | {shape['delay_ms']} ms | {shape['loss_percent']}% | {rate} | {queue} |")
    return lines + [""]


def notes(rows):
    """a line for each skipped run and each live comparison."""
    lines = []
    for row in rows:
        if row.get("status") == "skipped":
            lines.append(f"- {row.get('service', row.get('tool', 'run'))} skipped: {row.get('reason', 'not recorded')}")
        if row.get("kind") == "comparison":
            lines.append(f"- {row['service']} round {row['round']}: `{row['comparison']['status']}`; differences: `{json.dumps(row['comparison'], sort_keys=True)}`")
    return lines


def disk_line(disks):
    """the kind of disk under the lab and where the test filesystems' images sit, from the redacted
    record."""
    solid = (disks.get("root") or {}).get("solid_state")
    line = "- disk: a " + {True: "local solid-state disk", False: "rotational disk"}.get(solid, "disk")
    images = {name: found["image_on_root_disk"] for name, found in sorted(disks.items()) if "image_on_root_disk" in found}
    parts = []
    for here, place in ((True, "there"), (False, "on another disk")):
        names = [name for name, found in images.items() if found is here]
        if names:
            parts.append(f"{' and '.join(names)} on {'a loop image' if len(names) == 1 else 'loop images'} {place}")
    return "; ".join([line, *parts])


def thread_count(count):
    return f"{count} CPU thread{'s' if count != 1 else ''}"


def shown_version(version):
    """a version line without the words the bench kept private, such as the aws cli's `Linux/<kernel>`."""
    return " ".join(word for word in str(version).split() if not re.search(r"<(kernel|host|user|model|machine-id)>", word))


def version_only(version):
    """a tool's version alone, such as 8.18.0 from curl's whole build line, or the line as it is when it
    holds no version number."""
    shown = shown_version(version)
    found = next((match for word in re.split(r"[\s/]+", shown) if (match := re.match(r"v?(\d+(?:\.\d+)+\S*)", word))), None)
    return found[1] if found else shown


def versions_line(versions):
    """each tool's name and version, leaving out an arm, such as curl+sync, whose tool shows the same version."""
    shown = {name: version_only(version) for name, version in versions.items()}
    kept = [name for name in shown if not ("+" in name and shown.get(name.split("+")[0]) == shown[name])]
    return "- versions: " + "; ".join(f"{name} `{shown[name]}`" for name in kept)


def machines(metas):
    """each whole run's machine, versions and cases as list lines; chunks of one share a
    machine and versions, which are shown once."""
    lines = []
    shared = None
    for meta in metas:
        setting = [f"- seed: `{meta.get('seed', 'unknown')}`",
                   f"- fetchloom: `{meta.get('tool_versions', {}).get('fetchloom', 'unknown')}`; repository: `{meta.get('repo_head', 'unknown')}`",
                   versions_line(meta.get("tool_versions", {}))]
        if meta.get("disks"):
            setting.append(disk_line(meta["disks"]))
        # an unpinned run has every cpu, whose count would name the machine; runs before `pinned` was kept were
        # pinned when they were lab runs
        if meta.get("cpu_affinity") is not None and meta.get("pinned", meta.get("kind") == "lab"):
            server = {cpu for cpus in (meta.get("nginx_cpu_affinity") or {}).values() for cpu in cpus}
            setting.append(f"- measured commands pinned to {thread_count(len(meta['cpu_affinity']))}; the lab's server had {thread_count(len(server))}")
        if meta.get("fetchloom_binary"):
            setting.append(f"- supplied executable SHA-256: `{meta['fetchloom_binary']['sha256']}`")
        if meta.get("budget"):
            setting.append(f"- politeness budget: at most {meta['budget']} requests in flight to one host, for every tool")
        cases = ", ".join(sorted({f"{case['filesystem']}/{case['profile']}/{case['id']}" for case in meta.get("cases") or []}))
        recorded = f"- recorded `{meta.get('date', 'unknown')}`" + (f": {cases}" if cases else f": {meta.get('kind', 'unknown')} run")
        if meta.get("filesystems"):
            recorded += f" on `{json.dumps(meta['filesystems'], sort_keys=True)}`"
        if setting == shared:
            lines.insert(len(lines) - 1, recorded)
            continue
        shared = setting
        lines += setting + [recorded, ""]
    return lines


def case_section(case):
    """a lab case's heading, story, table of every tool, what holds for this case alone and its card."""
    summaries = case["summaries"]
    title = TITLES[case["scenario"]]
    # in a headline case fetchloom, its control and the frozen rival run more rounds than the rest
    rounds = " or ".join(str(count) for count in sorted({item["rounds"] for item in summaries.values()}))
    judged = case["judged"]
    floor = max((item.get("in_flight_floor_ms") or 0 for item in summaries.values() if item.get("requests")), default=0)
    lines = [f"## {case['scenario']}: {title[0].upper()}{title[1:]}, {link_in_words(case['profile'])} ({case['filesystem']})\n",
             sentence(f"{case['link']}: {story(case['scenario'], case['count'], case['file_size'])}, median of {rounds} runs.\n"),
             "| tool | median | range | vs fetchloom | verdict | failed |",
             "|---|---:|---:|---:|---|---:|"]
    tools = sorted(summaries.items(), key=lambda item: item[1]["median"] or float("inf"))
    for tool, entry in tools:
        lines.append(f"| {shown_name(tool)} | {duration(entry['median'])} | {span(entry['low'], entry['high'])} | {ratio_cell(tool, judged)} | {verdict_cell(tool, judged)} | {failure_text(entry)} |")
    lines += ["", "| tool | CPU | peak memory | largest process | written | disk use | requests | connections | most at once |",
              "|---|---:|---:|---:|---:|---:|---:|---:|---:|"]
    for tool, entry in tools:
        lines.append(f"| {shown_name(tool)} | {duration(entry['cpu'])} | {byte_size(entry['memory'])} | {byte_size(entry['largest'])} | {byte_size(entry['written'])} | {byte_size(entry['disk'])} | {value_or_na(entry['requests'])} | {value_or_na(entry['connections'])} | {in_flight_text(entry)} |")
    lines.append("")
    notes = verdict_lines(case)
    if floor:
        notes.append(f"On this link the in-flight estimate has a floor of {floor} ms.")
    for tool, entry in summaries.items():
        if entry.get("clock") == WARM_CALL:
            notes.append(f"Importing {tool} took {duration(entry['import_seconds'])} more, and its whole process took "
                         f"{duration(entry['process'])}.")
    if case["scenario"] == "s5":
        notes.append(reuse_note(summaries, case["runs"].get(ab.BASE, [])))
    if case["scenario"] == fixtures.NOOP:
        notes.append(NOOP_CHECKS)
    lines += [f"{note}\n" for note in notes if note]
    if case["scenario"] == "s10":
        unbroken = case.get("unbroken", {})
        lines += ["| tool | with the drop | unbroken (s1) | added | idle after the link came back | bytes served / dataset |",
                  "|---|---:|---:|---:|---:|---:|"]
        for tool, entry in summaries.items():
            plain = unbroken.get(tool, {}).get("median")
            added = f"{entry['median'] - plain:+.2f} s" if entry["median"] is not None and plain is not None else "n/a"
            value = entry["body_bytes_ratio"]
            lines.append(f"| {shown_name(tool)} | {duration(entry['median'])} | {duration(plain)} | {added} | {duration(median_idle(case['runs'].get(tool, [])))} | "
                         f"{f'{value:.3f}x' if value is not None else 'n/a'} |")
        lines.append("\nThe link drops at 10 s for 10 s, both ways, and nothing is stopped: new packets are lost while those "
                     "already queued still arrive. The unbroken time is the same tool's median in s1, the same file on the same link. "
                     "Idle after the link came back is how long after that the client went on to receive another 64 KiB, the "
                     "median of passed runs.\n")
    if case["scenario"] == "s11":
        lines += push_table(case)
    if case["scenario"] == "s13":
        lines.append("Each tool runs its documented check of every file: fetchloom `fetchloom status --verify`, sha256sum "
                     "`sha256sum -c` over the files curl downloaded, pooch its `retrieve` of each file, which hashes the copy it "
                     "has against its known hash, and datalad `git annex fsck`. aria2c's `--check-integrity` asks the server for "
                     "each file before it checks it, so it isn't a local integrity check, and DVC has no command that hashes every "
                     "file again; neither is here.\n")
    if case["scenario"] in (*fixtures.RESUMED, *fixtures.NEXT):
        lines += ["| tool | bytes served / dataset |", "|---|---:|"]
        for tool, entry in summaries.items():
            value = entry["body_bytes_ratio"]
            lines.append(f"| {shown_name(tool)} | {value:.3f}x |" if value is not None else f"| {shown_name(tool)} | n/a |")
        lines.append("")
    if case["scenario"] in fixtures.RESUMED:
        lines.append("Wall time is the second attempt. CPU adds both attempts, peak memory is the larger of the two and bytes "
                     "cover both, written ones included.\n")
    if case["scenario"] == "s7":
        lines.append("The interruption is at 10 s, with a 5 s kill grace period.\n")
    if case["scenario"] == "s14":
        lines.append("The first attempt's process group gets SIGKILL, with no grace period, once the client's end of the link "
                     "has received about half the file, the same for every tool. The count includes handshakes, headers and "
                     "retransmissions, so the file bytes behind it are somewhat fewer, and each row keeps the count at the kill. "
                     "Neither the server's log nor the partial file could be the trigger: nginx logs a request only when it "
                     "ends, and each tool keeps its partial file somewhere else. A round counts only if the first attempt's "
                     "wait status says SIGKILL and the server log shows file bytes served to it. The same command then runs "
                     "again: curl with `-C -`, aria2c from its control file, and fetchloom, pooch, DVC and datalad as they are. "
                     "The killed answer counts as far as nginx wrote it, a little more than the client received, so a tool "
                     "that asked for nothing again reads slightly above 1.\n")
        lines.append(resume_note(case["runs"].get("aria2c", [])))
    if case["scenario"] == "s12":
        lines.append("Each tool updates its own documented way: fetchloom and DVC sync and pull after a git pull brings the new "
                     "data.lock or data.dvc, datalad gets after `datalad update`, pooch retrieves each file by its new hash, "
                     "aria2c checks each file it has with `--check-integrity` and curl runs `sha256sum -c` over the files it has "
                     "against the new list, then fetches only the files that are missing or wrong and checks those. The dataset is "
                     "the new version, so a tool that fetches only what changed asks for about 0.1 of it.\n")
    return lines + [card_picture(card_name(case), title)]


def resume_note(rows):
    """what aria2c found after the kill in each round: its control file, which it resumes from, or none, in which case
    `--allow-overwrite=true` has it start again at the expected path; empty without a recorded round."""
    states = [row["resume_state"] for row in rows if row.get("resume_state") and not row.get("warmup")]
    if not states:
        return ""
    found = sum(state["control_files"] == state["files"] for state in states)
    return (f"aria2c's second run found its control file for every file in {found} of {len(states)} rounds and resumed from it; "
            "in the others it started again at the expected path, since it saves the file on its default interval and "
            "the page does not tune it.\n")


def placed_by(rows):
    """how fetchloom's runs placed their files, as its state file records it, such as 1,000 by hardlink in 10
    of 10 runs; empty when no run recorded it."""
    seen = Counter(", ".join(f"{count:,} by {method}" for method, count in sorted(row["placement"].items()))
                   for row in rows if row.get("placement"))
    return "; ".join(f"{what} in {runs} of {len(rows)} runs" for what, runs in seen.most_common())


def reuse_note(tools, own=()):
    """where s5's tools take the second project's files from, with how fetchloom placed them and what
    cp's copy is, on ext4 and on xfs."""
    local = [f"{tool} {LOCAL[tool]}" for tool in LOCAL if tool in tools]
    said = []
    if local:
        said.append("These reuse local files: " + "; ".join(local) + ".")
    if "cp" in tools:
        said.append("On ext4 cp copies independent bytes while fetchloom may hardlink, so disk use and a later write differ by "
                    "design. On xfs, where reflinks work, both may clone.")
    if placed_by(own):
        said.append(f"fetchloom's state file records its placement: {placed_by(own)}.")
    return " ".join(said)


def flush_policy(tool):
    """what a tool flushes to disk before it says done: its FLUSHES clause, its own records, or nothing."""
    return FLUSHES.get(tool) or ("flushes only its own records" if tool in RECORDS else "flushes nothing")


def flushing(tools):
    """what each of these tools flushes to disk before it says done, and what flushing costs."""
    names = list(dict.fromkeys("fetchloom" if tool.startswith("fetchloom") else tool for tool in tools))
    clauses = [f"{shown_name(name)} {FLUSHES[name]}" for name in FLUSHES if name in names]
    for group, one, many in (([name for name in RECORDS if name in names], "flushes only its own records",
                               "flush only their own records"),
                             (sorted(name for name in names if name not in FLUSHES and name not in RECORDS),
                              "flushes nothing", "flush nothing")):
        if group:
            clauses.append(f"{listed(group)} {one if len(group) == 1 else many}")
    return (f"What each tool flushes to disk before it says done: {'; '.join(clauses)}. Flushing costs time, most where many "
            "small files are written, and no case here cuts the power.")


def median_idle(rows):
    """the median time a tool's passed runs sat idle after the link came back, or None."""
    gaps = [row["link_drop"]["resumed_at"] - row["link_drop"]["restored_at"] for row in rows
            if row.get("status") == "passed" and (row.get("link_drop") or {}).get("resumed_at") is not None
            and row["link_drop"].get("restored_at") is not None]
    return median(gaps) if gaps else None


def push_table(case):
    """the push table of the shared folder's case: each tool's push, its time over fetchloom's,
    rounds paired, with the bootstrap spread of its ratios, and what it cost."""
    runs = case["runs"]
    pushed = {tool: {row["round"]: dict(row.get("push") or {}, status=row.get("status") if row.get("push") else "failed")
                     for row in rows if isinstance(row.get("round"), int)} for tool, rows in runs.items()}
    lines = ["| tool | push median | range | vs fetchloom | CPU | peak memory | written | disk use |",
             "|---|---:|---|---:|---:|---:|---:|---:|"]
    for tool, rounds in pushed.items():
        entry = summarize(list(rounds.values()))
        ratio = ""
        if tool != ab.BASE:
            comparison = described(ab.paired(pushed.get(ab.BASE, {}), rounds, seed=f"{SEED}/{case['filesystem']}/{case['profile']}/s11-push/{tool}"))
            ratio = ratio_cell(tool, dict(comparisons={tool: dict(comparison, failed=entry["failures"], rounds=entry["rounds"])}))
        lines.append(f"| {shown_name(tool)} | {duration(entry['median'])} | {span(entry['low'], entry['high'])} | {ratio} | "
                     f"{duration(entry['cpu'])} | {byte_size(entry['memory'])} | {byte_size(entry['written'])} | {byte_size(entry['disk'])} |")
    lines.append("\nThe push copies the first teammate's files into the shared folder, fetchloom into a folder mirror, DVC to a "
                 "local remote, datalad to a sibling and rsync as plain files. The get then fills the second teammate's project "
                 "from that folder: fetchloom syncs with it as a mirror, DVC pulls from the remote, datalad gets from the sibling "
                 "it cloned and rsync copies the files back. The lab's server answers neither, and the page cache is dropped "
                 "before each. Each push is described only, so its vs fetchloom is a bootstrap spread.\n")
    return lines


def ratio_cell(tool, judged):
    """a tool's time over fetchloom's in the table: the median ratio and its interval, such as 1.12 (1.06 to
    1.13). a row that only describes shows the bootstrap spread of its ratios instead, and the reading
    section says which a row carries. a tool with a failed run shows failed n of m, and fetchloom itself
    shows nothing."""
    comparison = judged["comparisons"].get(tool)
    if comparison is None:
        return ""
    if comparison["failed"]:
        return f"failed {comparison['failed']} of {comparison['rounds']}"
    if comparison["median_ratio"] is None:
        return "n/a"
    interval = comparison["interval"]
    shown_interval = f" ({interval[0]:.2f}–{interval[1]:.2f})" if interval and None not in interval else ""
    return f"{comparison['median_ratio']:.2f}{shown_interval}"


def verdict_cell(tool, judged):
    """what a tool's interval says against fetchloom, in the table's verdict column: the verdict, or
    why there is none, for a headline case's frozen comparators alone; withheld when the whole case
    has no verdict, as the line under the table says why; described only for every other tool."""
    comparison = judged["comparisons"].get(tool)
    if comparison is None or comparison["failed"]:
        return ""
    if tool == CONTROL:
        return "control"
    if tool.startswith(ab.BASE + "+"):
        return "fetchloom variant"
    if judged["withheld"]:
        return "withheld"
    if judged["headline"] and tool in judged["comparators"]:
        return comparison["word"] or comparison["unmet"]
    return "described only"


def listed(names):
    """names as a list in words, such as curl, aria2c and pooch."""
    return names[0] if len(names) == 1 else f"{', '.join(names[:-1])} and {names[-1]}"


def verdict_lines(case):
    """the case's verdicts, the seconds before the ratio, one for each comparator frozen for a headline
    case, or why there is none, and what the control arm saw; a case outside the headline set
    describes its fastest other tool instead, with no verdict."""
    judged = case["judged"]
    rivals = judged["rivals"]
    if judged["withheld"] or not rivals:
        lines = [f"No verdict: {judged['reason']}."]
        frozen_here = judged["comparators"]
        if judged["withheld"] and frozen_here:
            lines[0] += (f" {listed(frozen_here)} {'was the frozen comparator' if len(frozen_here) == 1 else 'were the frozen comparators'}.")
    else:
        lines = []
        for rival, reason in rivals.items():
            if reason is not None:
                lines.append(f"No verdict: {reason}.")
                continue
            comparison = judged["comparisons"][rival]
            chosen = ("the fastest other tool that passed every run" if not judged["headline"]
                      else "the comparator frozen before these runs" if len(rivals) == 1 else "a comparator frozen before these runs")
            compared = (f"fetchloom {duration(case['summaries'][ab.BASE]['median'])} against {duration(case['summaries'][rival]['median'])} "
                        f"for {rival}, {chosen}; {rival}'s time over fetchloom's is {comparison['median_ratio']:.2f}, "
                        f"{'bootstrap spread' if comparison.get('described') else 'interval'} {interval_text(comparison)}")
            lines.append(f"Verdict (headline, {percent_text(comparison['level'])} interval): {compared}: {comparison['word']}." if judged["headline"]
                         else f"Described only, no verdict: {compared}.")
    control = judged["control"]
    if control is not None and control["interval"] is not None:
        noise = "" if case["profile"] in GATED else ", on this lossy link the network's own randomness"
        lines.append(f"The control arm, fetchloom again, came to {control['median_ratio']:.2f}, 95% interval {interval_text(control)}{noise}.")
    return lines


def live_section(service, measured):
    """a live service's heading, table of both clients with the other's time over fetchloom's, and
    its card."""
    judged = measured["judged"]
    lines = [f"### {service}\n", "| tool | median | range | vs fetchloom | paired rounds | CPU | largest process | disk use | requests | failed |",
             "|---|---:|---|---:|---:|---:|---:|---:|---:|---:|"]
    for name, entry in measured["summaries"].items():
        pairs = judged["comparisons"].get(name, {}).get("pairs", "")
        lines.append(f"| {shown_name(name)} | {duration(entry['median'])} | {span(entry['low'], entry['high'])} | {ratio_cell(name, judged)} | {pairs} | {duration(entry['cpu'])} | {byte_size(entry['largest'])} | {byte_size(entry['disk'])} | n/a | {entry['failures']}/{entry['rounds']} |")
    return lines + ["", card_picture(f"live-{service}", service)]


def render(results, repo):
    """the svg cards in docs/assets/bench and docs/dev/performance/benchmarks.md from every whole run
    under results; ValueError, before any card already there goes, for results that do not read as one."""
    rows, metas = load_results(results)
    cases, services = group_cases(rows, metas)
    markdown = page(rows, metas, cases, services)
    charts = repo / "docs" / "assets" / "bench"
    draw(charts, cases, services)
    output = repo / "docs" / "dev" / "performance" / "benchmarks.md"
    output.write_text(markdown)
    print(f"wrote {output} and {charts}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("results", type=Path)
    parser.add_argument("--comparators", action="store_true",
                        help="print, as json for run.py --comparators, the comparator each headline case of these pilot results freezes")
    args = parser.parse_args()
    # the bench machine seals its results; this catches a folder that was never sealed, or a home it could not name
    remaining = private.leaks(args.results.resolve())
    if remaining:
        raise SystemExit("these results name a machine; seal them on the machine that ran them:\n" + "\n".join(remaining[:20]))
    if args.comparators:
        rows, _ = load_results(args.results.resolve())
        print(json.dumps(pick(rows), indent=2, sort_keys=True))
        return
    render(args.results.resolve(), Path(__file__).resolve().parent.parent)


if __name__ == "__main__":
    main()
