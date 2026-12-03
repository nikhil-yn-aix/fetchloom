"""compare fetchloom variants with matched rounds and exact sign-test intervals for the median."""
import argparse
from collections import defaultdict
import json
import math
from pathlib import Path
import random
from statistics import mean, median, stdev

BASE = "fetchloom"
METRICS = (("wall", "wall_seconds"), ("cpu", None), ("memory", "maxrss_bytes"),
           ("disk", "disk_bytes"), ("server_bytes", "bytes_served"), ("requests", "requests"))
RESAMPLES = 20000
MIN_PAIRS = 10
THRESHOLD = .03


def number(value):
    """the value if it is a finite int or float, else None; a bool is not a number here."""
    if not isinstance(value, (int, float)) or isinstance(value, bool):
        return None
    try:
        return value if math.isfinite(value) else None
    except OverflowError:
        return None


def value(row, key):
    """a row's metric as a finite number or None; key None means cpu time, user plus system."""
    if key is None:
        user, system = number(row.get("user_seconds")), number(row.get("sys_seconds"))
        return number(user + system) if user is not None and system is not None else None
    return number(row.get(key))


def exponent(value):
    """e to the value, or None for no value or an overflow."""
    if value is None:
        return None
    try:
        return math.exp(value)
    except OverflowError:
        return None


def quantile(values, q):
    """the q quantile of sorted values, interpolating between the two nearest."""
    position = (len(values) - 1) * q
    lower, upper = math.floor(position), math.ceil(position)
    return values[lower] + (values[upper] - values[lower]) * (position - lower)


def bootstrap(values, seed, resamples, level=.95):
    """a seeded percentile interval at this level for the median of values; None for no values. over
    about 10 values it undercovers, so it only describes the spread and never decides a verdict."""
    if not values:
        return None
    if min(values) == max(values):
        return [values[0], values[0]]
    rng = random.Random(seed)
    samples = sorted(median(rng.choices(values, k=len(values))) for _ in range(resamples))
    return [quantile(samples, (1 - level) / 2), quantile(samples, (1 + level) / 2)]


def sign_interval(values, level=.95):
    """the exact distribution-free interval for the median of values: the sign test's, read from the ordered
    values. it runs from the k-th smallest to the k-th largest, with k the largest rank whose lower tail is
    at most (1 - level) / 2. that tail is the chance that a Binomial(n, 1/2) count is at most k - 1. when
    the values are independent draws, the interval covers the true median at least `level` of the time. it
    is None when n is too small to reach the level, never a narrower interval."""
    ordered = sorted(values)
    n = len(ordered)
    rank = sign_rank(n, level)
    return [ordered[rank - 1], ordered[n - rank]] if rank else None


