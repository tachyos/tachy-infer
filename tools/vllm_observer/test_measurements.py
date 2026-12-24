"""Client load, qualified requests and queue latency have separate evidence."""
import json
import unittest
from unittest.mock import patch

import collector
from observation import MAX_INT, Reject, bench
from test_collector import ARGS
from test_observation import CLOCK, histogram, sample, stream
from vllm_metrics import window

QUEUE = "request_queue_time_seconds"


def summary(**changes):
    doc = dict(model_id="m", duration=2, completed=3, failed=1,
               total_output_tokens=240, output_throughput=120)
    doc.update(changes)
    return json.dumps(doc).encode()


class ClientTests(unittest.TestCase):
    def test_client_projection_never_infers_thresholds_or_qualified_tokens(self):
        span, m = bench(summary(total_input_tokens=73, request_goodput=1,
                                max_concurrency=32, request_rate=4.5,
                                goodput={"private": 5}, p95_ttft_ms=3), "m")
        self.assertEqual((span, m["requests"], m["failed"], m["output_tokens"]), (2000, 3, 1, 240))
        self.assertEqual(m["client"], dict(input_tokens=73, qualified_requests=2,
                                           max_concurrency=32, request_rate=4.5))
        self.assertNotIn("private", str(m))
        self.assertNotIn("queue_ms", m)

    def test_absent_null_and_explicit_zero(self):
        unknown = dict(input_tokens=None, qualified_requests=None,
                       max_concurrency=None, request_rate=None)
        for data in (summary(), summary(request_goodput=None, max_concurrency=None,
                                       request_rate=None, p99_ttft_ms=1)):
            self.assertEqual(bench(data, "m")[1]["client"], unknown)
        _, m = bench(summary(total_input_tokens=0, request_goodput=0, request_rate="inf"), "m")
        self.assertEqual(m["client"], dict(input_tokens=0, qualified_requests=0,
                                           max_concurrency=None, request_rate="inf"))

    def test_goodput_uses_original_duration_not_rounded_milliseconds(self):
        for seconds in (0.0005, 1.0005, 173.1752845250012, 86400):
            data = summary(duration=seconds, request_goodput=3 / seconds,
                           output_throughput=240 / seconds)
            self.assertEqual(bench(data, "m")[1]["client"]["qualified_requests"], 3)
        with self.assertRaisesRegex(Reject, "inconsistent"):
            bench(summary(duration=1.0005, request_goodput=3 / 1.001,
                          output_throughput=240 / 1.0005), "m")

    def test_all_failed_and_largest_exact_count(self):
        for n, failed in ((0, 4), (MAX_INT, 0)):
            data = summary(completed=n, failed=failed, duration=1, request_goodput=n,
                           total_output_tokens=0, output_throughput=0)
            _, m = bench(data, "m")
            self.assertEqual(m["client"]["qualified_requests"], n)
            self.assertEqual((m["requests"], m["failed"]), (n, failed))

    def test_not_a_count_or_more_than_completed(self):
        for rate in [0.1, 0.75, 1.99999999999999, 1.5000000001, 1e-50]:
            with self.subTest(rate=rate), self.assertRaisesRegex(Reject, "inconsistent"):
                bench(summary(request_goodput=rate), "m")
        for rate in [b"9007199254740991.4", b"9007199254740992", b"1e999", b"9007199254740990.5"]:
            data = summary(completed=MAX_INT, failed=0, duration=1,
                           output_throughput=240, request_goodput="rate")
            with self.subTest(rate=rate), self.assertRaises(Reject):
                bench(data.replace(b'"rate"', rate), "m")
        with self.assertRaises(Reject):
            bench(summary(completed=MAX_INT, failed=1), "m")

    def test_bad_load_information_cannot_be_silently_dropped(self):
        for field, bad in [
            ("max_concurrency", [False, 0, 1.5, -1, MAX_INT + 1, "8"]),
            ("request_rate", [False, 0, -0.5, "0", "Inf", "+inf", MAX_INT + 1, {}]),
            ("request_goodput", [True, "0", "inf", -0.1, []]),
        ]:
            for value in bad:
                with self.subTest(field=field, value=value), self.assertRaises(Reject):
                    bench(summary(**{field: value}), "m")
        with self.assertRaises(Reject):
            bench(summary(request_rate="tiny").replace(b'"tiny"', b'1e-999'), "m")


class QueueTests(unittest.TestCase):
    def test_delta_only_empty_and_missing_queue(self):
        def waiting(n):
            return stream(20, histogram(QUEUE, (1,), (n, n))
                          + sample(QUEUE + "_sum", n / 2)
                          + sample("num_requests_waiting", 7))

        a = waiting(300)
        m = window(a, waiting(302), CLOCK)
        self.assertEqual(m["queue_ms"], [500, 950, 990])
        self.assertEqual(m["waiting"], 7)
        self.assertNotIn("client", m)
        self.assertEqual(window(a, a, CLOCK)["queue_ms"], [None] * 3)
        self.assertNotIn("queue_ms", window(stream(0), stream(2), CLOCK))
        with self.assertRaisesRegex(Reject, "series"):
            window(a, stream(22), CLOCK)

    def test_queue_duration_and_unbounded_tail(self):
        a = stream(5, histogram(QUEUE, (1,), (10, 10)) + sample(QUEUE + "_sum", 5))
        b = stream(6, histogram(QUEUE, (1,), (11, 12)) + sample(QUEUE + "_sum", 7))
        self.assertEqual(window(a, b, CLOCK)["queue_ms"], [1000, None, None])
        c = stream(6, histogram(QUEUE, (1,), (11, 11)) + sample(QUEUE + "_sum", 7))
        with self.assertRaisesRegex(Reject, "inconsistent"):
            window(a, c, CLOCK)

    def test_live_failure_time_is_not_a_measurement_window(self):
        def point(sec, n):
            data = stream(n, histogram(QUEUE, (1,), (n, n)))
            return (sec * 10**9, (CLOCK + sec * 1000) * 10**6, data)

        readings = [point(1, 0), point(3, 2), OSError(), point(7, 10), point(9, 13)]
        args, identity = collector.options(ARGS + ["--live", "--watch"])
        stamp = CLOCK + 5000
        with (patch.object(collector, "_observation", side_effect=readings),
              patch("time.sleep"), patch("time.time_ns", return_value=stamp * 10**6 + 999999)):
            items = collector.live(args, identity)
            first, error, new = (next(items) for _ in range(3))
        self.assertEqual(error["observed_at_ms"], stamp)
        self.assertEqual((error["start_ms"], error["end_ms"]), (0, 0))
        self.assertIsNone(error["metrics"])
        self.assertEqual(error["error"], "unavailable")
        for item in (first, new):
            self.assertNotIn("observed_at_ms", item)
            self.assertEqual(item["metrics"]["queue_ms"], [500, 950, 990])
        self.assertEqual(new["metrics"]["output_tokens"], 3)
