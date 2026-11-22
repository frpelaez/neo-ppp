import asyncio
import gzip
import shutil
from datetime import datetime, timedelta
from os import environ
from pathlib import Path

import requests


class EarthdataSession(requests.Session):
    def __init__(self, username, password):
        super().__init__()
        self.auth = (username, password)

    def rebuild_auth(self, prepared_request, response):
        headers = prepared_request.headers
        url = prepared_request.url
        if "Authorization" not in headers:
            if "urs.earthdata.nasa.gov" in url or "cddis.nasa.gov" in url:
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
    ):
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
                    self._download_file, url, fname, override_existing_files
                )
                if success and uncompress_files:
                    await asyncio.to_thread(
                        self._uncompress_gz,
                        self.output_dir / fname,
                        override_existing_files,
                    )

        tasks = [download_and_process_task(url, fname) for url, fname in all_targets]
        await asyncio.gather(*tasks)
        print("[*] All downloads completed succesfully")

    def _download_file(
        self, url: str, target_filename: str, override_existing_files: bool = True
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

        try:
            response = self.session.get(url, stream=True, allow_redirects=True)
            if response.status_code == 401:
                raise PermissionError("Error 401: invalid NASA Earthdata credentials")
            response.raise_for_status()

            first_chunk = next(response.iter_content(chunk_size=512))
            if first_chunk.startswith(b"<!") or b"<html" in first_chunk.lower():
                print(f"\n[!] Error: the server returned HTML page: {url}")
                return False

            with open(out_path, "wb") as f:
                f.write(first_chunk)
                for chunk in response.iter_content(chunk_size=8192):
                    f.write(chunk)

            print(f"[✓] File downloaded correctly: {out_path}")
            return True
        except Exception as e:
            print(f"\n[!] Error while downloading {target_filename}: {e}")
            return False

    def _uncompress_gz(self, gz_path: Path, override_existing_files: bool = True):
        decompressed_path = gz_path.with_suffix("")
        if decompressed_path.exists() and not override_existing_files:
            return
        with gzip.open(gz_path, "rb") as f_in:
            with open(decompressed_path, "wb") as f_out:
                shutil.copyfileobj(f_in, f_out)
        gz_path.unlink()
