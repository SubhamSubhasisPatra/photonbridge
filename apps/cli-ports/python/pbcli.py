#!/usr/bin/env python3
"""PhotonBridge portable terminal transmitter (Python, zero dependencies).

Usage:
    python3 pbcli.py <source-path> [--fps 10] [--once] [--dry-run] [--cols 64] [--rows 32] [--payload-bytes 128]
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import struct
import sys
import time
import zlib
from pathlib import Path

MAGIC = b"PB"
VERSION = 1
HEADER_FMT = ">2sBBIIIH"  # magic, ver, flags, session_id, frame_idx, total_frames, payload_len
HEADER_SIZE = struct.calcsize(HEADER_FMT)
CRC_SIZE = 4
FINDER_7X7 = [
    [1, 1, 1, 1, 1, 1, 1],
    [1, 0, 0, 0, 0, 0, 1],
    [1, 0, 1, 1, 1, 0, 1],
    [1, 0, 1, 1, 1, 0, 1],
    [1, 0, 1, 1, 1, 0, 1],
    [1, 0, 0, 0, 0, 0, 1],
    [1, 1, 1, 1, 1, 1, 1],
]


def collect_container(source: Path) -> tuple[bytes, dict]:
    """Pack a file or directory tree into a deterministic PB container."""
    if not source.exists():
        raise FileNotFoundError(f"source path not found: {source}")

    entries = []
    blobs: list[bytes] = []
    if source.is_file():
        data = source.read_bytes()
        entries.append({
            "path": source.name,
            "size": len(data),
            "sha256": hashlib.sha256(data).hexdigest(),
        })
        blobs.append(data)
    else:
        root_name = source.name
        for p in sorted(source.rglob("*")):
            if p.is_file():
                rel = f"{root_name}/{p.relative_to(source).as_posix()}"
                data = p.read_bytes()
                entries.append({
                    "path": rel,
                    "size": len(data),
                    "sha256": hashlib.sha256(data).hexdigest(),
                })
                blobs.append(data)

    raw_bytes = sum(e["size"] for e in entries)
    manifest = {"version": VERSION, "files": entries, "total_bytes": raw_bytes}
    manifest_bytes = json.dumps(manifest, separators=(",", ":"), sort_keys=True).encode("utf-8")
    container = struct.pack(">I", len(manifest_bytes)) + manifest_bytes + b"".join(blobs)
    container_sha = hashlib.sha256(container).hexdigest()
    session_id = int(container_sha[:8], 16)
    summary = {
        "source": str(source),
        "files": len(entries),
        "raw_bytes": raw_bytes,
        "container_bytes": len(container),
        "sha256": container_sha,
        "session_id": f"{session_id:08x}",
        "session_id_int": session_id,
    }
    return container, summary


def packetize(container: bytes, session_id: int, payload_bytes: int) -> list[bytes]:
    """Slice container bytes into CRC-32 protected PB packets."""
    chunks = [container[i : i + payload_bytes] for i in range(0, len(container), payload_bytes)] or [b""]
    total = len(chunks)
    packets: list[bytes] = []
    for idx, chunk in enumerate(chunks):
        hdr = struct.pack(HEADER_FMT, MAGIC, VERSION, 0, session_id, idx, total, len(chunk))
        body = hdr + chunk
        crc = zlib.crc32(body) & 0xFFFFFFFF
        packets.append(body + struct.pack(">I", crc))
    return packets


def build_grid(packet: bytes, cols: int, rows: int) -> list[list[int]]:
    """Map packet bits into a monochrome optical module grid with corner finders."""
    grid = [[0 for _ in range(cols)] for _ in range(rows)]

    # Draw 4 corner finders with 1-module quiet margin
    corners = [(1, 1), (1, cols - 8), (rows - 8, 1), (rows - 8, cols - 8)]
    reserved = set()
    for r0, c0 in corners:
        for dr in range(-1, 8):
            for dc in range(-1, 8):
                rr, cc = r0 + dr, c0 + dc
                if 0 <= rr < rows and 0 <= cc < cols:
                    reserved.add((rr, cc))
        for dr in range(7):
            for dc in range(7):
                grid[r0 + dr][c0 + dc] = FINDER_7X7[dr][dc]

    # Pack packet bits row-major into remaining data modules
    bits: list[int] = []
    for b in packet:
        for shift in range(7, -1, -1):
            bits.append((b >> shift) & 1)

    bi = 0
    for r in range(1, rows - 1):
        for c in range(1, cols - 1):
            if (r, c) in reserved:
                continue
            if bi < len(bits):
                grid[r][c] = bits[bi]
                bi += 1
            else:
                # Subtle deterministic checkerboard padding for visual balance
                grid[r][c] = (r + c) & 1
    return grid


def render_half_blocks(grid: list[list[int]]) -> str:
    """Render two module rows per terminal line using Unicode half blocks."""
    rows = len(grid)
    lines: list[str] = []
    for r in range(0, rows, 2):
        top = grid[r]
        bot = grid[r + 1] if r + 1 < rows else [0] * len(top)
        chars = []
        for t, b in zip(top, bot):
            if t and b:
                chars.append("█")
            elif t:
                chars.append("▀")
            elif b:
                chars.append("▄")
            else:
                chars.append(" ")
        lines.append("".join(chars))
    return "\n".join(lines)


def parse_args(argv: list[str]) -> argparse.Namespace:
    p = argparse.ArgumentParser(
        prog="pbcli.py",
        description="PhotonBridge portable optical terminal transmitter (Python, zero dependencies).",
    )
    p.add_argument("source", help="File or directory path to transmit")
    p.add_argument("--fps", type=float, default=10.0, help="Frames per second (default: 10)")
    p.add_argument("--cols", type=int, default=64, help="Module columns (default: 64)")
    p.add_argument("--rows", type=int, default=32, help="Module rows, even preferred (default: 32)")
    p.add_argument("--payload-bytes", type=int, default=128, help="Payload bytes per packet (default: 128)")
    p.add_argument("--once", action="store_true", help="Transmit one pass and exit")
    p.add_argument("--dry-run", action="store_true", help="Print packet summary and exit without drawing")
    return p.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(sys.argv[1:] if argv is None else argv)
    if args.fps <= 0:
        print("error: --fps must be > 0", file=sys.stderr)
        return 2
    if args.cols < 20 or args.rows < 20:
        print("error: --cols and --rows must be >= 20", file=sys.stderr)
        return 2
    if args.payload_bytes < 1 or args.payload_bytes > 65535:
        print("error: --payload-bytes must be 1..65535", file=sys.stderr)
        return 2

    try:
        container, summary = collect_container(Path(args.source))
    except Exception as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1

    packets = packetize(container, summary["session_id_int"], args.payload_bytes)
    first_crc = f"{struct.unpack('>I', packets[0][-4:])[0]:08x}"
    est_seconds = len(packets) / args.fps

    if args.dry_run:
        print("PhotonBridge CLI (Python)")
        print(f"  source:          {summary['source']}")
        print(f"  session_id:      {summary['session_id']}")
        print(f"  files:           {summary['files']}")
        print(f"  raw_bytes:       {summary['raw_bytes']}")
        print(f"  container_bytes: {summary['container_bytes']}")
        print(f"  sha256:          {summary['sha256']}")
        print(f"  packets:         {len(packets)} ({args.payload_bytes} B payload/pkt)")
        print(f"  first_crc32:     {first_crc}")
        print(f"  frame_grid:      {args.cols}x{args.rows} modules ({args.cols}x{(args.rows + 1)//2} chars)")
        print(f"  est_pass_time:   {est_seconds:.2f}s @ {args.fps:.1f} fps")
        return 0

    interval = 1.0 / args.fps
    sys.stdout.write("\x1b[?25l\x1b[2J")
    sys.stdout.flush()
    try:
        pass_num = 1
        while True:
            for idx, pkt in enumerate(packets):
                t0 = time.monotonic()
                grid = build_grid(pkt, args.cols, args.rows)
                frame_text = render_half_blocks(grid)
                title = (
                    f"PhotonBridge [py] · sid {summary['session_id']} · "
                    f"pass {pass_num} · frame {idx + 1}/{len(packets)} · {args.fps:.1f} fps"
                )
                sys.stdout.write(f"\x1b]0;{title}\x07\x1b[H\x1b[37;40m{frame_text}\x1b[0m\n")
                sys.stdout.write(f"\x1b[K{title}  (Ctrl+C to stop)")
                sys.stdout.flush()
                wait = interval - (time.monotonic() - t0)
                if wait > 0:
                    time.sleep(wait)
            if args.once:
                break
            pass_num += 1
    except KeyboardInterrupt:
        pass
    finally:
        sys.stdout.write("\x1b[0m\x1b[?25h\n")
        sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
