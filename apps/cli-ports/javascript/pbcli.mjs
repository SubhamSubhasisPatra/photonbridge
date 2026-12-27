#!/usr/bin/env node
/**
 * PhotonBridge portable terminal transmitter (JavaScript / Node.js, zero dependencies).
 *
 * Usage:
 *   node pbcli.mjs <source-path> [--fps 10] [--once] [--dry-run] [--cols 64] [--rows 32] [--payload-bytes 128]
 */

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";

const MAGIC = Buffer.from("PB", "ascii");
const VERSION = 1;
const FINDER_7X7 = [
  [1, 1, 1, 1, 1, 1, 1],
  [1, 0, 0, 0, 0, 0, 1],
  [1, 0, 1, 1, 1, 0, 1],
  [1, 0, 1, 1, 1, 0, 1],
  [1, 0, 1, 1, 1, 0, 1],
  [1, 0, 0, 0, 0, 0, 1],
  [1, 1, 1, 1, 1, 1, 1],
];

// IEEE 802.3 CRC-32 lookup table
const CRC_TABLE = new Uint32Array(256);
for (let i = 0; i < 256; i++) {
  let c = i;
  for (let j = 0; j < 8; j++) {
    c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  }
  CRC_TABLE[i] = c >>> 0;
}

function crc32(buf) {
  let crc = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    crc = CRC_TABLE[(crc ^ buf[i]) & 0xff] ^ (crc >>> 8);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function sha256Hex(buf) {
  return crypto.createHash("sha256").update(buf).digest("hex");
}

function walkFiles(rootDir, basePrefix) {
  const results = [];
  const items = fs.readdirSync(rootDir, { withFileTypes: true }).sort((a, b) =>
    a.name.localeCompare(b.name)
  );
  for (const item of items) {
    const full = path.join(rootDir, item.name);
    const rel = `${basePrefix}/${item.name}`;
    if (item.isDirectory()) {
      results.push(...walkFiles(full, rel));
    } else if (item.isFile()) {
      results.push({ full, rel });
    }
  }
  return results;
}

function collectContainer(sourcePath) {
  if (!fs.existsSync(sourcePath)) {
    throw new Error(`source path not found: ${sourcePath}`);
  }
  const stat = fs.statSync(sourcePath);
  const entries = [];
  const blobs = [];

  if (stat.isFile()) {
    const data = fs.readFileSync(sourcePath);
    entries.push({ path: path.basename(sourcePath), sha256: sha256Hex(data), size: data.length });
    blobs.push(data);
  } else {
    const base = path.basename(path.resolve(sourcePath));
    for (const file of walkFiles(sourcePath, base)) {
      const data = fs.readFileSync(file.full);
      entries.push({ path: file.rel, sha256: sha256Hex(data), size: data.length });
      blobs.push(data);
    }
  }

  const rawBytes = entries.reduce((acc, e) => acc + e.size, 0);
  const manifest = JSON.stringify({ files: entries, total_bytes: rawBytes, version: VERSION });
  const manifestBuf = Buffer.from(manifest, "utf8");
  const lenBuf = Buffer.alloc(4);
  lenBuf.writeUInt32BE(manifestBuf.length, 0);
  const container = Buffer.concat([lenBuf, manifestBuf, ...blobs]);
  const digest = sha256Hex(container);
  const sessionId = parseInt(digest.slice(0, 8), 16) >>> 0;

  return {
    container,
    summary: {
      source: sourcePath,
      files: entries.length,
      rawBytes,
      containerBytes: container.length,
      sha256: digest,
      sessionIdHex: digest.slice(0, 8),
      sessionId,
    },
  };
}

function packetize(container, sessionId, payloadBytes) {
  const chunks = [];
  for (let i = 0; i < container.length; i += payloadBytes) {
    chunks.push(container.subarray(i, Math.min(i + payloadBytes, container.length)));
  }
  if (chunks.length === 0) chunks.push(Buffer.alloc(0));
  const total = chunks.length;

  return chunks.map((chunk, idx) => {
    const hdr = Buffer.alloc(18);
    MAGIC.copy(hdr, 0);
    hdr.writeUInt8(VERSION, 2);
    hdr.writeUInt8(0, 3);
    hdr.writeUInt32BE(sessionId, 4);
    hdr.writeUInt32BE(idx, 8);
    hdr.writeUInt32BE(total, 12);
    hdr.writeUInt16BE(chunk.length, 16);
    const body = Buffer.concat([hdr, chunk]);
    const crcBuf = Buffer.alloc(4);
    crcBuf.writeUInt32BE(crc32(body), 0);
    return Buffer.concat([body, crcBuf]);
  });
}

function buildGrid(packet, cols, rows) {
  const grid = Array.from({ length: rows }, () => new Uint8Array(cols));
  const reserved = new Set();
  const corners = [
    [1, 1],
    [1, cols - 8],
    [rows - 8, 1],
    [rows - 8, cols - 8],
  ];

  for (const [r0, c0] of corners) {
    for (let dr = -1; dr <= 7; dr++) {
      for (let dc = -1; dc <= 7; dc++) {
        const rr = r0 + dr;
        const cc = c0 + dc;
        if (rr >= 0 && rr < rows && cc >= 0 && cc < cols) {
          reserved.add(rr * cols + cc);
        }
      }
    }
    for (let dr = 0; dr < 7; dr++) {
      for (let dc = 0; dc < 7; dc++) {
        grid[r0 + dr][c0 + dc] = FINDER_7X7[dr][dc];
      }
    }
  }

  let bitIdx = 0;
  const totalBits = packet.length * 8;
  for (let r = 1; r < rows - 1; r++) {
    for (let c = 1; c < cols - 1; c++) {
      if (reserved.has(r * cols + c)) continue;
      if (bitIdx < totalBits) {
        const byte = packet[bitIdx >>> 3];
        const shift = 7 - (bitIdx & 7);
        grid[r][c] = (byte >>> shift) & 1;
        bitIdx++;
      } else {
        grid[r][c] = (r + c) & 1;
      }
    }
  }
  return grid;
}

function renderHalfBlocks(grid) {
  const rows = grid.length;
  const cols = grid[0].length;
  const lines = [];
  for (let r = 0; r < rows; r += 2) {
    let line = "";
    const top = grid[r];
    const bot = r + 1 < rows ? grid[r + 1] : null;
    for (let c = 0; c < cols; c++) {
      const t = top[c];
      const b = bot ? bot[c] : 0;
      line += t && b ? "█" : t ? "▀" : b ? "▄" : " ";
    }
    lines.push(line);
  }
  return lines.join("\n");
}

function parseArgs(argv) {
  const opts = { source: null, fps: 10, cols: 64, rows: 32, payloadBytes: 128, once: false, dryRun: false };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--once") opts.once = true;
    else if (a === "--dry-run") opts.dryRun = true;
    else if (a === "--fps") opts.fps = Number(argv[++i]);
    else if (a === "--cols") opts.cols = Number(argv[++i]);
    else if (a === "--rows") opts.rows = Number(argv[++i]);
    else if (a === "--payload-bytes") opts.payloadBytes = Number(argv[++i]);
    else if (a === "-h" || a === "--help") {
      console.log("Usage: node pbcli.mjs <source-path> [--fps 10] [--cols 64] [--rows 32] [--payload-bytes 128] [--once] [--dry-run]");
      process.exit(0);
    } else if (!a.startsWith("-") && !opts.source) {
      opts.source = a;
    } else {
      throw new Error(`unknown argument: ${a}`);
    }
  }
  if (!opts.source) throw new Error("missing <source-path>");
  if (!(opts.fps > 0)) throw new Error("--fps must be > 0");
  if (opts.cols < 20 || opts.rows < 20) throw new Error("--cols and --rows must be >= 20");
  if (opts.payloadBytes < 1 || opts.payloadBytes > 65535) throw new Error("--payload-bytes must be 1..65535");
  return opts;
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const { container, summary } = collectContainer(opts.source);
  const packets = packetize(container, summary.sessionId, opts.payloadBytes);
  const firstCrc = packets[0].readUInt32BE(packets[0].length - 4).toString(16).padStart(8, "0");

  if (opts.dryRun) {
    console.log("PhotonBridge CLI (JavaScript)");
    console.log(`  source:          ${summary.source}`);
    console.log(`  session_id:      ${summary.sessionIdHex}`);
    console.log(`  files:           ${summary.files}`);
    console.log(`  raw_bytes:       ${summary.rawBytes}`);
    console.log(`  container_bytes: ${summary.containerBytes}`);
    console.log(`  sha256:          ${summary.sha256}`);
    console.log(`  packets:         ${packets.length} (${opts.payloadBytes} B payload/pkt)`);
    console.log(`  first_crc32:     ${firstCrc}`);
    console.log(`  frame_grid:      ${opts.cols}x${opts.rows} modules (${opts.cols}x${Math.ceil(opts.rows / 2)} chars)`);
    console.log(`  est_pass_time:   ${(packets.length / opts.fps).toFixed(2)}s @ ${opts.fps.toFixed(1)} fps`);
    return;
  }

  let running = true;
  process.on("SIGINT", () => {
    running = false;
  });

  const intervalMs = 1000 / opts.fps;
  process.stdout.write("\x1b[?25l\x1b[2J");
  try {
    let pass = 1;
    while (running) {
      for (let i = 0; i < packets.length && running; i++) {
        const t0 = performance.now();
        const frame = renderHalfBlocks(buildGrid(packets[i], opts.cols, opts.rows));
        const title = `PhotonBridge [js] · sid ${summary.sessionIdHex} · pass ${pass} · frame ${i + 1}/${packets.length} · ${opts.fps.toFixed(1)} fps`;
        process.stdout.write(`\x1b]0;${title}\x07\x1b[H\x1b[37;40m${frame}\x1b[0m\n\x1b[K${title}  (Ctrl+C to stop)`);
        const wait = intervalMs - (performance.now() - t0);
        if (wait > 0) await sleep(wait);
      }
      if (opts.once) break;
      pass++;
    }
  } finally {
    process.stdout.write("\x1b[0m\x1b[?25h\n");
  }
}

main().catch((err) => {
  console.error(`error: ${err.message}`);
  process.exit(1);
});
