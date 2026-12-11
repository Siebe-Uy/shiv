#!/usr/bin/env python3
"""Tests for `scripts/pack_vdata_history.py`."""

from __future__ import annotations

import hashlib
import struct
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import pack_vdata_history  # noqa: E402


class PackVdataHistoryTests(unittest.TestCase):
    def test_pack_unpack_roundtrip_and_determinism(self) -> None:
        sample = b"DMMVDH03" + (b"\x01\x02\x03\x04example/table.vdata_c" * 128)
        packed_a = pack_vdata_history.pack_bytes(sample)
        packed_b = pack_vdata_history.pack_bytes(sample)
        self.assertEqual(packed_a, packed_b)

        raw_len, dict_size = struct.unpack("<II", packed_a[:8])
        self.assertEqual(raw_len, len(sample))
        self.assertEqual(dict_size, pack_vdata_history.DEFAULT_DICT_SIZE)

        restored, decoded_dict = pack_vdata_history.unpack_bytes(packed_a)
        self.assertEqual(decoded_dict, dict_size)
        self.assertEqual(restored, sample)

    def test_pack_file_writes_atomically_and_reports_sha256(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            src = tmp_dir / "vdata-history.bin"
            dst = tmp_dir / "nested" / "vdata-history.bin.lzma2"
            payload = b"DMMVDH03payload-bytes" * 64
            src.write_bytes(payload)

            raw_len, packed_len, digest = pack_vdata_history.pack_file(src, dst)
            self.assertEqual(raw_len, len(payload))
            written = dst.read_bytes()
            self.assertEqual(packed_len, len(written))
            self.assertEqual(digest, hashlib.sha256(written).hexdigest())
            self.assertEqual(pack_vdata_history.unpack_bytes(written)[0], payload)

    def test_rejects_empty_input_and_corrupt_header(self) -> None:
        with self.assertRaises(ValueError):
            pack_vdata_history.pack_bytes(b"")
        with self.assertRaises(ValueError):
            pack_vdata_history.unpack_bytes(b"short")
        with self.assertRaises(ValueError):
            pack_vdata_history.unpack_bytes(struct.pack("<II", 0, 8192))


if __name__ == "__main__":
    unittest.main()
