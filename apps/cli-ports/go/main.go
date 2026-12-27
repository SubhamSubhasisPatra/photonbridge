// PhotonBridge portable terminal transmitter (Go, zero external dependencies).
//
// Usage:
//   go run . <source-path> [--fps 10] [--once] [--dry-run] [--cols 64] [--rows 32] [--payload-bytes 128]
package main

import (
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"flag"
	"fmt"
	"hash/crc32"
	"io/fs"
	"os"
	"os/signal"
	"path/filepath"
	"sort"
	"strings"
	"syscall"
	"time"
)

const (
	magic   = "PB"
	version = 1
)

var finder7x7 = [7][7]uint8{
	{1, 1, 1, 1, 1, 1, 1},
	{1, 0, 0, 0, 0, 0, 1},
	{1, 0, 1, 1, 1, 0, 1},
	{1, 0, 1, 1, 1, 0, 1},
	{1, 0, 1, 1, 1, 0, 1},
	{1, 0, 0, 0, 0, 0, 1},
	{1, 1, 1, 1, 1, 1, 1},
}

// Field order matches canonical sorted JSON across all cli-ports languages.
type manifestEntry struct {
	Path   string `json:"path"`
	Sha256 string `json:"sha256"`
	Size   int    `json:"size"`
}

type manifestDoc struct {
	Files      []manifestEntry `json:"files"`
	TotalBytes int             `json:"total_bytes"`
	Version    int             `json:"version"`
}

type summary struct {
	source         string
	files          int
	rawBytes       int
	containerBytes int
	sha256Hex      string
	sessionIDHex   string
	sessionID      uint32
}

func shaHex(data []byte) string {
	sum := sha256.Sum256(data)
	return hex.EncodeToString(sum[:])
}

func collectContainer(source string) ([]byte, summary, error) {
	info, err := os.Stat(source)
	if err != nil {
		return nil, summary{}, fmt.Errorf("source path not found: %s", source)
	}

	var entries []manifestEntry
	var blobs [][]byte
	rawBytes := 0

	if info.Mode().IsRegular() {
		data, err := os.ReadFile(source)
		if err != nil {
			return nil, summary{}, err
		}
		entries = append(entries, manifestEntry{Path: filepath.Base(source), Sha256: shaHex(data), Size: len(data)})
		blobs = append(blobs, data)
		rawBytes += len(data)
	} else {
		rootName := filepath.Base(filepath.Clean(source))
		var paths []string
		err := filepath.WalkDir(source, func(p string, d fs.DirEntry, err error) error {
			if err != nil {
				return err
			}
			if !d.IsDir() && d.Type().IsRegular() {
				paths = append(paths, p)
			}
			return nil
		})
		if err != nil {
			return nil, summary{}, err
		}
		sort.Strings(paths)
		for _, p := range paths {
			rel, _ := filepath.Rel(source, p)
			data, err := os.ReadFile(p)
			if err != nil {
				return nil, summary{}, err
			}
			entries = append(entries, manifestEntry{
				Path:   rootName + "/" + filepath.ToSlash(rel),
				Sha256: shaHex(data),
				Size:   len(data),
			})
			blobs = append(blobs, data)
			rawBytes += len(data)
		}
	}

	manifestBytes, err := json.Marshal(manifestDoc{Files: entries, TotalBytes: rawBytes, Version: version})
	if err != nil {
		return nil, summary{}, err
	}

	container := make([]byte, 4+len(manifestBytes)+rawBytes)
	binary.BigEndian.PutUint32(container[0:4], uint32(len(manifestBytes)))
	pos := 4 + copy(container[4:], manifestBytes)
	for _, b := range blobs {
		pos += copy(container[pos:], b)
	}

	digest := shaHex(container)
	sid := binary.BigEndian.Uint32(func() []byte { h := sha256.Sum256(container); return h[:4] }())

	return container, summary{
		source:         source,
		files:          len(entries),
		rawBytes:       rawBytes,
		containerBytes: len(container),
		sha256Hex:      digest,
		sessionIDHex:   digest[:8],
		sessionID:      sid,
	}, nil
}

func packetize(container []byte, sessionID uint32, payloadBytes int) [][]byte {
	var chunks [][]byte
	for i := 0; i < len(container); i += payloadBytes {
		end := i + payloadBytes
		if end > len(container) {
			end = len(container)
		}
		chunks = append(chunks, container[i:end])
	}
	if len(chunks) == 0 {
		chunks = [][]byte{{}}
	}

	total := uint32(len(chunks))
	packets := make([][]byte, len(chunks))
	for i, chunk := range chunks {
		pkt := make([]byte, 18+len(chunk)+4)
		copy(pkt[0:2], magic)
		pkt[2] = version
		pkt[3] = 0
		binary.BigEndian.PutUint32(pkt[4:8], sessionID)
		binary.BigEndian.PutUint32(pkt[8:12], uint32(i))
		binary.BigEndian.PutUint32(pkt[12:16], total)
		binary.BigEndian.PutUint16(pkt[16:18], uint16(len(chunk)))
		copy(pkt[18:], chunk)
		crc := crc32.ChecksumIEEE(pkt[:18+len(chunk)])
		binary.BigEndian.PutUint32(pkt[18+len(chunk):], crc)
		packets[i] = pkt
	}
	return packets
}

