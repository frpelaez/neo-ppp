import json
import tempfile
import unittest
from pathlib import Path

from file_collector.cli import build_parser, resolve_options


class ConfigTests(unittest.TestCase):
    def setUp(self):
        self.parser = build_parser()
        self.tempdir = tempfile.TemporaryDirectory()
        self.addCleanup(self.tempdir.cleanup)
        self.config_path = Path(self.tempdir.name) / "config.json"

    def resolve(self, config, *arguments):
        self.config_path.write_text(json.dumps(config))
        args = self.parser.parse_args(["--config", str(self.config_path), *arguments])
        return resolve_options(args, self.parser)

    def test_config_supplies_every_option(self):
        config = {
            "start_date": "2026-09-25",
            "end_date": "2026-09-27",
            "station": "NYAL00NOR",
            "types": ["obs", "clk"],
            "output": "downloads",
            "uncompress": False,
            "disable_overrides": True,
            "jobs": 2,
            "max_retries": 5,
        }
        self.assertEqual(self.resolve(config), config)

    def test_explicit_cli_values_override_config_even_when_equal_to_defaults(self):
        options = self.resolve(
            {
                "start_date": "2026-09-25",
                "end_date": "2026-09-27",
                "station": "NYAL00NOR",
                "types": ["obs"],
                "output": "downloads",
                "uncompress": False,
                "disable_overrides": True,
                "jobs": 2,
                "max_retries": 5,
            },
            "--station", "ALGO00CAN",
            "--types", "obs", "nav", "sp3", "clk",
            "--output", "data/raw",
            "--uncompress",
            "--enable-overrides",
            "--jobs", "4",
            "--max-retries", "0",
            "--end-date", "2026-09-28",
        )
        self.assertEqual(options["station"], "ALGO00CAN")
        self.assertEqual(options["types"], ["obs", "nav", "sp3", "clk"])
        self.assertEqual(options["output"], "data/raw")
        self.assertTrue(options["uncompress"])
        self.assertFalse(options["disable_overrides"])
        self.assertEqual(options["jobs"], 4)
        self.assertEqual(options["max_retries"], 0)
        self.assertEqual(options["end_date"], "2026-09-28")

    def test_cli_can_override_true_default_with_false(self):
        options = self.resolve(
            {"start_date": "2026-09-25", "end_date": "2026-09-27"},
            "--no-uncompress",
        )
        self.assertFalse(options["uncompress"])

    def test_unknown_config_option_is_rejected(self):
        with self.assertRaises(SystemExit) as result:
            self.resolve({"start_date": "2026-09-25", "end_date": "2026-09-27", "noverrides": True})
        self.assertEqual(result.exception.code, 2)

    def test_sample_config_is_valid_and_complete(self):
        sample = Path(__file__).resolve().parents[1] / "config" / "base.json"
        expected = {"start_date", "end_date", "station", "types", "output", "uncompress", "disable_overrides", "jobs", "max_retries"}
        self.assertEqual(set(json.loads(sample.read_text())), expected)

    def test_negative_retry_count_is_rejected(self):
        with self.assertRaises(SystemExit) as result:
            self.resolve({"start_date": "2026-09-25", "end_date": "2026-09-27"}, "--max-retries", "-1")
        self.assertEqual(result.exception.code, 2)


if __name__ == "__main__":
    unittest.main()
