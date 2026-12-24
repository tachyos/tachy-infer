"""Read-only observer. No model requests, address options or remote writes."""
import argparse
import http.client
import ipaddress
import json
import os
import signal
import stat
import sys
import tempfile
import time
from pathlib import Path

from observation import (ENGINE, ID, MAX_INPUT, MAX_INT, MAX_OUTPUT, Reject,
                         bench, require, snapshot)
from vllm_metrics import frame, window

MS = 1_000_000
EXPECTED = (OSError, http.client.HTTPException, Reject)


class Parser(argparse.ArgumentParser):
    def error(self, message):
        # argparse errors may include paths, aliases or arbitrary arguments.
        self.exit(2, "Invalid observer arguments. See --help.\n")


def options(argv):
    p = Parser(allow_abbrev=False, description=__doc__)
    for name in ("cluster", "domain", "node", "instance", "model"):
        p.add_argument("--" + name, required=True)
    p.add_argument("--model-name", help="Exact local model_name / model_id. Defaults to --model.")
    p.add_argument("--generation", required=True, type=int)
    p.add_argument("--gpus", required=True, type=int, help="Devices assigned to this engine")
    p.add_argument("--engine", required=True, help="Decimal engine index")
    modes = p.add_mutually_exclusive_group(required=True)
    modes.add_argument("--live", action="store_true", help="GET 127.0.0.1:8000/metrics only")
    modes.add_argument("--frames", nargs=2, type=Path, metavar=("FIRST", "LAST"))
    modes.add_argument("--bench", type=Path, help="A single vLLM bench serve result")
    p.add_argument("--interval", type=int, help="Live seconds between observations (default 2)")
    p.add_argument("--watch", action="store_true", help="Repeat in the foreground until interrupted")
    p.add_argument("--start-ms", type=int, help="Unix milliseconds of the first saved scrape")
    p.add_argument("--end-ms", type=int, help="Unix milliseconds of the last scrape or bench end")
    p.add_argument("--output", type=Path, help="Replace one local snapshot atomically")
    keys = [a.partition("=")[0] for a in argv if a.startswith("--")]
    if len(keys) != len(set(keys)):
        p.error("duplicate")
    args = p.parse_args(argv)
    identity = {k: vars(args)[k] for k in ("cluster", "domain", "node", "instance",
                                          "model", "generation", "engine", "gpus")}
    for key in ("cluster", "domain", "node", "instance", "model"):
        value = identity[key]
        if not ID.fullmatch(value):
            p.error("identifier")
        try:
            ipaddress.ip_address(value)
        except ValueError:
            continue
        p.error("address")
    if not (ENGINE.fullmatch(args.engine) and int(args.engine) <= 65535
            and 1 <= args.gpus <= 65535 and 1 <= args.generation <= MAX_INT):
        p.error("identity")
    if args.model_name is None:
        args.model_name = args.model
    if not (1 <= len(args.model_name) <= 1024 and args.model_name.isprintable()):
        p.error("model")
    if args.live:
        if args.start_ms is not None or args.end_ms is not None:
            p.error("live")
        if args.interval is None:
            args.interval = 2
        if not 1 <= args.interval < 300:
            p.error("interval")
    elif (args.watch or args.interval is not None or args.end_ms is None
          or bool(args.frames) != (args.start_ms is not None)):
        p.error("offline")
    files = list(args.frames or [args.bench]) if not args.live else []
    if args.output:
        files.append(args.output)
    try:
        if len({x.resolve() for x in files}) != len(files):
            p.error("same path")
        existing = [x for x in files if x.exists()]
        for i, a in enumerate(existing):
            if any(a.samefile(b) for b in existing[:i]):
                p.error("same file")
    except (OSError, RuntimeError):
        p.error("path")
    return args, identity


def read_file(path):
    fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
    with os.fdopen(fd, "rb") as f:
        before = os.fstat(fd)
        require(stat.S_ISREG(before.st_mode) and before.st_size <= MAX_INPUT)
        body = f.read(MAX_INPUT + 1)
        after = os.fstat(fd)
        require(len(body) == before.st_size == after.st_size
                and before.st_mtime_ns == after.st_mtime_ns, "inconsistent")
        return body


