import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import java.util.stream.Stream;
import java.util.zip.CRC32;

/**
 * PhotonBridge portable terminal transmitter (Java 11+, zero external dependencies).
 *
 * Run directly without compiling:
 *   java PbCli.java <source-path> [--fps 10] [--once] [--dry-run] [--cols 64] [--rows 32] [--payload-bytes 128]
 */
public class PbCli {
    private static final int VERSION = 1;
    private static final int[][] FINDER = {
        {1, 1, 1, 1, 1, 1, 1},
        {1, 0, 0, 0, 0, 0, 1},
        {1, 0, 1, 1, 1, 0, 1},
        {1, 0, 1, 1, 1, 0, 1},
        {1, 0, 1, 1, 1, 0, 1},
        {1, 0, 0, 0, 0, 0, 1},
        {1, 1, 1, 1, 1, 1, 1},
    };

    private static String sha256Hex(byte[] data) throws Exception {
        MessageDigest md = MessageDigest.getInstance("SHA-256");
        byte[] hash = md.digest(data);
        StringBuilder sb = new StringBuilder(64);
        for (byte b : hash) {
            sb.append(String.format("%02x", b & 0xff));
        }
        return sb.toString();
    }

    private static String jsonEscape(String s) {
        return s.replace("\\", "\\\\").replace("\"", "\\\"");
    }

    private static String renderFrame(byte[] pkt, int cols, int rows) {
        int[][] grid = new int[rows][cols];
        boolean[][] reserved = new boolean[rows][cols];
        int[][] corners = {{1, 1}, {1, cols - 8}, {rows - 8, 1}, {rows - 8, cols - 8}};

        for (int[] co : corners) {
            int r0 = co[0], c0 = co[1];
            for (int dr = -1; dr <= 7; dr++) {
                for (int dc = -1; dc <= 7; dc++) {
                    int rr = r0 + dr, cc = c0 + dc;
                    if (rr >= 0 && rr < rows && cc >= 0 && cc < cols) {
                        reserved[rr][cc] = true;
                    }
                }
            }
            for (int dr = 0; dr < 7; dr++) {
                for (int dc = 0; dc < 7; dc++) {
                    grid[r0 + dr][c0 + dc] = FINDER[dr][dc];
                }
            }
        }

        int bitIdx = 0;
        int totalBits = pkt.length * 8;
        for (int r = 1; r < rows - 1; r++) {
            for (int c = 1; c < cols - 1; c++) {
                if (reserved[r][c]) continue;
                if (bitIdx < totalBits) {
                    grid[r][c] = ((pkt[bitIdx / 8] & 0xff) >>> (7 - (bitIdx % 8))) & 1;
                    bitIdx++;
                } else {
                    grid[r][c] = (r + c) & 1;
                }
            }
        }

        StringBuilder sb = new StringBuilder();
        for (int r = 0; r < rows; r += 2) {
            if (r > 0) sb.append('\n');
            for (int c = 0; c < cols; c++) {
                int t = grid[r][c];
                int b = (r + 1 < rows) ? grid[r + 1][c] : 0;
                if (t != 0 && b != 0) sb.append('\u2588');
                else if (t != 0) sb.append('\u2580');
                else if (b != 0) sb.append('\u2584');
                else sb.append(' ');
            }
        }
        return sb.toString();
    }

