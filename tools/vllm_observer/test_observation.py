"""Independent, illustrative counters and client results. No accelerator required."""
import json
import unittest

from observation import Reject, bench, snapshot
from vllm_metrics import frame, window

LABELS = 'model_name="internal/served",engine="0"'
BOOT = "process_start_time_seconds 1.6e9"
CLOCK = 1_700_000_000_000
GEN = 'vllm:generation_tokens_total{' + LABELS + '} '
TTFT = "time_to_first_token_seconds"
TPOT = "request_time_per_output_token_seconds"


def minimal(tokens=300, extra="", boot=BOOT):
    return f"{boot}\n{GEN}{tokens}\n{extra}".encode()


def stream(tokens, more="", boot=BOOT):
    return frame(minimal(tokens, more, boot), "internal/served", "0")


def sample(name, n, label=""):
    suffix = "," + label if label else ""
    return f"vllm:{name}{{{LABELS}{suffix}}} {n}\n"


def histogram(name, bounds, counts):
    return (f"# TYPE vllm:{name} histogram\n"
            + "".join(sample(name + "_bucket", n, f'le="{le}"')
                      for le, n in zip((*bounds, "+Inf"), counts))
            + sample(name + "_count", counts[-1]))


def example(second):
    # 2 seconds, 240 generated tokens. Counter deltas are independent of
    # the prompt, the other engine, the queue and other served models.
    def s(name, a, b, label=""):
        return sample(name, b if second else a, label)

    data = (
        "# TYPE vllm:generation_tokens_total counter\n"
        'vllm:generation_tokens_total{engine="1",model_name="internal/served"} 12345\n'
        'vllm:generation_tokens_total{engine="0",model_name="other"} 99999\n'
        + s("generation_tokens_total", 300, 540)
        + s("generation_tokens_created", "1600000001.2317", "1.6000000012317e9")
        + s("prefix_cache_queries_total", 100, 200)
        + s("prefix_cache_hits_total", 90, 170)
        + s("external_prefix_cache_queries_total", 55, 95)
        + s("external_prefix_cache_hits_total", 5, 25)
        + s("num_requests_running", 12, 5)
        + s("num_requests_waiting", 9, 3)
        + s("kv_cache_usage_perc", 0.7, 0.6)
        + s("prompt_tokens_total", 40, 10000)
        + s("inter_token_latency_seconds_count", 0, 500)
    )
    for label, n in (("stop", 10), ("length", 2), ("abort", 1), ("error", 2), ("repetition", 3)):
        data += s("request_success_total", 1, 1 + n, f'finished_reason="{label}"')
    counts = (60, 115, 129, 140) if second else (10, 20, 30, 40)
    data += histogram(TTFT, (0.01, 0.02, 0.03), counts)
    data += histogram(TPOT, (0.002, 0.004, 0.008), counts)
    if second:
        data = data.replace(LABELS, 'engine="0",model_name="internal/served"')
    return (BOOT + "\n" + data).encode()


def client(**changes):
    obj = dict(date="20231201-123456", model_id="internal/served", request_rate="inf",
               completed=2, failed=1, duration=2.0, total_input_tokens=33,
               total_output_tokens=240, request_throughput=1, output_throughput=120.0,
               total_token_throughput=136.5, output_lens=[100, 140, 0], mean_ttft_ms=99,
               median_ttft_ms=10, p50_ttft_ms=10, p95_ttft_ms=20, p99_ttft_ms=30,
               median_tpot_ms=2, p99_tpot_ms=8, p95_itl_ms=96,
               generated_texts=["PRIVATE DATA"], errors=["PRIVATE DETAIL"])
    obj.update(changes)
    return json.dumps(obj).encode()


