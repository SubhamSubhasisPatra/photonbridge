// PhotonBridge portable terminal transmitter (C++17, zero external dependencies).
//
// Build: make
// Usage: ./pbcli <source-path> [--fps 10] [--once] [--dry-run] [--cols 64] [--rows 32] [--payload-bytes 128]

#include <algorithm>
#include <array>
#include <chrono>
#include <csignal>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <iomanip>
#include <iostream>
#include <sstream>
#include <string>
#include <thread>
#include <vector>

namespace fs = std::filesystem;

static volatile std::sig_atomic_t g_running = 1;
static void handle_sigint(int) { g_running = 0; }

// Minimal self-contained SHA-256 (FIPS 180-4)
struct Sha256 {
    std::array<uint32_t, 8> h{0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                              0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19};
    uint64_t total_len = 0;
    std::vector<uint8_t> buf;

    static inline uint32_t rotr(uint32_t x, uint32_t n) { return (x >> n) | (x << (32 - n)); }

    void process(const uint8_t* block) {
        static constexpr uint32_t k[64] = {
            0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,
            0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,
            0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,
            0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,
            0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,
            0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,
            0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,
            0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2
        };
        uint32_t w[64]{};
        for (int i = 0; i < 16; ++i) {
            w[i] = (uint32_t(block[i * 4]) << 24) | (uint32_t(block[i * 4 + 1]) << 16) |
                   (uint32_t(block[i * 4 + 2]) << 8) | uint32_t(block[i * 4 + 3]);
        }
        for (int i = 16; i < 64; ++i) {
            uint32_t s0 = rotr(w[i - 15], 7) ^ rotr(w[i - 15], 18) ^ (w[i - 15] >> 3);
            uint32_t s1 = rotr(w[i - 2], 17) ^ rotr(w[i - 2], 19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16] + s0 + w[i - 7] + s1;
        }
        uint32_t a=h[0], b=h[1], c=h[2], d=h[3], e=h[4], f=h[5], g=h[6], hh=h[7];
        for (int i = 0; i < 64; ++i) {
            uint32_t S1 = rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25);
            uint32_t ch = (e & f) ^ (~e & g);
            uint32_t t1 = hh + S1 + ch + k[i] + w[i];
            uint32_t S0 = rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22);
            uint32_t maj = (a & b) ^ (a & c) ^ (b & c);
            uint32_t t2 = S0 + maj;
            hh=g; g=f; f=e; e=d+t1; d=c; c=b; b=a; a=t1+t2;
        }
        h[0]+=a; h[1]+=b; h[2]+=c; h[3]+=d; h[4]+=e; h[5]+=f; h[6]+=g; h[7]+=hh;
    }

    static std::string hex(const std::vector<uint8_t>& data) {
        Sha256 s;
        s.total_len = data.size();
        size_t i = 0;
        while (i + 64 <= data.size()) { s.process(data.data() + i); i += 64; }
        s.buf.assign(data.begin() + i, data.end());
        s.buf.push_back(0x80);
        while ((s.buf.size() % 64) != 56) s.buf.push_back(0);
        uint64_t bits = s.total_len * 8;
        for (int b = 7; b >= 0; --b) s.buf.push_back(uint8_t((bits >> (b * 8)) & 0xff));
        for (size_t j = 0; j < s.buf.size(); j += 64) s.process(s.buf.data() + j);
        std::ostringstream oss;
        oss << std::hex << std::setfill('0');
        for (uint32_t v : s.h) oss << std::setw(8) << v;
        return oss.str();
    }
};

static uint32_t crc32_ieee(const std::vector<uint8_t>& data, size_t len) {
    uint32_t crc = 0xffffffffu;
    for (size_t i = 0; i < len; ++i) {
        crc ^= data[i];
        for (int j = 0; j < 8; ++j) crc = (crc & 1u) ? (0xedb88320u ^ (crc >> 1)) : (crc >> 1);
    }
    return crc ^ 0xffffffffu;
}

static std::string json_escape(const std::string& s) {
    std::string out;
    for (char c : s) {
        if (c == '"' || c == '\\') { out.push_back('\\'); out.push_back(c); }
        else out.push_back(c);
    }
    return out;
}

static void put_be32(std::vector<uint8_t>& v, uint32_t x) {
    v.push_back(uint8_t((x >> 24) & 0xff));
    v.push_back(uint8_t((x >> 16) & 0xff));
    v.push_back(uint8_t((x >> 8) & 0xff));
    v.push_back(uint8_t(x & 0xff));
}

static void put_be16(std::vector<uint8_t>& v, uint16_t x) {
    v.push_back(uint8_t((x >> 8) & 0xff));
    v.push_back(uint8_t(x & 0xff));
}