    public static void main(String[] args) throws Exception {
        String source = null;
        double fps = 10.0;
        int cols = 64, rows = 32, payloadBytes = 128;
        boolean once = false, dryRun = false;

        for (int i = 0; i < args.length; i++) {
            String a = args[i];
            if (a.equals("--once")) once = true;
            else if (a.equals("--dry-run")) dryRun = true;
            else if (a.equals("--fps")) fps = Double.parseDouble(args[++i]);
            else if (a.equals("--cols")) cols = Integer.parseInt(args[++i]);
            else if (a.equals("--rows")) rows = Integer.parseInt(args[++i]);
            else if (a.equals("--payload-bytes")) payloadBytes = Integer.parseInt(args[++i]);
            else if (a.equals("-h") || a.equals("--help")) {
                System.out.println("Usage: java PbCli.java <source-path> [--fps 10] [--cols 64] [--rows 32] [--payload-bytes 128] [--once] [--dry-run]");
                return;
            } else if (!a.startsWith("-") && source == null) {
                source = a;
            } else {
                System.err.println("error: unknown argument: " + a);
                System.exit(2);
            }
        }

        if (source == null) {
            System.err.println("error: missing <source-path>");
            System.exit(2);
        }
        Path src = Paths.get(source);
        if (!Files.exists(src)) {
            System.err.println("error: source path not found: " + source);
            System.exit(1);
        }

        List<String> fileJson = new ArrayList<>();
        List<byte[]> blobs = new ArrayList<>();
        long rawBytes = 0;

        if (Files.isRegularFile(src)) {
            byte[] data = Files.readAllBytes(src);
            fileJson.add(String.format("{\"path\":\"%s\",\"sha256\":\"%s\",\"size\":%d}",
                    jsonEscape(src.getFileName().toString()), sha256Hex(data), data.length));
            blobs.add(data);
            rawBytes += data.length;
        } else {
            String rootName = src.toAbsolutePath().normalize().getFileName().toString();
            List<Path> files = new ArrayList<>();
            try (Stream<Path> walk = Files.walk(src)) {
                walk.filter(Files::isRegularFile).forEach(files::add);
            }
            files.sort(Comparator.comparing(Path::toString));
            for (Path p : files) {
                byte[] data = Files.readAllBytes(p);
                String rel = rootName + "/" + src.relativize(p).toString().replace('\\', '/');
                fileJson.add(String.format("{\"path\":\"%s\",\"sha256\":\"%s\",\"size\":%d}",
                        jsonEscape(rel), sha256Hex(data), data.length));
                blobs.add(data);
                rawBytes += data.length;
            }
        }

        String manifest = "{\"files\":[" + String.join(",", fileJson) + "],\"total_bytes\":" + rawBytes + ",\"version\":" + VERSION + "}";
        byte[] manBytes = manifest.getBytes(StandardCharsets.UTF_8);

        ByteArrayOutputStream out = new ByteArrayOutputStream();
        out.write(ByteBuffer.allocate(4).putInt(manBytes.length).array());
        out.write(manBytes);
        for (byte[] b : blobs) out.write(b);
        byte[] container = out.toByteArray();

        String digest = sha256Hex(container);
        String sidHex = digest.substring(0, 8);
        int sid = (int) Long.parseLong(sidHex, 16);

        int totalChunks = container.length == 0 ? 1 : (container.length + payloadBytes - 1) / payloadBytes;
        List<byte[]> packets = new ArrayList<>(totalChunks);
        for (int idx = 0; idx < totalChunks; idx++) {
            int off = idx * payloadBytes;
            int len = Math.min(payloadBytes, Math.max(0, container.length - off));
            ByteBuffer bb = ByteBuffer.allocate(18 + len + 4);
            bb.put((byte) 'P').put((byte) 'B').put((byte) VERSION).put((byte) 0);
            bb.putInt(sid).putInt(idx).putInt(totalChunks).putShort((short) len);
            if (len > 0) bb.put(container, off, len);
            byte[] arr = bb.array();
            CRC32 crc = new CRC32();
            crc.update(arr, 0, 18 + len);
            bb.putInt((int) crc.getValue());
            packets.add(arr);
        }

        byte[] p0 = packets.get(0);
        int firstCrc = ByteBuffer.wrap(p0, p0.length - 4, 4).getInt();

        if (dryRun) {
            System.out.println("PhotonBridge CLI (Java)");
            System.out.println("  source:          " + source);
            System.out.println("  session_id:      " + sidHex);
            System.out.println("  files:           " + fileJson.size());
            System.out.println("  raw_bytes:       " + rawBytes);
            System.out.println("  container_bytes: " + container.length);
            System.out.println("  sha256:          " + digest);
            System.out.printf("  packets:         %d (%d B payload/pkt)%n", packets.size(), payloadBytes);
            System.out.printf("  first_crc32:     %08x%n", firstCrc);
            System.out.printf("  frame_grid:      %dx%d modules (%dx%d chars)%n", cols, rows, cols, (rows + 1) / 2);
            System.out.printf("  est_pass_time:   %.2fs @ %.1f fps%n", packets.size() / fps, fps);
            return;
        }

        long intervalNs = (long) (1_000_000_000.0 / fps);
        System.out.print("\u001b[?25l\u001b[2J");
        System.out.flush();
        try {
            int pass = 1;
            while (true) {
                for (int i = 0; i < packets.size(); i++) {
                    long t0 = System.nanoTime();
                    String frame = renderFrame(packets.get(i), cols, rows);
                    String title = String.format("PhotonBridge [java] · sid %s · pass %d · frame %d/%d · %.1f fps",
                            sidHex, pass, i + 1, packets.size(), fps);
                    System.out.print("\u001b]0;" + title + "\u0007\u001b[H\u001b[37;40m" + frame
                            + "\u001b[0m\n\u001b[K" + title + "  (Ctrl+C to stop)");
                    System.out.flush();
                    long waitNs = intervalNs - (System.nanoTime() - t0);
                    if (waitNs > 0) {
                        Thread.sleep(waitNs / 1_000_000L, (int) (waitNs % 1_000_000L));
                    }
                }
                if (once) break;
                pass++;
            }
        } catch (InterruptedException ignored) {
        } finally {
            System.out.print("\u001b[0m\u001b[?25h\n");
            System.out.flush();
        }
    }
}
