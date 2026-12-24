"""Bounded projection of vLLM V1 Prometheus classic text. No generic exporter."""
import math
import re
from fractions import Fraction

from observation import (MAX_INPUT, MAX_INT, PERCENTILES, Reject, count,
                         metrics, number, require, rounded)

PREFIX = "vllm:"
OUTPUT = PREFIX + "generation_tokens_total"
FINISHED = PREFIX + "request_success_total"
BOOT = "process_start_time_seconds"
CREATED = PREFIX + "generation_tokens_created"
GAUGES = {PREFIX + "num_requests_running": "running",
          PREFIX + "num_requests_waiting": "waiting",
          PREFIX + "kv_cache_usage_perc": "kv_usage"}
CACHE = {PREFIX + tier + "prefix_cache_" + key + "_total": dest + key
         for key in ("hits", "queries")
         for tier, dest in (("", "prefix_"), ("external_", "external_"))}
HIST = {PREFIX + "time_to_first_token_seconds": "ttft_ms",
        PREFIX + "request_time_per_output_token_seconds": "tpot_ms",
        PREFIX + "request_queue_time_seconds": "queue_ms"}
COUNTERS = {OUTPUT: "output_tokens", **CACHE}
MARKERS = {BOOT, CREATED}
TYPES = {**dict.fromkeys([*COUNTERS, FINISHED], "counter"),
         **dict.fromkeys([*GAUGES, *MARKERS], "gauge"),
         **dict.fromkeys(HIST, "histogram")}
SERIES = set(TYPES) | {h + s for h in HIST for s in ("_bucket", "_count", "_sum")}
REASONS = {"stop", "length", "abort", "error", "repetition"}
METRIC = re.compile(r"[a-zA-Z_:][a-zA-Z0-9_:]*")
LABEL = re.compile(r'[ \t]*([A-Za-z_][A-Za-z0-9_]*)[ \t]*=[ \t]*"((?:[^"\\]|\\["\\n])*)"[ \t]*')


def _sample(line, pos):
    labels = {}
    if line[pos:pos + 1] == "{":
        pos += 1
        while True:
            match = LABEL.match(line, pos)
            require(match and len(labels) < 12)
            key, text = match.groups()
            require(key not in labels, "series")
            labels[key] = re.sub(r'\\(.)', lambda m: "\n" if m[1] == "n" else m[1], text)
            pos = match.end()
            if line[pos:pos + 1] == "}":
                pos += 1
                break
            require(line[pos:pos + 1] == ",")
            pos += 1
    require(pos < len(line) and line[pos] in " \t")
    # The scrape clock owns this observation. Do not ignore embedded timestamps.
    return labels, number(line[pos:].strip())


