"""Run the actual CLI on saved data. Loopback HTTP uses a memory socket only."""
from contextlib import redirect_stderr
from io import BytesIO, StringIO
import json
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import collector
from observation import MAX_INPUT, Reject
from test_observation import CLOCK, client, example, histogram, minimal, stream

HERE = Path(__file__).resolve().parent
ARGS = ["--cluster", "c1", "--domain", "kv1", "--node", "gpu1", "--instance", "G1",
        "--model", "m1", "--model-name", "internal/served", "--generation", "7",
        "--engine", "0", "--gpus", "8"]
OFFLINE = ["--frames", "first", "last", "--start-ms", str(CLOCK), "--end-ms", str(CLOCK + 2000)]
BENCH = ["--bench", "result", "--end-ms", str(CLOCK + 2000)]


class OfflineTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.directory = Path(tmp.name)
        (self.directory / "first").write_bytes(example(False))
        (self.directory / "last").write_bytes(example(True))
        (self.directory / "result").write_bytes(client())

    def cli(self, args, status):
        p = subprocess.run([sys.executable, "-IB", str(HERE)] + ARGS + args,
                           cwd=self.directory, capture_output=True, timeout=10)
        self.assertEqual(p.returncode, status, p.stderr)
        for marker in [b"internal", b"PRIVATE", str(self.directory).encode(), b"Traceback"]:
            self.assertNotIn(marker, p.stdout + p.stderr)
        self.assertLessEqual(len(p.stdout), 4096)
        return p.stdout

    def test_sources_stay_distinct(self):
        engine = json.loads(self.cli(OFFLINE, 0))
        bench = json.loads(self.cli(BENCH, 0))
        self.assertEqual(engine["source"], "prometheus_file")
        self.assertEqual(bench["source"], "bench_serve")
        self.assertEqual(engine["metrics"]["requests"], 12)
        self.assertEqual(bench["metrics"]["requests"], 2)
        self.assertIsNone(bench["metrics"]["running"])
        self.assertNotIn("client", engine["metrics"])
        self.assertEqual(bench["metrics"]["client"], dict(input_tokens=33, qualified_requests=None,
                                                         max_concurrency=None, request_rate="inf"))
        for item in (bench, engine):
            self.assertNotIn("observed_at_ms", item)
            self.assertEqual(item["schema"], "tachy.vllm.observation.v1")
            self.assertEqual((item["start_ms"], item["end_ms"]), (CLOCK, CLOCK + 2000))
            self.assertEqual((item["generation"], item["model"], item["engine"]), (7, "m1", "0"))
            self.assertEqual(item["metrics"]["output_tps"], 120)
            self.assertEqual(item["metrics"]["tps_per_gpu"], 15)
            self.assertIsNone(item["error"])

    def test_queue_pair_and_client_rejection(self):
        for name, n in (("first", 10), ("last", 12)):
            queue = histogram("request_queue_time_seconds", (1,), (n, n))
            (self.directory / name).write_bytes(minimal(n, queue))
        item = json.loads(self.cli(OFFLINE, 0))
        self.assertEqual(item["metrics"]["queue_ms"], [500, 950, 990])
        (self.directory / "result").write_bytes(client(request_goodput=1.5))
        item = json.loads(self.cli(BENCH, 1))
        self.assertEqual(item["error"], "inconsistent")
        self.assertIsNone(item["metrics"])
        self.assertNotIn("observed_at_ms", item)

    def test_snapshot_replaced_on_reset_and_recovery(self):
        path = self.directory / "current"
        args = OFFLINE + ["--output", str(path)]
        self.assertFalse(self.cli(args, 0))
        self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o600)
        with path.open("rb") as saved:
            (self.directory / "last").write_bytes(example(True).replace(b"1.6e9", b"1.61e9"))
            self.cli(args, 1)
            self.assertEqual(json.load(saved)["metrics"]["output_tokens"], 240)
            rejected = json.loads(path.read_bytes())
            self.assertEqual(rejected["error"], "restart")
            self.assertNotIn("observed_at_ms", rejected)
            self.assertEqual((rejected["start_ms"], rejected["end_ms"]), (0, 0))
            self.assertIsNone(rejected["metrics"])
        (self.directory / "last").write_bytes(example(True))
        self.cli(args, 0)
        self.assertEqual(json.loads(path.read_bytes())["metrics"]["output_tokens"], 240)
        self.assertFalse(list(self.directory.glob(".observe-*")))

    def test_format_bounds_and_missing_source(self):
        path = self.directory / "last"
        for body in [b"\xff", b"p" * (MAX_INPUT + 1), minimal(-2)]:
            path.write_bytes(body)
            self.assertEqual(json.loads(self.cli(OFFLINE, 1))["error"], "format")
        path.unlink()
        self.assertEqual(json.loads(self.cli(OFFLINE, 1))["error"], "unavailable")
        for end in [CLOCK + 999, CLOCK + 300001, 2**53, CLOCK]:
            self.assertEqual(json.loads(self.cli(OFFLINE[:-1] + [str(end)], 1))["error"], "window")

    def test_identity_bounds_and_public_identifiers(self):
        for field, value in [("--node", "192.0.2.1"), ("--domain", "name/with/path"),
                             ("--cluster", "x" * 65), ("--generation", "0"),
                             ("--generation", str(2**53)), ("--engine", "00"),
                             ("--engine", "65536"), ("--gpus", "0")]:
            args = ARGS.copy()
            args[args.index(field) + 1] = value
            with self.subTest(field=field), redirect_stderr(StringIO()), self.assertRaises(SystemExit):
                collector.options(args + OFFLINE)

    def test_reject_invalid_flags_and_preserve_sources(self):
        path = self.directory / "alias"
        path.symlink_to(self.directory / "result")
        for extra in [["--output", "first"], ["--output", "alias"], ["--watch"],
                      ["--live"], ["--bench", "PRIVATE"], ["--model", "PRIVATE"],
                      ["--url", "PRIVATE"], ["--interval", "1"]]:
            self.assertFalse(self.cli(OFFLINE + extra, 2))
        self.assertEqual((self.directory / "first").read_bytes(), example(False))
        self.assertEqual((self.directory / "result").read_bytes(), client())