class PrometheusTests(unittest.TestCase):
    def test_selected_deltas_and_gauges(self):
        first, last = [frame(example(i), "internal/served", "0") for i in (False, True)]
        result = snapshot({"gpus": 8}, "prometheus_file", CLOCK, CLOCK + 2000,
                          window(first, last, CLOCK))
        self.assertEqual(result["metrics"], dict(
            output_tokens=240, output_tps=120, tps_per_gpu=15,
            requests=12, failed=6, running=5, waiting=3, kv_usage=0.6,
            prefix_queries=100, prefix_hits=80, external_queries=40,
            external_hits=20, ttft_ms=[10, 20, 30], tpot_ms=[2, 4, 8]))

    def test_round_only_once_per_card(self):
        result = snapshot({"gpus": 8}, "prometheus", CLOCK, CLOCK + 1029,
                          window(stream(0), stream(1), CLOCK))
        self.assertEqual(result["metrics"]["output_tps"], 0.972)
        self.assertEqual(result["metrics"]["tps_per_gpu"], 0.121)
        result = snapshot({"gpus": 8}, "prometheus", CLOCK, CLOCK + 16_000,
                          window(stream(0), stream(1), CLOCK))
        self.assertEqual(result["metrics"]["output_tps"], 0.063)

    def test_optional_series_do_not_create_zeroes(self):
        partial = (sample("request_success_total", 23, 'finished_reason="stop"')
                   + sample("prefix_cache_queries_total", 0)
                   + sample("prefix_cache_hits_total", 0)
                   + sample("inter_token_latency_seconds_count", 99))
        v = stream(0, partial)
        result = window(v, v, CLOCK)
        self.assertIsNone(result["requests"])
        self.assertIsNone(result["external_queries"])
        self.assertIsNone(result["kv_usage"])
        self.assertEqual(result["prefix_queries"], 0)
        self.assertEqual(result["output_tokens"], 0)
        self.assertEqual(result["tpot_ms"], [None] * 3)

    def test_interpolate_and_unbounded_or_empty_tail_unknown(self):
        def hist(counts):
            return stream(1, histogram(TTFT, (0.05, 0.1), counts))
        a = hist([0, 0, 0])
        for b, want in [([0, 0, 0], [None] * 3), ([0, 100, 100], [75, 97.5, 99.5]),
                        ([50, 96, 100], [50, 98.913, None])]:
            self.assertEqual(window(a, hist(b), CLOCK)["ttft_ms"], want)

    def test_creation_marker_and_escaped_label(self):
        model = r'internal/"name\alias'
        text = minimal(12, boot=sample("generation_tokens_created", 100))
        text = text.replace(b"internal/served", json.dumps(model)[1:-1].encode())
        a = frame(text, model, "0")
        self.assertEqual(window(a, a, CLOCK)["output_tokens"], 0)

    def test_reject_wrong_identity_unidentified_and_malformed(self):
        for invalid in [b"\xff", minimal(boot=""), minimal(boot=BOOT + "\n" + BOOT),
                        minimal(boot=BOOT + "\n# TYPE vllm:generation_tokens_total gauge"),
                        *(minimal(v) for v in ["-1", "0.001", "9007199254740992", "2 1600000",
                                              "NaN", "+Inf", "1e9999"]),
                        minimal(extra=GEN + "22"), minimal(extra=sample("kv_cache_usage_perc", 1.1)),
                        minimal(extra=sample("external_prefix_cache_queries_total", 200)),
                        minimal(extra=sample("request_success_total", 1, 'finished_reason="unknown"')),
                        *(minimal().replace(b'engine="0"', val) for val in
                          [b'engine="1"', b'engine="00"', b'engine="0",engine="0"',
                           b'engine="0",extra="ambiguous"', b'instance="1"'])]:
            with self.subTest(data=invalid), self.assertRaises(Reject):
                frame(invalid, "internal/served", "0")
        with self.assertRaisesRegex(Reject, "identity"):
            frame(example(True), "different", "0")

    def test_no_window_across_restart_drift_or_inconsistent_cache(self):
        def cached(hits, queries):
            return sample("prefix_cache_hits_total", hits) + sample("prefix_cache_queries_total", queries)
        for reason, a, b in [
            ("restart", stream(200), stream(199)),
            ("restart", stream(200), stream(1000, boot="process_start_time_seconds 1.61e9")),
            ("restart", stream(1, sample("generation_tokens_created", 123)),
             stream(2, sample("generation_tokens_created", 124))),
            ("window", *[stream(10, boot="process_start_time_seconds 1.8e9")] * 2),
            ("series", stream(5), stream(10, sample("num_requests_waiting", 1))),
            ("inconsistent", stream(200, cached(1, 8)), stream(205, cached(4, 10))),
        ]:
            with self.subTest(reason=reason), self.assertRaisesRegex(Reject, reason):
                window(a, b, CLOCK)

    def test_histogram_sum_respects_all_finite_buckets_and_tail(self):
        def hist(counts, total):
            return stream(1, histogram(TTFT, (0.1, 0.2), counts) + sample(TTFT + "_sum", total))

        for counts, total in [((0, 0, 0), 1), ((1, 1, 1), 5), ((1, 3, 3), 0.51),
                              ((1, 3, 3), 0.19), ((1, 3, 5), 0.59)]:
            with self.subTest(counts=counts, total=total), self.assertRaisesRegex(Reject, "inconsistent"):
                hist(counts, total)
        idle = hist((0, 0, 0), 0)
        tail = hist((1, 3, 5), 100)
        self.assertEqual(window(idle, tail, CLOCK)["ttft_ms"], [175, None, None])
        self.assertEqual(window(idle, hist((1, 3, 3), 0.5), CLOCK)["ttft_ms"], [125, 192.5, 198.5])

    def test_histogram_delta_sum_and_cumulative_roundoff(self):
        def hist(counts, total):
            return stream(1, histogram(TPOT, (0.1,), counts) + sample(TPOT + "_sum", total))

        # Each endpoint is feasible in isolation. The first difference has
        # one bounded observation lasting five seconds, the second has one
        # unbounded observation but less than 100 ms of elapsed sample time.
        base = hist((100, 100), 4)
        for later in [hist((101, 101), 9), hist((100, 101), 4.05), hist((100, 100), 5)]:
            with self.assertRaisesRegex(Reject, "inconsistent"):
                window(base, later, CLOCK)
        # Binary64 cumulative sums near ten million seconds can have a
        # subtraction error much larger than a single 100 ms reading's ULP.
        old = hist((0, 1), "10000000.1")
        new = hist((1, 2), "10000000.200000001")
        self.assertEqual(window(old, new, CLOCK)["tpot_ms"], [50, 95, 99])
        with self.assertRaisesRegex(Reject, "inconsistent"):
            window(old, hist((1, 2), "10000000.2001"), CLOCK)
        hist((3, 3), "0.30000000000000004")

    def test_histogram_count_and_delta_checks(self):
        good = histogram(TTFT, (0.1, 0.2), (10, 15, 20))
        for bad in [good.replace("count{" + LABELS + "} 20", "count{" + LABELS + "} 21"),
                    good.replace("+Inf", "0.3"), good.replace("0.2", "0.10"),
                    good.replace('le="0.1"', 'le="0.25"')]:
            with self.subTest(data=bad), self.assertRaises(Reject):
                stream(1, bad)
        # Two plausible cumulative endpoints but the second interval has
        # fewer samples under 200 ms than under 100 ms.
        with self.assertRaisesRegex(Reject, "inconsistent"):
            window(stream(1, good), stream(2, histogram(TTFT, (0.1, 0.2), (14, 16, 30))), CLOCK)
        with self.assertRaisesRegex(Reject, "series"):
            window(stream(1, good), stream(2, good.replace("0.1", "0.11")), CLOCK)