func buildGrid(pkt []byte, cols, rows int) [][]uint8 {
	grid := make([][]uint8, rows)
	for r := range grid {
		grid[r] = make([]uint8, cols)
	}
	reserved := make([]bool, rows*cols)
	corners := [][2]int{{1, 1}, {1, cols - 8}, {rows - 8, 1}, {rows - 8, cols - 8}}
	for _, c := range corners {
		r0, c0 := c[0], c[1]
		for dr := -1; dr <= 7; dr++ {
			for dc := -1; dc <= 7; dc++ {
				rr, cc := r0+dr, c0+dc
				if rr >= 0 && rr < rows && cc >= 0 && cc < cols {
					reserved[rr*cols+cc] = true
				}
			}
		}
		for dr := 0; dr < 7; dr++ {
			for dc := 0; dc < 7; dc++ {
				grid[r0+dr][c0+dc] = finder7x7[dr][dc]
			}
		}
	}

	bitIdx := 0
	totalBits := len(pkt) * 8
	for r := 1; r < rows-1; r++ {
		for c := 1; c < cols-1; c++ {
			if reserved[r*cols+c] {
				continue
			}
			if bitIdx < totalBits {
				grid[r][c] = (pkt[bitIdx/8] >> uint(7-(bitIdx%8))) & 1
				bitIdx++
			} else {
				grid[r][c] = uint8((r + c) & 1)
			}
		}
	}
	return grid
}

func renderHalfBlocks(grid [][]uint8) string {
	var sb strings.Builder
	rows := len(grid)
	cols := len(grid[0])
	for r := 0; r < rows; r += 2 {
		if r > 0 {
			sb.WriteByte('\n')
		}
		for c := 0; c < cols; c++ {
			t := grid[r][c]
			var b uint8
			if r+1 < rows {
				b = grid[r+1][c]
			}
			switch {
			case t != 0 && b != 0:
				sb.WriteString("█")
			case t != 0:
				sb.WriteString("▀")
			case b != 0:
				sb.WriteString("▄")
			default:
				sb.WriteByte(' ')
			}
		}
	}
	return sb.String()
}

func main() {
	fps := flag.Float64("fps", 10, "Frames per second")
	cols := flag.Int("cols", 64, "Module columns")
	rows := flag.Int("rows", 32, "Module rows")
	payloadBytes := flag.Int("payload-bytes", 128, "Payload bytes per packet")
	once := flag.Bool("once", false, "Transmit one pass and exit")
	dryRun := flag.Bool("dry-run", false, "Print packet summary and exit")
	// Reorder args so flags work both before and after <source-path>.
	var flagArgs, posArgs []string
	for i := 1; i < len(os.Args); i++ {
		a := os.Args[i]
		if strings.HasPrefix(a, "-") {
			flagArgs = append(flagArgs, a)
			if (a == "--fps" || a == "-fps" || a == "--cols" || a == "-cols" || a == "--rows" || a == "-rows" || a == "--payload-bytes" || a == "-payload-bytes") && i+1 < len(os.Args) {
				i++
				flagArgs = append(flagArgs, os.Args[i])
			}
		} else {
			posArgs = append(posArgs, a)
		}
	}
	_ = flag.CommandLine.Parse(append(flagArgs, posArgs...))

	if flag.NArg() < 1 {
		fmt.Fprintln(os.Stderr, "Usage: pbcli <source-path> [--fps 10] [--cols 64] [--rows 32] [--payload-bytes 128] [--once] [--dry-run]")
		os.Exit(2)
	}
	if *fps <= 0 || *cols < 20 || *rows < 20 || *payloadBytes < 1 || *payloadBytes > 65535 {
		fmt.Fprintln(os.Stderr, "error: invalid option values")
		os.Exit(2)
	}

	container, sum, err := collectContainer(flag.Arg(0))
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: %v\n", err)
		os.Exit(1)
	}
	packets := packetize(container, sum.sessionID, *payloadBytes)
	firstCRC := binary.BigEndian.Uint32(packets[0][len(packets[0])-4:])

	if *dryRun {
		fmt.Println("PhotonBridge CLI (Go)")
		fmt.Printf("  source:          %s\n", sum.source)
		fmt.Printf("  session_id:      %s\n", sum.sessionIDHex)
		fmt.Printf("  files:           %d\n", sum.files)
		fmt.Printf("  raw_bytes:       %d\n", sum.rawBytes)
		fmt.Printf("  container_bytes: %d\n", sum.containerBytes)
		fmt.Printf("  sha256:          %s\n", sum.sha256Hex)
		fmt.Printf("  packets:         %d (%d B payload/pkt)\n", len(packets), *payloadBytes)
		fmt.Printf("  first_crc32:     %08x\n", firstCRC)
		fmt.Printf("  frame_grid:      %dx%d modules (%dx%d chars)\n", *cols, *rows, *cols, (*rows+1)/2)
		fmt.Printf("  est_pass_time:   %.2fs @ %.1f fps\n", float64(len(packets))/(*fps), *fps)
		return
	}

	sigCh := make(chan os.Signal, 1)
	signal.Notify(sigCh, os.Interrupt, syscall.SIGTERM)
	running := true
	go func() {
		<-sigCh
		running = false
	}()

	interval := time.Duration(float64(time.Second) / (*fps))
	fmt.Print("\x1b[?25l\x1b[2J")
	defer fmt.Print("\x1b[0m\x1b[?25h\n")

	pass := 1
	for running {
		for i, pkt := range packets {
			if !running {
				break
			}
			t0 := time.Now()
			frame := renderHalfBlocks(buildGrid(pkt, *cols, *rows))
			title := fmt.Sprintf("PhotonBridge [go] · sid %s · pass %d · frame %d/%d · %.1f fps", sum.sessionIDHex, pass, i+1, len(packets), *fps)
			fmt.Printf("\x1b]0;%s\x07\x1b[H\x1b[37;40m%s\x1b[0m\n\x1b[K%s  (Ctrl+C to stop)", title, frame, title)
			if wait := interval - time.Since(t0); wait > 0 {
				time.Sleep(wait)
			}
		}
		if *once {
			break
		}
		pass++
	}
}
