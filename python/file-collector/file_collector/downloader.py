import asyncio
import gzip
import shutil
import tempfile
import time
import zlib
from datetime import datetime, timedelta
from os import environ, replace
from pathlib import Path

import requests


class NonRetryableDownloadError(Exception):
    pass


class EarthdataSession(requests.Session):
    def __init__(self, username, password):
        super().__init__()
        self.auth = (username, password)

    def rebuild_auth(self, prepared_request, response):
        headers = prepared_request.headers
        url = prepared_request.url
        if (
            "Authorization" not in headers
            and "urs.earthdata.nasa.gov" in url
            or "cddis.nasa.gov" in url
        ):
            prepared_request.prepare_auth(self.auth)


class FileCollector:
    def __init__(self, username: str, password: str, output_dir: Path):
        self.output_dir = output_dir
        self.output_dir.mkdir(parents=True, exist_ok=True)
        self.session = EarthdataSession(username, password)

    async def run(
        self,
        start_date: str,
        end_date: str,
        station: str,
        file_types: list[str],
        uncompress_files: bool = True,
        override_existing_files: bool = True,
        max_concurrent_downloads: int = 4,
        max_retries: int = 3,
    ):
        if max_retries < 0:
            raise ValueError("max_retries must be non-negative")
        base_cddis_data = environ.get("BASE_CDDIS_DATA")
        base_cddis_products = environ.get("BASE_CDDIS_PRODUCTS")

        start = datetime.strptime(start_date, "%Y-%m-%d")
        end = datetime.strptime(end_date, "%Y-%m-%d")

        current = start
        delta = timedelta(days=1)

        dates_to_process = []
        while current <= end:
            dates_to_process.append(current)
            current += delta

        print(
            f"[*] Collecting files for station '{station}' from {start_date} to {end_date} ({len(dates_to_process)} days)"
        )

        gps_epoch = datetime(1980, 1, 6)
        all_targets = []

        for date in dates_to_process:
            year = date.strftime("%Y")
            doy = date.strftime("%j")
            yy = date.strftime("%y")
            gps_week = int((date - gps_epoch).days / 7)

            if "obs" in file_types:
                obs_fn = f"{station}_R_{year}{doy}0000_01D_30S_MO.crx.gz"
                obs_url = f"{base_cddis_data}/{year}/{doy}/{yy}d/{obs_fn}"
                all_targets.append((obs_url, obs_fn))

            if "nav" in file_types:
                nav_fn = f"BRDC00IGS_R_{year}{doy}0000_01D_MN.rnx.gz"
                nav_url = f"{base_cddis_data}/{year}/brdc/{nav_fn}"
                all_targets.append((nav_url, nav_fn))

            if "sp3" in file_types:
                sp3_fn = f"GFZ0OPSRAP_{year}{doy}0000_01D_05M_ORB.SP3.gz"
                sp3_url = f"{base_cddis_products}/{gps_week}/{sp3_fn}"
                all_targets.append((sp3_url, sp3_fn))

            if "clk" in file_types:
                clk_fn = f"GFZ0OPSRAP_{year}{doy}0000_01D_30S_CLK.CLK.gz"
                clk_url = f"{base_cddis_products}/{gps_week}/{clk_fn}"
                all_targets.append((clk_url, clk_fn))

        semaphore = asyncio.Semaphore(max_concurrent_downloads)

        async def download_and_process_task(url: str, fname: str):
            async with semaphore:
                success = await asyncio.to_thread(
                    self._download_file,
                    url,
                    fname,
                    override_existing_files,
                    max_retries,
                )
                if success and uncompress_files:
                    await asyncio.to_thread(
                        self._uncompress_gz,
                        self.output_dir / fname,
                        override_existing_files,
                    )

        tasks = [download_and_process_task(url, fname) for url, fname in all_targets]
        await asyncio.gather(*tasks)
        print("[*] Download tasks finished")

    def _download_file(
        self,
        url: str,
        target_filename: str,
        override_existing_files: bool = True,
        max_retries: int = 3,
    ) -> bool:
        out_path = self.output_dir / target_filename

        if not override_existing_files and out_path.with_suffix("").exists():
            print(
                f"[+] {target_filename} already exists. Skipping because --disable-overrides is set"
            )
            return False
        if not override_existing_files and out_path.exists():
            print(f"[+] {target_filename} already exists. Skipping download")
            return True

        for attempt in range(max_retries + 1):
            try:
                self._download_once(url, out_path)
                print(f"[✓] File downloaded correctly: {out_path}")
                return True
            except requests.RequestException as exc:
                error_message = str(exc)
                if isinstance(exc, requests.HTTPError):
                    response = exc.response
                    status = response.status_code if response is not None else None
                    retryable = status in (408, 429) or (
                        status is not None and status >= 500
                    )
                else:
                    retryable = True
            except (gzip.BadGzipFile, EOFError, zlib.error) as exc:
                error_message = str(exc)
                retryable = True
            except (PermissionError, NonRetryableDownloadError, OSError) as exc:
                error_message = str(exc)
                retryable = False

            if not retryable or attempt == max_retries:
                print(
                    f"\n[!] Error while downloading {target_filename}: {error_message}"
                )
                return False

            delay_seconds = min(2 ** min(attempt, 3), 8)
            print(
                f"[!] {target_filename}: attempt {attempt + 1} failed ({error_message}); "
                f"retrying in {delay_seconds}s"
            )
            time.sleep(delay_seconds)

        return False

    def _download_once(self, url: str, out_path: Path):
        temporary_path = None
        try:
            with self.session.get(
                url, stream=True, allow_redirects=True, timeout=(10, 60)
            ) as response:
                if response.status_code == 401:
                    raise PermissionError(
                        "Error 401: invalid NASA Earthdata credentials"
                    )
                response.raise_for_status()

                chunks = response.iter_content(chunk_size=8192)
                first_chunk = next((chunk for chunk in chunks if chunk), None)
                if first_chunk is None:
                    raise requests.ConnectionError("Empty response")
                if (
                    first_chunk.startswith(b"<!")
                    or b"<html" in first_chunk[:512].lower()
                ):
                    raise NonRetryableDownloadError(
                        f"Server returned an HTML page: {url}"
                    )

                with tempfile.NamedTemporaryFile(
                    mode="wb",
                    dir=self.output_dir,
                    prefix=f".{out_path.name}.",
                    suffix=".part",
                    delete=False,
                ) as destination:
                    temporary_path = Path(destination.name)
                    destination.write(first_chunk)
                    for chunk in chunks:
                        if chunk:
                            destination.write(chunk)

            if out_path.suffix == ".gz":
                with gzip.open(temporary_path, "rb") as compressed:
                    while compressed.read(1024 * 1024):
                        pass
            replace(temporary_path, out_path)
        finally:
            if temporary_path is not None:
                temporary_path.unlink(missing_ok=True)

    def _uncompress_gz(self, gz_path: Path, override_existing_files: bool = True):
        decompressed_path = gz_path.with_suffix("")
        if decompressed_path.exists() and not override_existing_files:
            return
        with gzip.open(gz_path, "rb") as f_in, open(decompressed_path, "wb") as f_out:
            shutil.copyfileobj(f_in, f_out)
        gz_path.unlink()
