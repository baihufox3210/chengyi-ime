import unittest

from check_calibration import expected, misses


class LogTest(unittest.TestCase):
    def setUp(self):
        self.cases = expected("# comment\n\nkey\t甲\t前文\t乙\nk\t丙\n")
        self.log = ('語言模型裝置：CPU\n✗ cases.tsv:3 "key"\n'
                    '    期望 前文[甲] 或 [乙]\n    得到 前文[錯]\n整句正確 1/2（50.0%）\n')

    def test_source_line_numbers_and_alternatives(self):
        self.assertEqual(misses(self.log, self.cases, "log"), {3})

    def test_reject_wrong_or_partial_logs(self):
        for log in (self.log.split("整句")[0], self.log.replace("乙", "甲"), self.log.replace("1/2", "2/2")):
            with self.assertRaises(ValueError):
                misses(log, self.cases, "log")