static std::vector<uint8_t> read_file(const fs::path& p) {
    std::ifstream in(p, std::ios::binary);
    return std::vector<uint8_t>((std::istreambuf_iterator<char>(in)), std::istreambuf_iterator<char>());
}

struct Entry { std::string path; std::string sha256; size_t size; };

static std::string render_frame(const std::vector<uint8_t>& pkt, int cols, int rows) {
    static constexpr uint8_t finder[7][7] = {
        {1,1,1,1,1,1,1},{1,0,0,0,0,0,1},{1,0,1,1,1,0,1},
        {1,0,1,1,1,0,1},{1,0,1,1,1,0,1},{1,0,0,0,0,0,1},{1,1,1,1,1,1,1}
    };
    std::vector<uint8_t> grid(rows * cols, 0);
    std::vector<uint8_t> res(rows * cols, 0);
    int corners[4][2] = {{1,1},{1,cols-8},{rows-8,1},{rows-8,cols-8}};
    for (auto& co : corners) {
        int r0 = co[0], c0 = co[1];
        for (int dr = -1; dr <= 7; ++dr)
            for (int dc = -1; dc <= 7; ++dc) {
                int rr = r0 + dr, cc = c0 + dc;
                if (rr >= 0 && rr < rows && cc >= 0 && cc < cols) res[rr * cols + cc] = 1;
            }
        for (int dr = 0; dr < 7; ++dr)
            for (int dc = 0; dc < 7; ++dc)
                grid[(r0 + dr) * cols + (c0 + dc)] = finder[dr][dc];
    }
    size_t bi = 0, total_bits = pkt.size() * 8;
    for (int r = 1; r < rows - 1; ++r) {
        for (int c = 1; c < cols - 1; ++c) {
            if (res[r * cols + c]) continue;
            if (bi < total_bits) {
                grid[r * cols + c] = (pkt[bi / 8] >> (7 - (bi % 8))) & 1;
                ++bi;
            } else {
                grid[r * cols + c] = uint8_t((r + c) & 1);
            }
        }
    }
    std::string out;
    for (int r = 0; r < rows; r += 2) {
        if (r > 0) out.push_back('\n');
        for (int c = 0; c < cols; ++c) {
            uint8_t t = grid[r * cols + c];
            uint8_t b = (r + 1 < rows) ? grid[(r + 1) * cols + c] : 0;
            if (t && b) out += "\xe2\x96\x88";      // █
            else if (t) out += "\xe2\x96\x80";      // ▀
            else if (b) out += "\xe2\x96\x84";      // ▄
            else out.push_back(' ');
        }
    }
    return out;
}