class BenchTests(unittest.TestCase):
    def test_summary_provenance(self):
        span, m = bench(client(), "internal/served")
        self.assertEqual((span, m["output_tokens"], m["requests"], m["failed"]), (2000, 240, 2, 1))
        self.assertEqual(m["ttft_ms"], [10, 20, 30])
        self.assertEqual(m["tpot_ms"], [2, None, 8])
        self.assertIsNone(m["waiting"])
        self.assertIsNone(m["external_hits"])
        self.assertNotIn("PRIVATE", str(m))

    def test_bench_unknowns_and_original_timebase(self):
        a = dict(model_id="m", completed=100, total_output_tokens=100, duration=1.0005,
                 output_throughput=100 / 1.0005, p99_tpot_ms=0, p99_ttft_ms=44.4445)
        span, m = bench(json.dumps(a).encode(), "m")
        self.assertEqual(span, 1001)
        self.assertEqual(m["tpot_ms"], [None] * 3)
        self.assertEqual(m["ttft_ms"], [None, None, 44.445])
        self.assertIsNone(m["failed"])

    def test_bench_summary_requires_multi_token_evidence(self):
        _, m = bench(client(total_output_tokens=2, output_lens=[0, 2, 0],
                            output_throughput=1, total_token_throughput=17.5,
                            median_ttft_ms=10.000000000000002),
                     "internal/served")
        self.assertEqual(m["tpot_ms"], [None] * 3)
        self.assertEqual(m["ttft_ms"], [10, 20, 30])

    def test_client_total_rate_checks_input_and_output_without_changing_output(self):
        obj = dict(model_id="m", completed=1, duration=2, total_output_tokens=2,
                   total_input_tokens=20, total_token_throughput=1234)
        with self.assertRaisesRegex(Reject, "inconsistent"):
            bench(json.dumps(obj).encode(), "m")
        obj["total_token_throughput"] = 11
        span, m = bench(json.dumps(obj).encode(), "m")
        self.assertEqual((span, m["output_tokens"]), (2000, 2))
        obj["total_input_tokens"] = True
        with self.assertRaises(Reject):
            bench(json.dumps(obj).encode(), "m")

    def test_invalid_summaries(self):
        for invalid in [b"[]", b"\xff", b'{"model_id":"one","model_id":"two"}',
                        client() + client(), client(model_id="other"), client(output_lens=[0, 240]),
                        client(completed=False), client(duration=86_401), client(duration=0),
                        client(failed=-5), client(p95_tpot_ms="4"), client(output_throughput=12),
                        client(p50_ttft_ms=11), client(p99_ttft_ms=19), client(p99_ttft_ms=float("nan")),
                        client(total_output_tokens=33), client(request_throughput=120)]:
            with self.subTest(data=invalid), self.assertRaises(Reject):
                bench(invalid, "internal/served")