class LiveTests(unittest.TestCase):
    def test_direct_get_no_redirect_or_proxy(self):
        body = example(True)
        header = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain; version=0.0.4\r\n"
        with patch("socket.create_connection") as connect:
            fake = connect.return_value
            fake.makefile.return_value = BytesIO(header + b"\r\n" + body)
            self.assertEqual(collector.scrape(), body)
            self.assertEqual(connect.call_args.args[0], ("127.0.0.1", 8000))
            request = b"".join(c.args[0] for c in fake.sendall.call_args_list)
            self.assertTrue(request.startswith(b"GET /metrics HTTP/1.1\r\n"))
            self.assertNotIn(b"Authorization", request)
            self.assertNotIn(b"Cookie", request)
            for response in [b"HTTP/1.1 307 Temporary Redirect\r\nLocation: /other\r\n",
                             b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n",
                             header + b"Content-Encoding: gzip\r\n",
                             header + b"Content-Length: 9000000\r\n"]:
                connect.reset_mock()
                fake.makefile.return_value = BytesIO(response + b"\r\n" + body)
                with self.assertRaises(Reject):
                    collector.scrape()
                connect.assert_called_once()

    def test_continuous_windows_discard_failed_pair_and_clock_jump(self):
        def point(sec, tokens, wall_delta=0):
            return (sec * 10**9, (CLOCK + sec * 1000 + wall_delta) * 10**6, stream(tokens))
        measurements = [point(1, 0), point(3, 240), OSError("PRIVATE"),
                        point(7, 100), point(9, 250), point(11, 300, -51),
                        point(13, 0), point(15, 120)]
        args, identity = collector.options(ARGS + ["--live", "--watch"])
        with patch.object(collector, "_observation", side_effect=measurements), patch("time.sleep"):
            items = collector.live(args, identity)
            a, b, c, d, e = (next(items) for _ in range(5))
            self.assertEqual(a["source"], "prometheus")
            self.assertEqual(a["metrics"]["output_tps"], 120)
            self.assertEqual(b["error"], "unavailable")
            self.assertIsNone(b["metrics"])
            self.assertNotIn("PRIVATE", str(b))
            self.assertEqual(c["metrics"]["output_tps"], 75)
            self.assertEqual(c["start_ms"], CLOCK + 7000)
            self.assertEqual(d["error"], "window")
            self.assertEqual(e["metrics"]["output_tps"], 60)

    def test_interrupt_does_not_refresh_last_observation(self):
        with (patch("signal.signal"), patch.object(collector, "emit") as emit,
              patch.object(collector, "_observation", side_effect=KeyboardInterrupt)):
            self.assertEqual(collector.main(ARGS + ["--live", "--watch"]), 130)
            emit.assert_not_called()