def sign_rank(n, level=.95):
    """the largest k whose lower tail is at most (1 - level) / 2, where the tail is the chance that a
    Binomial(n, 1/2) count is at most k - 1. it is 0 when no rank qualifies, which means n is too small to
    reach the level."""
    rank, below = 0, 0
    for position in range((n + 1) // 2):
        below += math.comb(n, position)
        if below / 2 ** n > (1 - level) / 2:
            break
        rank = position + 1
    return rank


def paired(base, other, key="wall_seconds", *, level=.95, seed, resamples=RESAMPLES):
    """other's runs over base's, rounds matched by number and both passed. it gives the number of pairs, the
    median ratio and its exact sign-test interval at this level, None when the pairs are too few for one.
    for description only, it adds a paired percentile bootstrap 95% spread. the median ratio is None
    without a positive pair."""
    pairs = [(value(base[n], key), value(other[n], key)) for n in sorted(base.keys() & other.keys())
             if base[n].get("status") == other[n].get("status") == "passed"]
    logs = [math.log(b) - math.log(a) for a, b in pairs if a is not None and b is not None and a > 0 and b > 0]
    interval, spread = sign_interval(logs, level), bootstrap(logs, seed, resamples)
    return dict(pairs=len(logs), level=level, seed=seed, median_ratio=exponent(median(logs)) if logs else None,
                interval=[exponent(bound) for bound in interval] if interval else None,
                spread=[exponent(bound) for bound in spread] if spread else None)


def summarize(pairs, metric, *, seed, resamples, threshold, min_pairs, complete, failed):
    """one metric over the paired runs: the median log ratio of variant over plain, its exact 95%
    interval and a decision. a win needs the whole interval below 1 - threshold; the bootstrap spread
    is kept for description."""
    values = [(value(a, metric), value(b, metric)) for a, b in pairs]
    available = [(a, b) for a, b in values if a is not None and b is not None]
    logs = [math.log(b) - math.log(a) for a, b in available if a > 0 and b > 0]
    center = median(logs) if logs else None
    log_interval = sign_interval(logs)
    interval = [exponent(bound) for bound in log_interval] if log_interval is not None else None
    if interval is not None and None in interval:
        interval = None
    log_spread = bootstrap(logs, seed, resamples)
    spread = [exponent(bound) for bound in log_spread] if log_spread is not None else None
    missing, nonpositive = len(pairs) - len(available), len(available) - len(logs)
    if failed:
        decision = "failed"
    elif not complete or missing or nonpositive:
        decision = "incomplete"
    elif len(logs) < min_pairs or interval is None:
        decision = "insufficient"
    elif interval[1] < 1 - threshold:
        decision = "win"
    else:
        decision = "not established"
    plain = [a for a, _ in available]
    average = mean(plain) if plain else None
    return dict(n_available_pairs=len(available), n_log_pairs=len(logs),
                missing_metric_pairs=missing, nonpositive_pairs=nonpositive,
                log_ratio_median=center,
                log_ratio_robust_sd=1.4826 * median(abs(x - center) for x in logs) if logs else None,
                median_ratio=exponent(center), interval_95_log_ratio=log_interval,
                interval_95_median_ratio=interval, bootstrap_spread_95_log_ratio=log_spread,
                bootstrap_spread_95_median_ratio=spread, bootstrap_seed=seed,
                plain_median=median(plain) if plain else None,
                plain_cv=stdev(plain) / average if len(plain) > 1 and average > 0 else None,
                wins=dict(plain=sum(a < b for a, b in available),
                          variant=sum(b < a for a, b in available), ties=sum(a == b for a, b in available)),
                decision=decision)


def compare(rows, *, threshold=THRESHOLD, resamples=RESAMPLES, seed=1729, min_pairs=MIN_PAIRS):
    """each fetchloom variant against plain fetchloom, per case, with runs paired by round.
    ValueError for a bad setting or round, a round measured twice, or a case under mixed conditions."""
    if number(threshold) is None or not 0 <= threshold < 1:
        raise ValueError("threshold must be a finite fraction from 0 up to 1")
    if not isinstance(resamples, int) or isinstance(resamples, bool) or resamples < 1:
        raise ValueError("resamples must be a positive integer")
    if not isinstance(min_pairs, int) or isinstance(min_pairs, bool) or min_pairs < 2:
        raise ValueError("min-pairs must be an integer of at least 2")
    cases = defaultdict(lambda: defaultdict(dict))
    conditions = {}
    for row in rows:
        tool = row.get("tool", "")
        if row.get("warmup") or not (tool == BASE or tool.startswith(BASE + "+")):
            continue
        key = (row["filesystem"], row["profile"], row["scenario"])
        round_number = row["round"]
        if not isinstance(round_number, int) or isinstance(round_number, bool) or round_number < 1:
            raise ValueError(f"invalid measured round for {key}/{tool}: {round_number!r}")
        condition = (row.get("quick"), row.get("count"), row.get("file_size"), row.get("cpu_affinity"))
        if key in conditions and conditions[key] != condition:
            raise ValueError(f"mixed benchmark conditions for {key}")
        conditions[key] = condition
        if round_number in cases[key][tool]:
            raise ValueError(f"duplicate measured round for {key}/{tool}/{round_number}")
        cases[key][tool][round_number] = row
    results = []
    for key in sorted(cases):
        tools = cases[key]
        base = tools.get(BASE, {})
        for name in sorted(t for t in tools if t != BASE):
            runs = tools[name]
            failed = {side: sum(r["status"] != "passed" for r in side_runs.values())
                      for side, side_runs in (("base", base), ("variant", runs))}
            unmatched = dict(base=sorted(base.keys() - runs.keys()), variant=sorted(runs.keys() - base.keys()))
            paired = [(base[n], runs[n]) for n in sorted(base.keys() & runs.keys())
                      if base[n]["status"] == runs[n]["status"] == "passed"]
            case = "/".join(key)
            metrics = {label: summarize(paired, metric, seed=f"{seed}/{case}/{name}/{label}",
                                       resamples=resamples, threshold=threshold, min_pairs=min_pairs,
                                       complete=bool(base) and base.keys() == runs.keys(), failed=any(failed.values()))
                       for label, metric in METRICS}
            results.append(dict(case=case, variant=name, rounds=len(paired),
                                wins=metrics["wall"]["wins"]["variant"], failed=failed, unmatched=unmatched,
                                ratios={label: result["median_ratio"] for label, result in metrics.items()},
                                metrics=metrics, threshold=threshold, min_pairs=min_pairs, resamples=resamples))
    return results


def table(results, threshold=THRESHOLD, min_pairs=MIN_PAIRS):
    """the results as a markdown table, ending with what a win requires."""
    lines = ["case | variant | metric | log median | ratio | 95% ratio interval | wins/n | ties | n log | missing/nonpositive | decision | failed (base/variant) | unmatched (base/variant)",
             "--- | --- | --- | ---: | ---: | --- | ---: | ---: | ---: | ---: | --- | ---: | ---:"]

    def cell(value):
        return f"{value:.6f}" if value is not None else "-"
    for result in results:
        for label, _ in METRICS:
            metric = result["metrics"][label]
            bounds = metric["interval_95_median_ratio"]
            interval = f"[{cell(bounds[0])}, {cell(bounds[1])}]" if bounds is not None else "-"
            lines.append(" | ".join([result["case"], result["variant"], label,
                                     cell(metric["log_ratio_median"]), cell(metric["median_ratio"]), interval,
                                     f"{metric['wins']['variant']}/{metric['n_available_pairs']}",
                                     str(metric["wins"]["ties"]), str(metric["n_log_pairs"]),
                                     f"{metric['missing_metric_pairs']}/{metric['nonpositive_pairs']}", metric["decision"],
                                     f"{result['failed']['base']}/{result['failed']['variant']}",
                                     f"{len(result['unmatched']['base'])}/{len(result['unmatched']['variant'])}"]))
    lines.append("\nratios are exp(median(ln(variant) - ln(plain))) for positive complete pairs matched by round. "
                 "intervals are exact distribution-free 95% intervals for the median, from order statistics (the sign test's), and need at "
                 "least 6 pairs; wins/n also include finite nonpositive pairs.")
    policies = {(r["threshold"], r["min_pairs"]) for r in results} or {(threshold, min_pairs)}
    for effect, minimum in sorted(policies):
        lines.append(f"win requires interval upper < {1 - effect:.4f} (1.00 minus {100 * effect:g}%), "
                     f"at least {minimum} log pairs, and no failures, unmatched rounds or excluded metric pairs. "
                     "an interval covers the true median at least 95% of the time when the rounds are independent draws; it "
                     "does not establish power or correct for testing many variants.")
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("results", type=Path, help="a lab output folder holding runs.jsonl")
    parser.add_argument("--threshold", type=float, default=THRESHOLD, help="required fractional gain, default .03")
    parser.add_argument("--resamples", type=int, default=RESAMPLES, help="bootstrap resamples for the descriptive spread")
    parser.add_argument("--seed", type=int, default=1729, help="seed of the descriptive bootstrap spread, independent of run order")
    parser.add_argument("--min-pairs", type=int, default=MIN_PAIRS)
    parser.add_argument("--json", type=Path, help="also write complete statistics and analysis settings")
    args = parser.parse_args()
    try:
        rows = [json.loads(line) for line in (args.results / "runs.jsonl").read_text().splitlines() if line.strip()]
        results = compare(rows, threshold=args.threshold, resamples=args.resamples, seed=args.seed, min_pairs=args.min_pairs)
    except (OSError, ValueError, KeyError) as error:
        parser.error(str(error))
    print(table(results, args.threshold, args.min_pairs))
    if args.json:
        args.json.write_text(json.dumps(dict(schema_version=1, threshold=args.threshold, resamples=args.resamples,
                                           seed=args.seed, min_pairs=args.min_pairs, results=results),
                                       indent=2, allow_nan=False) + "\n")


if __name__ == "__main__":
    main()
