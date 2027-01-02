import unittest

from key_latency import percentiles, samples


class KeyLatency(unittest.TestCase):
    def test_skip_whole_warmup_and_ignore_other_logs(self):
        lines = [
            "語言模型裝置：CPU",
            "[ime-key] ctx=8 key=1 handle_us=800 total_us=8000",
            "[ime-key] ctx=8 key=2 handle_us=90 total_us=92",
            "[ime-llm] rerank 22.120 ms",
            "[ime-key] ctx=9 key=1 handle_us=100 total_us=20123",
            "[ime-key] ctx=9 key=2 handle_us=60 total_us=60",
        ]
        self.assertEqual(list(samples(lines, 1)), [(100, 20123), (60, 60)])
        self.assertEqual(list(samples(lines, 2)), [])

    def test_nearest_rank_converts_microseconds(self):
        self.assertEqual(percentiles([900]), [0.9] * 4)
        self.assertEqual(percentiles(range(100000, 0, -1000)), [50, 95, 99, 100])
