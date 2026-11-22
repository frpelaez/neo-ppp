import gzip
import tempfile
import unittest
from pathlib import Path

from file_collector.downloader import FileCollector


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


if __name__ == "__main__":
    unittest.main()
