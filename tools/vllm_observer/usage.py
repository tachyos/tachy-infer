"""Join private final rank callbacks for a single text-only prefill pass.

Called off the serving path. Only the engine can report what it consumed and
which logical positions it actually evaluated. No metadata cache, SDK access,
request text, token IDs, prompt hashes or implicit counters from /metrics.
"""

import ipaddress
import json
import re
import sys

if __name__ == "__main__" and sys.flags.isolated:
    from pathlib import Path

    sys.path.insert(0, str(Path(__file__).resolve().parent))

from observation import ID, MAX_INT, Reject, require

LIMIT = 128 * 1024
SCOPE = "cluster domain generation tenant project run attempt instance deployment layout model"
PREFIX = "input block local_end candidate_end private_from"


def _object(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs))
    return result


def _fields(obj, keys):
    require(type(obj) is dict and set(obj) == set(keys.split()))


def _int(n, low=0, high=MAX_INT):
    require(type(n) is int and low <= n <= high)


def _id(value):
    require(type(value) is str and ID.fullmatch(value))
    try:
        ipaddress.ip_address(value)
    except ValueError:
        return
    raise Reject("identity")


def _header(header):
    _fields(header, "scope prefix width")
    scope, p = header["scope"], header["prefix"]
    _fields(scope, SCOPE)
    _fields(p, PREFIX)
    _int(header["width"], 1, 32)
    for key, value in scope.items():
        if key in ("generation", "attempt", "deployment"):
            _int(value, 1)
        elif key == "layout":
            require(type(value) is str and re.fullmatch("[0-9a-f]{64}", value))
        else:
            _id(value)
    for n in p.values():
        _int(n, 0, 1_048_576)
    end, block, local = p["input"], p["block"], p["local_end"]
    require(block > 0 and local < end and local % block == 0)
    require(local <= p["candidate_end"] <= end and local <= p["private_from"] <= end)


def _ranges(frame, prefix):
    # Independent usage and skipped endpoints plus positions actually evaluated.
    # Neither the candidate nor transfer byte counts establish any of the three.
    local = prefix["local_end"]
    limit = min(prefix["candidate_end"], prefix["private_from"], prefix["input"] - 1)
    consumed, skipped = frame["consumed_end"], frame["skipped_end"]
    _int(consumed, local, limit)
    require(consumed % prefix["block"] == 0)
    _int(skipped, local, consumed)
    chunks = frame["chunks"]
    require(type(chunks) is list and 1 <= len(chunks) <= 2048)
    cursor, work = skipped, 0
    for part in chunks:
        require(type(part) is list and len(part) == 2)
        start, end = part
        _int(start, cursor, cursor)
        _int(end, start + 1, prefix["input"])
        cursor = end
        work += end - start
    require(cursor == prefix["input"], "missing")
    return {
        "rank": frame["rank"],
        "external_consumed": consumed - local,
        "external_skipped": skipped - local,
        "prefill": work,
    }


def _row(frame, header):
    require(type(frame) is dict)
    ranged = frame.get("source") == "framework_rank_ranges"
    require(ranged or frame.get("source") == "framework_rank_final")
    keys = "source scope prefix observed_at_ms environment process"
    _fields(frame, keys + (" rank consumed_end skipped_end chunks" if ranged else " counts"))
    # Recheck scalar types before Python's True == 1 can match a scope.
    _header({"scope": frame["scope"], "prefix": frame["prefix"], "width": header["width"]})
    require(frame["scope"] == header["scope"] and frame["prefix"] == header["prefix"], "identity")
    row = {k: frame[k] for k in ("observed_at_ms", "environment", "process")}
    if ranged:
        row["counts"] = _ranges(frame, header["prefix"])
        row["forward"] = {k: frame[k] for k in ("consumed_end", "skipped_end", "chunks")}
    else:
        row["counts"] = frame["counts"]
    for k in ("observed_at_ms", "environment", "process"):
        _int(row[k], 1)
    p, counts = header["prefix"], row["counts"]
    _fields(counts, "rank external_consumed external_skipped prefill")
    _int(counts["rank"], 0, header["width"] - 1)
    used, skip, work = (counts[k] for k in ("external_consumed", "external_skipped", "prefill"))
    available = min(p["input"] - 1, p["candidate_end"], p["private_from"]) - p["local_end"]
    _int(used, 0, available)
    require(used % p["block"] == 0)
    if skip is not None:
        _int(skip, 0, used)
    if work is not None:
        _int(work, 0, p["input"] - p["local_end"])
        require(skip is None or work + skip + p["local_end"] == p["input"], "inconsistent")
    return row


def collect(header, frames):
    """Independent attempt identity and rank count come from the caller."""
    _header(header)
    ranks = {}
    for frame in frames:
        row = _row(frame, header)
        rank = row["counts"]["rank"]
        require(rank not in ranks, "inconsistent")
        ranks[rank] = row
    require(len(ranks) == header["width"], "missing")
    for field in ("external_consumed", "external_skipped", "prefill"):
        seen = {r["counts"][field] for r in ranks.values()} - {None}
        require(len(seen) <= 1, "inconsistent")
    return {
        "source": "infer_rank_final",
        "scope": header["scope"],
        "prefix": header["prefix"],
        "ranks": [ranks[i] for i in range(header["width"])],
    }


def capture(data):
    require(len(data) <= LIMIT)
    lines = data.decode("utf-8").splitlines()
    require(2 <= len(lines) <= 33)
    header, *frames = [json.loads(line, object_pairs_hook=_object) for line in lines]
    return collect(header, frames)


if __name__ == "__main__":
    try:
        print(
            json.dumps(
                capture(sys.stdin.buffer.read(LIMIT + 1)), allow_nan=False, separators=(",", ":")
            )
        )
    except (ValueError, OSError, RecursionError, OverflowError):
        print("consumption observation rejected", file=sys.stderr)
        sys.exit(2)
