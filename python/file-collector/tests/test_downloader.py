import gzip
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import requests

from file_collector.downloader import FileCollector


class FakeResponse:
    def __init__(self, status_code=200, chunks=()):
        self.status_code = status_code
        self.chunks = chunks

    def __enter__(self):
        return self

    def __exit__(self, *_):
        return False

    def raise_for_status(self):
        if self.status_code >= 400:
            raise requests.HTTPError(f"HTTP {self.status_code}", response=self)

    def iter_content(self, chunk_size):
        for chunk in self.chunks:
            if isinstance(chunk, Exception):
                raise chunk
            yield chunk


class FakeSession:
    def __init__(self, responses):
        self.responses = list(responses)
        self.calls = 0

    def get(self, *args, **kwargs):
        self.calls += 1
        response = self.responses.pop(0)
        if isinstance(response, Exception):
            raise response
        return response


class ExistingFileTests(unittest.TestCase):
    def setUp(self):
        self.tempdir = tempfile.TemporaryDirectory()
        self.addCleanup(self.tempdir.cleanup)
        self.output = Path(self.tempdir.name)
        self.collector = FileCollector("user", "password", self.output)
        self.gz_path = self.output / "sample.rnx.gz"
        self.plain_path = self.output / "sample.rnx"

    def test_uncompress_respects_override_setting(self):
        self.gz_path.write_bytes(gzip.compress(b"new data"))
        self.plain_path.write_bytes(b"old data")

        self.collector._uncompress_gz(self.gz_path, override_existing_files=False)
        self.assertEqual(self.plain_path.read_bytes(), b"old data")
        self.assertTrue(self.gz_path.exists())

        self.collector._uncompress_gz(self.gz_path, override_existing_files=True)
        self.assertEqual(self.plain_path.read_bytes(), b"new data")
        self.assertFalse(self.gz_path.exists())

    def test_existing_uncompressed_file_skips_download_when_overrides_disabled(self):
        self.plain_path.write_bytes(b"old data")
        self.assertFalse(
            self.collector._download_file(
                "https://example.invalid/sample.rnx.gz",
                "sample.rnx.gz",
                override_existing_files=False,
            )
        )
        self.assertFalse(self.gz_path.exists())

    def test_transient_server_error_is_retried(self):
        content = gzip.compress(b"downloaded data")
        session = FakeSession([FakeResponse(503), FakeResponse(chunks=[content])])
        self.collector.session = session

        with patch("file_collector.downloader.time.sleep") as sleep:
            self.assertTrue(self.collector._download_file("https://example.invalid/file", "sample.rnx.gz", max_retries=2))

        self.assertEqual(session.calls, 2)
        sleep.assert_called_once_with(1)
        self.assertEqual(gzip.decompress(self.gz_path.read_bytes()), b"downloaded data")

    def test_incomplete_stream_keeps_existing_file_until_retry_succeeds(self):
        old_content = gzip.compress(b"old data")
        new_content = gzip.compress(b"new data")
        self.gz_path.write_bytes(old_content)
        self.collector.session = FakeSession([
            FakeResponse(chunks=[new_content[:8], requests.exceptions.ChunkedEncodingError("connection lost")]),
            FakeResponse(chunks=[new_content]),
        ])

        with patch("file_collector.downloader.time.sleep"):
            self.assertTrue(self.collector._download_file("https://example.invalid/file", "sample.rnx.gz", max_retries=1))

        self.assertEqual(gzip.decompress(self.gz_path.read_bytes()), b"new data")
        self.assertEqual([path for path in self.output.iterdir() if path.suffix == ".part"], [])

    def test_not_found_is_not_retried(self):
        session = FakeSession([FakeResponse(404)])
        self.collector.session = session

        with patch("file_collector.downloader.time.sleep") as sleep:
            self.assertFalse(self.collector._download_file("https://example.invalid/file", "sample.rnx.gz", max_retries=3))

        self.assertEqual(session.calls, 1)
        sleep.assert_not_called()

    def test_zero_retries_makes_one_attempt(self):
        session = FakeSession([requests.ConnectionError("offline")])
        self.collector.session = session

        with patch("file_collector.downloader.time.sleep") as sleep:
            self.assertFalse(self.collector._download_file("https://example.invalid/file", "sample.rnx.gz", max_retries=0))

        self.assertEqual(session.calls, 1)
        sleep.assert_not_called()

    def test_corrupt_gzip_is_retried_without_replacing_existing_file(self):
        old_content = gzip.compress(b"old data")
        new_content = gzip.compress(b"new data")
        self.gz_path.write_bytes(old_content)
        session = FakeSession([
            FakeResponse(chunks=[new_content[:8]]),
            FakeResponse(chunks=[new_content]),
        ])
        self.collector.session = session

        with patch("file_collector.downloader.time.sleep") as sleep:
            self.assertTrue(self.collector._download_file("https://example.invalid/file", "sample.rnx.gz", max_retries=1))

        self.assertEqual(session.calls, 2)
        sleep.assert_called_once_with(1)
        self.assertEqual(gzip.decompress(self.gz_path.read_bytes()), b"new data")


if __name__ == "__main__":
    unittest.main()