int main(int argc, char** argv) {
    std::string source;
    double fps = 10.0;
    int cols = 64, rows = 32, payload_bytes = 128;
    bool once = false, dry_run = false;

    for (int i = 1; i < argc; ++i) {
        std::string a = argv[i];
        if (a == "--once") once = true;
        else if (a == "--dry-run") dry_run = true;
        else if (a == "--fps" && i + 1 < argc) fps = std::stod(argv[++i]);
        else if (a == "--cols" && i + 1 < argc) cols = std::stoi(argv[++i]);
        else if (a == "--rows" && i + 1 < argc) rows = std::stoi(argv[++i]);
        else if (a == "--payload-bytes" && i + 1 < argc) payload_bytes = std::stoi(argv[++i]);
        else if (a == "-h" || a == "--help") {
            std::cout << "Usage: pbcli <source-path> [--fps 10] [--cols 64] [--rows 32] [--payload-bytes 128] [--once] [--dry-run]\n";
            return 0;
        } else if (!a.empty() && a[0] != '-' && source.empty()) {
            source = a;
        } else {
            std::cerr << "error: unknown argument: " << a << "\n";
            return 2;
        }
    }
    if (source.empty()) {
        std::cerr << "error: missing <source-path>\n";
        return 2;
    }
    if (fps <= 0 || cols < 20 || rows < 20 || payload_bytes < 1 || payload_bytes > 65535) {
        std::cerr << "error: invalid option values\n";
        return 2;
    }
    fs::path src(source);
    if (!fs::exists(src)) {
        std::cerr << "error: source path not found: " << source << "\n";
        return 1;
    }

    std::vector<Entry> entries;
    std::vector<std::vector<uint8_t>> blobs;
    size_t raw_bytes = 0;

    if (fs::is_regular_file(src)) {
        auto data = read_file(src);
        entries.push_back({src.filename().string(), Sha256::hex(data), data.size()});
        raw_bytes += data.size();
        blobs.push_back(std::move(data));
    } else {
        std::string root_name = fs::absolute(src).lexically_normal().filename().string();
        std::vector<fs::path> files;
        for (const auto& d : fs::recursive_directory_iterator(src)) {
            if (d.is_regular_file()) files.push_back(d.path());
        }
        std::sort(files.begin(), files.end());
        for (const auto& p : files) {
            auto data = read_file(p);
            std::string rel = root_name + "/" + fs::relative(p, src).generic_string();
            entries.push_back({rel, Sha256::hex(data), data.size()});
            raw_bytes += data.size();
            blobs.push_back(std::move(data));
        }
    }

    std::ostringstream man;
    man << "{\"files\":[";
    for (size_t i = 0; i < entries.size(); ++i) {
        if (i) man << ",";
        man << "{\"path\":\"" << json_escape(entries[i].path) << "\",\"sha256\":\""
            << entries[i].sha256 << "\",\"size\":" << entries[i].size << "}";
    }
    man << "],\"total_bytes\":" << raw_bytes << ",\"version\":1}";
    std::string man_str = man.str();

    std::vector<uint8_t> container;
    put_be32(container, uint32_t(man_str.size()));
    container.insert(container.end(), man_str.begin(), man_str.end());
    for (const auto& b : blobs) container.insert(container.end(), b.begin(), b.end());

    std::string digest = Sha256::hex(container);
    std::string sid_hex = digest.substr(0, 8);
    uint32_t sid = uint32_t(std::stoul(sid_hex, nullptr, 16));

    std::vector<std::vector<uint8_t>> packets;
    size_t total_chunks = container.empty() ? 1 : (container.size() + payload_bytes - 1) / payload_bytes;
    for (size_t idx = 0; idx < total_chunks; ++idx) {
        size_t off = idx * payload_bytes;
        size_t len = std::min(size_t(payload_bytes), container.size() > off ? container.size() - off : 0);
        std::vector<uint8_t> pkt;
        pkt.push_back('P'); pkt.push_back('B'); pkt.push_back(1); pkt.push_back(0);
        put_be32(pkt, sid);
        put_be32(pkt, uint32_t(idx));
        put_be32(pkt, uint32_t(total_chunks));
        put_be16(pkt, uint16_t(len));
        if (len > 0) pkt.insert(pkt.end(), container.begin() + off, container.begin() + off + len);
        uint32_t crc = crc32_ieee(pkt, pkt.size());
        put_be32(pkt, crc);
        packets.push_back(std::move(pkt));
    }

    auto& p0 = packets[0];
    uint32_t first_crc = (uint32_t(p0[p0.size()-4]) << 24) | (uint32_t(p0[p0.size()-3]) << 16) |
                         (uint32_t(p0[p0.size()-2]) << 8) | uint32_t(p0[p0.size()-1]);

    if (dry_run) {
        std::cout << "PhotonBridge CLI (C++17)\n"
                  << "  source:          " << source << "\n"
                  << "  session_id:      " << sid_hex << "\n"
                  << "  files:           " << entries.size() << "\n"
                  << "  raw_bytes:       " << raw_bytes << "\n"
                  << "  container_bytes: " << container.size() << "\n"
                  << "  sha256:          " << digest << "\n"
                  << "  packets:         " << packets.size() << " (" << payload_bytes << " B payload/pkt)\n"
                  << "  first_crc32:     " << std::hex << std::setfill('0') << std::setw(8) << first_crc << std::dec << "\n"
                  << "  frame_grid:      " << cols << "x" << rows << " modules (" << cols << "x" << (rows + 1) / 2 << " chars)\n"
                  << std::fixed << std::setprecision(2)
                  << "  est_pass_time:   " << (double(packets.size()) / fps) << "s @ "
                  << std::setprecision(1) << fps << " fps\n";
        return 0;
    }

    std::signal(SIGINT, handle_sigint);
    auto interval = std::chrono::microseconds(int64_t(1e6 / fps));
    std::cout << "\x1b[?25l\x1b[2J" << std::flush;
    int pass = 1;
    while (g_running) {
        for (size_t i = 0; i < packets.size() && g_running; ++i) {
            auto t0 = std::chrono::steady_clock::now();
            std::string frame = render_frame(packets[i], cols, rows);
            std::ostringstream title;
            title << "PhotonBridge [cpp] · sid " << sid_hex << " · pass " << pass
                  << " · frame " << (i + 1) << "/" << packets.size() << " · "
                  << std::fixed << std::setprecision(1) << fps << " fps";
            std::cout << "\x1b]0;" << title.str() << "\x07\x1b[H\x1b[37;40m" << frame
                      << "\x1b[0m\n\x1b[K" << title.str() << "  (Ctrl+C to stop)" << std::flush;
            auto elapsed = std::chrono::steady_clock::now() - t0;
            if (elapsed < interval) std::this_thread::sleep_for(interval - elapsed);
        }
        if (once) break;
        ++pass;
    }
    std::cout << "\x1b[0m\x1b[?25h\n" << std::flush;
    return 0;
}
