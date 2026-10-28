import asyncio
import argparse
import json
from os import environ
from pathlib import Path

from dotenv import load_dotenv

from file_collector.downloader import FileCollector


def main():
    load_dotenv()

    parser = argparse.ArgumentParser(
        description="File Collector: automatic GNSS downloads"
    )

    parser.add_argument("--start-date", type=str, help="Start date (YYYY-MM-DD)")
    parser.add_argument("--end-date", type=str, help="End date (YYYY-MM-DD)")
    parser.add_argument(
        "--station",
        type=str,
        default="ALGO00CAN",
        help="Station code (e.g. ALGO00CAN)",
    )
    parser.add_argument(
        "--types",
        nargs="+",
        default=["obs", "nav", "sp3", "clk"],
        help="File types to retrieve: obs, nav, sp3, clk",
    )
    parser.add_argument(
        "--output", type=str, default="data/raw", help="Output directory"
    )
    parser.add_argument(
        "--uncompress", type=bool, default=True, help="Uncompress downloaded files"
    )
    parser.add_argument(
        "--disable-overrides",
        action="store_true",
        help="Prevent overrides on existing files",
    )
    parser.add_argument(
        "--config",
        type=str,
        help="Path to optional JSON config file with parameter overrides",
    )
    parser.add_argument(
        "--jobs",
        type=int,
        default=4,
        help="Maximum number of concurrent downloads",
    )

    args = parser.parse_args()

    config = {}
    if args.config and Path(args.config).exists():
        with open(args.config, "r") as f:
            config = json.load(f)

    start_date = args.start_date or config.get("start_date")
    end_date = args.end_date or config.get("end_date")
    station = args.station or config.get("station", "ALGO00CAN")
    types = (
        args.types
        if args.types != ["obs", "nav", "sp3", "clk"]
        else config.get("types", ["obs", "nav", "sp3", "clk"])
    )
    uncompress = args.uncompress or config.get("uncompress", True)
    disable_overrides = args.disable_overrides or config.get("disable_overrides", False)
    output_dir = Path(args.output or config.get("output", "data/raw"))
    max_concurrent_downloads = args.jobs or config.get("jobs", 4)

    if not start_date or not end_date:
        parser.error(
            "Both --start-date and --end-date must be provided (or a config file with these values)."
        )

    user = environ.get("EARTHDATA_USER")
    password = environ.get("EARTHDATA_PASS")

    if not user or not password:
        print("[!] Error: env variables required: EARTHDATA_USER and EARTHDATA_PASS.")
        return

    collector = FileCollector(user, password, output_dir)
    asyncio.run(
        collector.run(
            start_date,
            end_date,
            station,
            types,
            uncompress_files=uncompress,
            override_existing_files=not disable_overrides,
            max_concurrent_downloads=max_concurrent_downloads,
        )
    )


if __name__ == "__main__":
    main()