def frame(data, model, engine):
    require(0 < len(data) <= MAX_INPUT)
    seen_types = set()
    values = {}
    other = False
    try:
        text = data.decode("utf-8")
    except UnicodeError:
        raise Reject("format") from None
    for raw in text.split("\n"):
        line = raw.strip()
        if line.startswith("# TYPE "):
            fields = line.split()
            if len(fields) >= 3 and fields[2] in TYPES:
                key = fields[2]
                require(key not in seen_types and len(fields) == 4 and fields[3] == TYPES[key])
                seen_types.add(key)
            continue
        if not line.startswith((PREFIX, BOOT)):
            continue
        match = METRIC.match(line)
        name = match[0]
        if name not in SERIES:
            continue
        require(len(line) <= 16_384 and name not in HIST)
        labels, value = _sample(line, match.end())
        if name != BOOT:
            require("model_name" in labels and "engine" in labels, "identity")
            if labels.pop("model_name") != model or labels.pop("engine") != engine:
                other |= name == OUTPUT
                continue
        key = (name, None)
        if name == FINISHED:
            reason = labels.pop("finished_reason", None)
            require(reason in REASONS, "series")
            key = (name, reason)
        elif name.endswith("_bucket"):
            upper = labels.pop("le", "")
            if upper != "+Inf":
                upper = number(upper)
                require(0 < upper <= MAX_INT // 1000)
            key = (name, upper)
        require(not labels and key not in values and len(values) < 640, "series")
        if name in MARKERS:
            require(0 < value <= MAX_INT, "window")
        elif name == PREFIX + "kv_cache_usage_perc":
            require(0 <= value <= 1, "inconsistent")
        elif name.endswith("_sum"):
            require(value <= MAX_INT)
        else:
            value = count(value)
        values[key] = value
    require((OUTPUT, None) in values, "identity" if other else "missing")
    require(any((name, None) in values for name in MARKERS), "missing")
    for tier in ("prefix_", "external_"):
        pair = [values.get((name, None)) for name, dest in CACHE.items() if dest.startswith(tier)]
        require((pair[0] is None) == (pair[1] is None), "missing")
        if pair[0] is not None:
            require(pair[0] <= pair[1], "inconsistent")
    for name in HIST:
        _buckets(values, name)
    return values


def _buckets(values, name, initial_sum=0):
    """Validate both cumulative endpoints and the per-window distribution."""
    rows = {le: n for (metric, le), n in values.items() if metric == name + "_bucket"}
    size = values.get((name + "_count", None))
    if not rows and size is None and (name + "_sum", None) not in values:
        return []
    require(2 <= len(rows) <= 256 and "+Inf" in rows and size is not None, "missing")
    require(rows.pop("+Inf") == size, "inconsistent")
    ordered = sorted(rows.items())
    previous = left = lower = upper = 0
    for right, n in ordered:
        require(previous <= n <= size, "inconsistent")
        lower += (n - previous) * left
        upper += (n - previous) * right
        left, previous = right, n
    total = values.get((name + "_sum", None))
    if total is not None:
        tail = size - previous
        lower += tail * left
        # Nonnegative binary64 sums. Budget half a final-accumulator ULP
        # per addition plus rounding of the scraped endpoints and boundaries.
        # For a difference the scale is the cumulative sum, not the delta.
        ulp = Fraction(math.ulp(float(initial_sum + total)))
        tolerance = ulp * (size + 4) / 2
        require(lower <= total + tolerance and (tail or total <= upper + tolerance),
                "inconsistent")
    return ordered


def percentiles(delta, name, initial_sum):
    # Classic histogram linear interpolation. No estimate if a tail lies
    # in the unbounded bucket. Clamping that tail can conceal a slow request.
    buckets = _buckets(delta, name, initial_sum)
    n = delta.get((name + "_count", None))
    result = []
    for p in PERCENTILES:
        value = None
        if n:
            rank = Fraction(n * p, 100)
            left = prev = 0
            for upper, total in buckets:
                if total >= rank:
                    seconds = left + (upper - left) * (rank - prev) / (total - prev)
                    value = rounded(seconds * 1000)
                    break
                left, prev = upper, total
        result.append(value)
    return result


def window(first, last, start_ms):
    """All selected series must have identical keys across the two observations."""
    require(first.keys() == last.keys(), "series")
    result = metrics()
    delta = {}
    for key, value in last.items():
        name, _ = key
        if name in MARKERS:
            require(value == first[key], "restart")
            require(1000 * value <= start_ms, "window")
        elif name in GAUGES:
            result[GAUGES[name]] = rounded(value, 1_000_000) if name.endswith("_perc") else value
        else:
            require(value >= first[key], "restart")
            delta[key] = value - first[key]
    for name, dest in COUNTERS.items():
        result[dest] = delta.get((name, None))
    for tier in ("prefix_", "external_"):
        hits, queries = result[tier + "hits"], result[tier + "queries"]
        require(hits is None or hits <= queries, "inconsistent")
    # Count only explicitly observed finish reasons. No unlabelled totals or
    # implicit zero for missing stop/length or abort/error series.
    for field, pair in (("requests", ("stop", "length")), ("failed", ("abort", "error"))):
        if all((FINISHED, reason) in delta for reason in pair):
            total = sum(delta[FINISHED, reason] for reason in pair)
            if field == "failed":
                total += delta.get((FINISHED, "repetition"), 0)
            result[field] = count(total)
    for name, dest in HIST.items():
        if (name + "_count", None) in delta:
            result[dest] = percentiles(delta, name, first.get((name + "_sum", None), 0))
    return result
