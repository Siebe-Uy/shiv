#!/usr/bin/env python3
"""Compress `vdata-history.bin` into the length/dict-prefixed LZMA2 stream
consumed by `shiv-repair::vdata_history::decode_packed_lzma2`.
"""

from __future__ import annotations

import argparse
import hashlib
import lzma
import os
import struct
import sys
import tempfile
from pathlib import Path

DEFAULT_INPUT = Path("crates/shiv-repair/assets/vdata-history.bin")
DEFAULT_OUTPUT = Path("crates/shiv-repair/assets/vdata-history.bin.lzma2")
DEFAULT_DICT_SIZE = 8 * 1024 * 1024
DEFAULT_PRESET = 6


def pack_bytes(raw: bytes, *, preset: int = DEFAULT_PRESET, dict_size: int = DEFAULT_DICT_SIZE) -> bytes:
    """Return `<raw_len:u32le><dict_size:u32le><raw lzma2 stream>` for `raw`."""
    if not raw:
        raise ValueError("input vdata-history.bin must not be empty")
    if len(raw) > 0xFFFF_FFFF:
        raise ValueError(f"input too large for u32 header: {len(raw)}")
    if dict_size <= 0 or dict_size > 0xFFFF_FFFF:
        raise ValueError(f"invalid dict_size: {dict_size}")

    compressed = lzma.compress(
        raw,
        format=lzma.FORMAT_RAW,
        filters=[
            {
                "id": lzma.FILTER_LZMA2,
                "preset": preset,
                "dict_size": dict_size,
            }
        ],
    )
    return struct.pack("<II", len(raw), dict_size) + compressed


def unpack_bytes(packed: bytes) -> tuple[bytes, int]:
    """Decode `<raw_len:u32le><dict_size:u32le><raw lzma2 stream>` back into `(raw, dict_size)`."""
    if len(packed) < 8:
        raise ValueError("packed data is shorter than 8-byte header")
    raw_len, dict_size = struct.unpack("<II", packed[:8])
    if raw_len == 0 or dict_size == 0:
        raise ValueError("packed header has zero length or dict_size")
    raw = lzma.decompress(
        packed[8:],
        format=lzma.FORMAT_RAW,
        filters=[{"id": lzma.FILTER_LZMA2, "dict_size": dict_size}],
    )
    if len(raw) != raw_len:
        raise ValueError(f"decompressed length {len(raw)} does not match header {raw_len}")
    return raw, dict_size


def write_atomic(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix=f".{path.name}.", suffix=".tmp", dir=path.parent)
    tmp_path = Path(tmp_name)
    try:
        with os.fdopen(fd, "wb") as handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.chmod(tmp_path, 0o644)
        os.replace(tmp_path, path)
    except Exception:
        tmp_path.unlink(missing_ok=True)
        raise


def pack_file(src: Path, dst: Path) -> tuple[int, int, str]:
    raw = src.read_bytes()
    packed = pack_bytes(raw)
    write_atomic(dst, packed)
    digest = hashlib.sha256(packed).hexdigest()
    return len(raw), len(packed), digest


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", nargs="?", default=str(DEFAULT_INPUT), help="Path to raw vdata-history.bin")
    parser.add_argument(
        "output",
        nargs="?",
        default=str(DEFAULT_OUTPUT),
        help="Path to write vdata-history.bin.lzma2",
    )
    args = parser.parse_args(argv)

    src = Path(args.input)
    dst = Path(args.output)
    raw_len, packed_len, digest = pack_file(src, dst)
    print(f"raw_len={raw_len} packed_len={packed_len} sha256={digest}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
