// Host smoke test for the example card from stems.py. Use BT15B headers via -I.
// No timing, hardware, SD latency or analog output is simulated.
#include <cassert>
#include <cstdio>
#include <filesystem>
#include <fstream>
#include <string>

namespace fs = std::filesystem;
struct File {
    fs::path path;
    std::ifstream input;
    fs::directory_iterator entries;
    File() = default;
    explicit File(fs::path p) : path(p) {
        if (isDirectory()) entries = fs::directory_iterator(path);
        else input.open(path, std::ios::binary);
    }
    bool isDirectory() const { return fs::is_directory(path); }
    explicit operator bool() const { return input.is_open() || isDirectory(); }
    const char* name() const { return path.c_str() + path.parent_path().string().size() + 1; }
    size_t size() const { return fs::file_size(path); }
    bool seek(size_t pos) { return bool(input.seekg(pos)); }
    size_t read(void* buf, size_t n) {
        input.read(static_cast<char*>(buf), n);
        return input.gcount();
    }
    void close() { input.close(); }
    File openNextFile() {
        if (entries == fs::directory_iterator()) return File();
        auto next = entries->path();
        ++entries;
        return File(next);
    }
};
struct {
    fs::path root;
    File open(const char* path) { return File(root / fs::path(path).relative_path()); }
} SD;
struct { decltype(&std::printf) printf = std::printf; } Serial;
#define DMAMEM
constexpr int AUDIO_BLOCK_SAMPLES = 128;
unsigned micros() { return 0; }
struct audio_block_t { int16_t data[AUDIO_BLOCK_SAMPLES]; };
struct AudioStream {
    AudioStream(int, void*) {}
    virtual void update() = 0;
    audio_block_t* allocate() { return new audio_block_t; }
    void release(audio_block_t* block) { delete block; }
    void transmit(audio_block_t*, int) {}
};
#include "Engine.h"
#include "Catalog.h"

int main(int argc, char** argv) {
    if (argc != 2) return 2;
    SD.root = fs::absolute(argv[1]);
    scan14();
    assert(ns == 1 && nl == 1 && !skips && lists[0].count == 1);
    assert(resolve14(0, 0) == 0 && (songs[0].ch == 8 || songs[0].ch == 9));
    const uint8_t eight[] = {0, 0, 65, 130, 68, 136, 80, 160};
    const uint8_t nine[] = {64, 128, 65, 130, 68, 136, 80, 160, 192};
    assert(!memcmp(songs[0].route, songs[0].ch == 8 ? eight : nine, songs[0].ch));
    auto wav = SD.open("/BTRACK/library/0001/audio.wav");
    const auto error = parseWave(wav);
    if (error) return 1;
    memcpy(routes14, songs[0].route, sizeof routes14);
    defaults13();
    set13(build13(), true);
    TrackSource source;
    runState = PLAYING;
    while (runState == PLAYING) {
        while (refill(wav)) {}
        source.update();
        assert(!underruns && !poolErrors);
    }
    assert(runState == ENDED && consumed == frames);
    std::printf("tracks=%d playlists=%d skipped=%d frames=%u peaks:", ns, nl, skips, frames);
    for (int i = 0; i < 8; ++i) {
        assert(!clips13[i]);
        std::printf(" %u", peaks[i]);
    }
    std::puts(" clips=0");
}
