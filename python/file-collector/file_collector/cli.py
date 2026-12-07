import argparse
import asyncio
import json
from os import environ
from pathlib import Path

from dotenv import load_dotenv

from file_collector.downloader import FileCollector

DEFAULTS = {
    "start_date": None,
    "end_date": None,
    "station": "ALGO00CAN",
    "types": ["obs", "nav", "sp3", "clk"],
    "output": "data/raw",
    "uncompress": True,
    "disable_overrides": True,
    "jobs": 4,
    "max_retries": 3,
}
FILE_TYPES = {"obs", "nav", "sp3", "clk"}


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="File Collector: automatic GNSS downloads"
    )
    parser.add_argument(
        "--config", type=Path, help="JSON file used as the base configuration"
    )
    parser.add_argument("--start-date", help="Start date (YYYY-MM-DD)")
    parser.add_argument("--end-date", help="End date (YYYY-MM-DD)")
    parser.add_argument("--station", help="Station code (e.g. ALGO00CAN)")
    parser.add_argument(
        "--types",
        nargs="+",
        choices=sorted(FILE_TYPES),
        help="File types to retrieve",
    )
    parser.add_argument("--output", help="Output directory")
    uncompress = parser.add_mutually_exclusive_group()
    uncompress.add_argument(
        "--uncompress",
        dest="uncompress",
        action="store_true",
        default=None,
        help="Uncompress downloaded files",
    )
    uncompress.add_argument(
        "--no-uncompress",
        dest="uncompress",
        action="store_false",
        help="Keep downloaded files compressed",
    )
    overrides = parser.add_mutually_exclusive_group()
    overrides.add_argument(
        "--disable-overrides",
        dest="disable_overrides",
        action="store_true",
        default=None,
        help="Keep existing files",
    )
    overrides.add_argument(
        "--enable-overrides",
        dest="disable_overrides",
        action="store_false",
        help="Allow replacing existing files",
    )
    parser.add_argument(
        "--jobs", type=int, help="Maximum number of concurrent downloads"
    )
    parser.add_argument(
        "--max-retries",
        type=int,
        help="Retries after the initial attempt for a transient download failure",
    )
    return parser


def resolve_options(args, parser):
    options = DEFAULTS.copy()
    if args.config is not None:
        try:
            config = json.loads(args.config.read_text())
        except (OSError, ValueError) as exc:
            parser.error(f"cannot read config {args.config}: {exc}")
        if not isinstance(config, dict):
            parser.error("config must be a JSON object")
        unknown = set(config) - set(DEFAULTS)
        if unknown:
            parser.error(f"unknown config option(s): {', '.join(sorted(unknown))}")
        options.update(config)

    options.update(
        (key, value)
        for key, value in vars(args).items()
        if key != "config" and value is not None
    )

    if not options["start_date"] or not options["end_date"]:
        parser.error(
            "both --start-date and --end-date are required, either in the config or CLI"
        )
    for key in ("start_date", "end_date", "station", "output"):
        if not isinstance(options[key], str) or not options[key]:
            parser.error(f"{key} must be a non-empty string")
    if (
        not isinstance(options["types"], list)
        or not options["types"]
        or any(
            not isinstance(item, str) or item not in FILE_TYPES
            for item in options["types"]
        )
    ):
        parser.error(
            f"types must be a non-empty list containing only {', '.join(sorted(FILE_TYPES))}"
        )
    for key in ("uncompress", "disable_overrides"):
        if not isinstance(options[key], bool):
            parser.error(f"{key} must be a boolean")
    if (
        isinstance(options["jobs"], bool)
        or not isinstance(options["jobs"], int)
        or options["jobs"] < 1
    ):
        parser.error("jobs must be a positive integer")
    if (
        isinstance(options["max_retries"], bool)
        or not isinstance(options["max_retries"], int)
        or options["max_retries"] < 0
    ):
        parser.error("max_retries must be a non-negative integer")
    return options


def main():
    load_dotenv()
    parser = build_parser()
    options = resolve_options(parser.parse_args(), parser)

    user = environ.get("EARTHDATA_USER")
    password = environ.get("EARTHDATA_PASS")

    if user is None or password is None:
        parser.error(
            "environment variables EARTHDATA_USER and EARTHDATA_PASS are required"
        )

    collector = FileCollector(user, password, Path(options["output"]))
    asyncio.run(
        collector.run(
            options["start_date"],
            options["end_date"],
            options["station"],
            options["types"],
            uncompress_files=options["uncompress"],
            override_existing_files=not options["disable_overrides"],
            max_concurrent_downloads=options["jobs"],
            max_retries=options["max_retries"],
        )
    )


if __name__ == "__main__":
    main()