def scrape():
    # The standard HTTP client follows no redirects, cookies, proxies or
    # authentication configuration. Never read or report response details.
    client = http.client.HTTPConnection("127.0.0.1", 8000, timeout=2)
    try:
        client.request("GET", "/metrics", headers={
            "Accept": "text/plain; version=0.0.4",
            "Accept-Encoding": "identity", "Connection": "close",
        })
        response = client.getresponse()
        require(response.status == 200, "unavailable")
        require(response.getheader("Content-Type")
                and response.headers.get_content_type() == "text/plain")
        require(response.getheader("Content-Encoding", "identity").lower() == "identity")
        expected = response.length
        require(expected is None or 0 < expected <= MAX_INPUT)
        body = response.read(MAX_INPUT + 1)
        require(len(body) <= MAX_INPUT and (expected is None or expected == len(body)))
        return body
    finally:
        client.close()


def emit(path, obj):
    data = (json.dumps(obj, separators=(",", ":"), allow_nan=False) + "\n").encode()
    require(len(data) <= MAX_OUTPUT)
    if path is None:
        sys.stdout.buffer.write(data)
        sys.stdout.buffer.flush()
        return
    if path.is_symlink() or (path.exists() and not path.is_file()):
        raise OSError
    fd, tmp = tempfile.mkstemp(prefix=".observe-", dir=path.parent)
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(data)
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, path)
    finally:
        Path(tmp).unlink(missing_ok=True)


def _observation(args):
    data = scrape()
    tick, wall = time.monotonic_ns(), time.time_ns()
    return tick, wall, frame(data, args.model_name, args.engine)


def live(args, identity):
    previous = None
    while True:
        try:
            if previous is None:
                previous = _observation(args)
            wait = args.interval - (time.monotonic_ns() - previous[0]) / 1e9
            time.sleep(max(0, wait))
            current = _observation(args)
            span = (current[0] - previous[0]) // MS
            elapsed = (current[1] - previous[1]) // MS
            require(1000 <= span <= 300_000 and abs(span - elapsed) <= 50, "window")
            end = current[1] // MS
            start = end - span
            values = window(previous[2], current[2], start)
            item = snapshot(identity, "prometheus", start, end, values)
            previous = current
        except EXPECTED as exc:
            previous = None
            code = str(exc) if isinstance(exc, Reject) else "unavailable"
            item = snapshot(identity, "prometheus", 0, 0, error=code)
            # Order failed live attempts against successful windows. A failure
            # never supplies an interval or a replacement observation.
            stamp = time.time_ns() // MS
            require(0 < stamp <= MAX_INT, "window")
            item["observed_at_ms"] = stamp
        yield item
        if not args.watch:
            return
        if previous is None:
            time.sleep(args.interval)


def offline(args, identity):
    source = "prometheus_file" if args.frames else "bench_serve"
    try:
        end = args.end_ms
        require(0 < end <= time.time_ns() // MS, "window")
        if args.frames:
            start = args.start_ms
            require(0 < start and 1000 <= end - start <= 300_000, "window")
            first, last = (frame(read_file(path), args.model_name, args.engine)
                           for path in args.frames)
            values = window(first, last, start)
        else:
            span, values = bench(read_file(args.bench), args.model_name)
            start = end - span
        return snapshot(identity, source, start, end, values)
    except EXPECTED as exc:
        code = str(exc) if isinstance(exc, Reject) else "unavailable"
        return snapshot(identity, source, 0, 0, error=code)


def main(argv):
    def stop(*_):
        raise KeyboardInterrupt

    args, identity = options(argv)
    signal.signal(signal.SIGTERM, stop)
    try:
        items = live(args, identity) if args.live else (offline(args, identity),)
        for item in items:
            emit(args.output, item)
            if not args.watch:
                return int(item["error"] is not None)
    except KeyboardInterrupt:
        return 130
    except (OSError, Reject):
        print("Snapshot output unavailable.", file=sys.stderr)
        return 2
