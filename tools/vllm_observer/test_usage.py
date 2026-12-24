import copy
import json
import unittest

import usage
from observation import Reject


class Evidence(unittest.TestCase):
    def setUp(self):
        self.header = {
            "width": 2,
            "scope": {
                "cluster": "c",
                "domain": "d",
                "generation": 7,
                "tenant": "t",
                "project": "p",
                "run": "job",
                "attempt": 1,
                "instance": "a",
                "deployment": 12,
                "layout": "a" * 64,
                "model": "GLM-5.3-Flash",
            },
            "prefix": {
                "input": 36864,
                "block": 64,
                "local_end": 8192,
                "candidate_end": 32768,
                "private_from": 36864,
            },
        }
        self.frames = [
            {
                "source": "framework_rank_final",
                "scope": self.header["scope"].copy(),
                "prefix": self.header["prefix"].copy(),
                "environment": 4,
                "process": 2,
                "observed_at_ms": 1100,
                "counts": {
                    "rank": r,
                    "external_consumed": 24576,
                    "external_skipped": 24576,
                    "prefill": 4096,
                },
            }
            for r in (1, 0)
        ]

    def test_no_sum_or_missing_rank(self):
        data = "\n".join(map(json.dumps, [self.header] + self.frames)).encode()
        out = usage.capture(data)
        self.assertEqual(out["source"], "infer_rank_final")
        self.assertEqual([r["counts"]["rank"] for r in out["ranks"]], [0, 1])
        self.assertEqual(out["ranks"][0]["counts"]["external_consumed"], 24576)
        for frames in (self.frames[1:], self.frames * 2):
            with self.assertRaises(Reject):
                usage.collect(self.header, frames)
        with self.assertRaises(Reject):
            usage.capture(data.replace(b'"width":', b'"width":2,"width":'))
        with self.assertRaises(Reject):
            usage.capture(data + b" " * usage.LIMIT)

    def test_nullable_counts_and_fallback(self):
        for f in self.frames:
            f["counts"].update(external_consumed=0, external_skipped=None, prefill=None)
        counts = usage.collect(self.header, self.frames)["ranks"][0]["counts"]
        self.assertIsNone(counts["external_skipped"])
        for f in self.frames:
            f["counts"].update(external_skipped=0, prefill=28672)
        self.assertEqual(
            usage.collect(self.header, self.frames)["ranks"][0]["counts"]["prefill"], 28672
        )

    def test_mixed_or_inconsistent_callbacks(self):
        for field, bad in (
            ("scope", {"tenant": "other"}),
            ("scope", {"attempt": True}),
            ("scope", {"layout": "x" * 64}),
            ("prefix", {"private_from": 16384}),
            ("counts", {"external_consumed": 25000}),
            ("counts", {"prompt": "x"}),
            ("counts", {"prefill": 0}),
            ("counts", {"external_skipped": 30000}),
            ("counts", {"external_skipped": 0, "prefill": 28672}),
            (None, {"source": "demo"}),
            (None, {"request": "x"}),
            (None, {"process": 0}),
        ):
            frame = copy.deepcopy(self.frames[0])
            (frame[field] if field else frame).update(bad)
            with self.subTest(bad=bad), self.assertRaises(Reject):
                usage.collect(self.header, [frame, self.frames[1]])

    def ranges(self):
        frames = copy.deepcopy(self.frames)
        for f in frames:
            index = f.pop("counts")["rank"]
            f.update(
                source="framework_rank_ranges",
                rank=index,
                consumed_end=32768,
                skipped_end=28672,
                chunks=[[28672, 30720], [30720, 32768], [32768, 36864]] if index else [[28672, 36864]],
            )
        return frames

    def test_ranges_keep_three_distinct_counters_and_per_rank_chunks(self):
        frames = self.ranges()
        value = usage.capture("\n".join(map(json.dumps, [self.header, *frames])).encode())
        self.assertEqual([len(r["forward"]["chunks"]) for r in value["ranks"]], [1, 3])
        self.assertEqual(
            value["ranks"][1]["counts"],
            {"rank": 1, "external_consumed": 24576, "external_skipped": 20480, "prefill": 8192},
        )
        # The aggregate can report less evidence. Keep omissions in the original row.
        old = copy.deepcopy(self.frames[1])
        old["counts"].update(external_skipped=None, prefill=None)
        rows = usage.collect(self.header, [frames[0], old])["ranks"]
        self.assertNotIn("forward", rows[0])
        self.assertIsNone(rows[0]["counts"]["prefill"])

    def test_bad_ranges_do_not_rescue_invalid_counts(self):
        for fault in [
            {"consumed_end": None},
            {"consumed_end": 32767},
            {"consumed_end": 36864},
            {"skipped_end": None},
            {"skipped_end": 33000},
            {"rank": True},
            {"chunks": []},
            {"chunks": [[28672, 30720], [30719, 36864]]},
            {"chunks": [[28672, 30720], [30721, 36864]]},
            {"chunks": [[28672, 36864], [28672, 36864]]},
            {"chunks": [[28672, 36863]]},
            {"chunks": [[28672, True]]},
            {"chunks": [[28672, 36864]] * 2049},
            {"counts": {}},
        ]:
            frames = self.ranges()
            frames[0].update(fault)
            with self.assertRaises(Reject):
                usage.collect(self.header, frames)
