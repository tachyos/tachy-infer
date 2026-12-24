"""One deployment, one engine and one interval. No authority or prompt data."""
import json
import re
from decimal import Decimal
from fractions import Fraction

MAX_INT = 2**53 - 1
MAX_INPUT = 4 * 1024 * 1024
MAX_OUTPUT = 4096
PERCENTILES = (50, 95, 99)
ID = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,63}")
ENGINE = re.compile(r"(?:0|[1-9][0-9]{0,4})")
NUMBER = re.compile(r"[+]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][+-]?[0-9]{1,3})?")
SCHEMA = "tachy.vllm.observation.v1"


class Reject(ValueError):
    """Static error codes only. Never propagate a path, label or input value."""


def require(condition, reason="format"):
    if not condition:
        raise Reject(reason)


def number(text):
    require(len(text) <= 64 and NUMBER.fullmatch(text))
    return Fraction(Decimal(text))


def count(value):
    require(type(value) in (int, Fraction) and value.denominator == 1)
    require(0 <= value <= MAX_INT)
    return int(value)


def rounded(value, scale=1000):
    """Round a nonnegative exact fraction once, half up."""
    require(0 <= value <= MAX_INT)
    return int(value * scale + Fraction(1, 2)) / scale


def metrics():
    return dict(output_tokens=None, output_tps=None, tps_per_gpu=None,
                requests=None, failed=None, running=None, waiting=None, kv_usage=None,
                prefix_queries=None, prefix_hits=None, external_queries=None,
                external_hits=None, ttft_ms=[None] * 3, tpot_ms=[None] * 3)


def snapshot(identity, source, start, end, values=None, error=None):
    if error is None:
        require(0 < start < end <= MAX_INT, "window")
        total = count(values["output_tokens"])
        rate = Fraction(1000 * total, end - start)
        values["output_tps"] = rounded(rate)
        values["tps_per_gpu"] = rounded(rate / identity["gpus"])
    else:
        start = end = 0
        values = None
    return dict(schema=SCHEMA, source=source, **identity,
                start_ms=start, end_ms=end, metrics=values, error=error)


def _object(pairs):
    obj = dict(pairs)
    require(len(obj) == len(pairs))
    return obj


def _required(doc, field):
    require(field in doc, "missing")
    return doc[field]


def _latency(doc, name, measurable):
    """bench serve percentiles are already in milliseconds."""
    result = []
    previous = 0
    for p in PERCENTILES:
        value = doc.get(f"p{p}_{name}_ms")
        if p == 50 and f"median_{name}_ms" in doc:
            median = doc[f"median_{name}_ms"]
            if value is not None and median is not None:
                # numpy median and percentile may differ in the last bit.
                require(type(value) is type(median) is Fraction)
                require(abs(value - median) <= max(1, value) * Fraction(1, 10**12),
                        "inconsistent")
            if value is None:
                value = median
        if value is not None:
            require(type(value) is Fraction)
            require(previous <= value <= MAX_INT, "inconsistent")
            previous = value
        # Non-streaming clients and empty cohorts may supply zero placeholders.
        result.append(rounded(value) if measurable and value else None)
    return result


def _client(doc, duration, completed):
    inputs = count(doc["total_input_tokens"]) if "total_input_tokens" in doc else None
    limit = doc.get("max_concurrency")
    if limit is not None:
        limit = count(limit)
        require(limit > 0)
    rate = doc.get("request_rate")
    if rate is not None and rate != "inf":
        require(type(rate) is Fraction and 0 < rate <= MAX_INT)
        rate = float(rate)
        require(rate > 0)  # Do not export an underflowed value as zero.

    goodput = doc.get("request_goodput")
    qualified = None
    if goodput is not None:
        require(type(goodput) is Fraction)
        observed = goodput * duration
        qualified = round(observed)
        # vLLM divides a count by the original seconds in binary64. Allow
        # division and serialization error, never a fraction of a request
        # hidden by a large relative tolerance. Zero must be explicit.
        tolerance = min(Fraction(qualified, 2**50), Fraction(1, 1_000_000))
        require(qualified <= completed and abs(observed - qualified) <= tolerance,
                "inconsistent")
    return dict(input_tokens=inputs, qualified_requests=qualified,
                max_concurrency=limit, request_rate=rate)


def bench(data, model):
    """Project the official single-object vLLM bench serve summary only."""
    require(0 < len(data) <= MAX_INPUT)
    try:
        doc = json.loads(data.decode("utf-8"), parse_int=number, parse_float=number,
                         parse_constant=number, object_pairs_hook=_object)
    except (UnicodeError, json.JSONDecodeError, RecursionError):
        raise Reject("format") from None
    require(type(doc) is dict)
    require(_required(doc, "model_id") == model, "identity")
    duration = _required(doc, "duration")
    require(type(duration) is Fraction and 0 < duration <= 86_400, "window")
    span = int(1000 * duration + Fraction(1, 2))
    require(span > 0, "window")
    completed = count(_required(doc, "completed"))
    output = count(_required(doc, "total_output_tokens"))
    require(completed or not output, "inconsistent")
    failed = count(doc["failed"]) if "failed" in doc else None
    if failed is not None:
        require(completed + failed <= MAX_INT, "inconsistent")
    if "output_lens" in doc:
        sizes = doc["output_lens"]
        require(type(sizes) is list and len(sizes) <= 100_000)
        require(sum(map(count, sizes)) == output, "inconsistent")
        require(sum(n > 0 for n in sizes) <= completed <= len(sizes), "inconsistent")
        if failed is not None:
            require(len(sizes) == completed + failed, "inconsistent")
    # Check optional client rates on the *original* timebase. The exchange
    # itself always uses the published, integer-millisecond interval.
    client = _client(doc, duration, completed)
    rates = {"output_throughput": output, "request_throughput": completed}
    if client["input_tokens"] is not None:
        rates["total_token_throughput"] = client["input_tokens"] + output
    for name, n in rates.items():
        if name in doc:
            value = doc[name]
            require(type(value) is Fraction)
            require(abs(value * duration - n) <= Fraction(max(1, n), 10**8), "inconsistent")
    result = metrics()
    result.update(output_tokens=output, requests=completed, failed=failed, client=client,
                  ttft_ms=_latency(doc, "ttft", output > 0),
                  # The exported summary alone must establish a multi-token cohort.
                  tpot_ms=_latency(doc, "tpot", output > completed))
    return span, result
