// A separate pool for large aligned blocks: GPU buffers (Switch only).
//
// Mesa (aligned_alloc), libdrm_nouveau (memalign) and FFmpeg's nvtegra decoder (aligned_alloc)
// take their GPU buffers from the malloc heap. During playback Mesa makes and frees a ~1.6 MB
// staging buffer for every uploaded frame (nvc0_miptree_transfer_map). Mixed with the rest of
// the program's small allocations, that churn cut the heap into pieces until one episode used
// up all 3 GiB while only ~400 MiB was in use (2026-11-29: found by wrapping _sbrk_r and logging the call chain of each heap growth).
//
// Shared by VidFox and NiuTV: keep the copies the same.
//
// The link wraps memalign / aligned_alloc / free / realloc (-Wl,--wrap=...). Aligned requests of
// kMinSize or more come from one region reserved at the first such request (a quarter of the
// process memory, 64 MiB..1 GiB: ~800 MiB in title mode, little in album mode); everything else,
// and anything that does not fit, goes to newlib's malloc as before. Blocks in the region are
// similar in size and freed soon, so freed space is reused instead of pushing a heap up.
//
// Called from any thread, sometimes inside other libraries' locks: no allocation here, only a
// static block table guarded by a libnx mutex.
#ifdef __SWITCH__

#include <switch.h>

#include <borealis.hpp>
#include <cstddef>
#include <cstdint>
#include <cstdlib>
#include <cstring>

extern "C" {
void* __real_memalign(size_t align, size_t size);
void* __real_aligned_alloc(size_t align, size_t size);
void __real_free(void* p);
void* __real_realloc(void* p, size_t size);
}

namespace {

constexpr size_t kMinSize = 256 * 1024;
constexpr size_t kGrain = 0x1000;  // every block starts and ends on a page
constexpr int kMaxBlocks = 4096;

struct Block {
    uintptr_t start;
    size_t size;
    bool used;
};

Mutex lock;
uintptr_t poolStart = 0, poolEnd = 0;
size_t poolSize = 0;
bool reserveTried = false;
Block blocks[kMaxBlocks];  // sorted by start, cover the region without gaps
int blockCount = 0;
size_t inUse = 0, peak = 0;
uint64_t served = 0, fallbacks = 0;

bool inPool(void* p) { return poolStart && (uintptr_t)p >= poolStart && (uintptr_t)p < poolEnd; }

void reserve() {
    reserveTried = true;
    u64 total = 0;
    svcGetInfo(&total, InfoType_TotalMemorySize, CUR_PROCESS_HANDLE, 0);
    size_t size = (size_t)(total / 4) & ~(size_t)((1 << 20) - 1);
    if (size < (64u << 20)) size = 64u << 20;
    if (size > (1024u << 20)) size = 1024u << 20;
    void* mem = __real_memalign(0x10000, size);
    if (!mem) return;
    poolSize = size;
    poolStart = (uintptr_t)mem;
    poolEnd = poolStart + size;
    blocks[0] = {poolStart, size, false};
    blockCount = 1;
}

void insertAt(int i, Block b) {
    memmove(&blocks[i + 1], &blocks[i], (blockCount - i) * sizeof(Block));
    blocks[i] = b;
    blockCount++;
}

void removeAt(int i) {
    memmove(&blocks[i], &blocks[i + 1], (blockCount - i - 1) * sizeof(Block));
    blockCount--;
}

// First fit. Returns nullptr when nothing fits (or the table is full).
void* poolAlloc(size_t align, size_t size) {
    if (align < kGrain) align = kGrain;
    size = (size + kGrain - 1) & ~(kGrain - 1);
    mutexLock(&lock);
    if (!reserveTried) reserve();
    void* res = nullptr;
    for (int i = 0; i < blockCount && poolStart; i++) {
        Block& b = blocks[i];
        if (b.used || b.size < size) continue;
        uintptr_t at = (b.start + align - 1) & ~(uintptr_t)(align - 1);
        size_t lead = at - b.start;
        if (lead + size > b.size) continue;
        if (blockCount + 2 > kMaxBlocks) break;
        size_t tail = b.size - lead - size;
        if (lead) {  // keep the space before the aligned start as a free block
            insertAt(i, {b.start, lead, false});
            i++;
        }
        blocks[i] = {at, size, true};
        if (tail) insertAt(i + 1, {at + size, tail, false});
        inUse += size;
        if (inUse > peak) peak = inUse;
        served++;
        res = (void*)at;
        break;
    }
    if (!res) fallbacks++;
    mutexUnlock(&lock);
    return res;
}

int findBlock(uintptr_t p) {
    int lo = 0, hi = blockCount - 1;
    while (lo <= hi) {
        int mid = (lo + hi) / 2;
        if (blocks[mid].start == p) return mid;
        if (blocks[mid].start < p) lo = mid + 1;
        else hi = mid - 1;
    }
    return -1;
}

size_t poolSizeOf(void* p) {
    mutexLock(&lock);
    int i = findBlock((uintptr_t)p);
    size_t n = i >= 0 ? blocks[i].size : 0;
    mutexUnlock(&lock);
    return n;
}

void poolFree(void* p) {
    mutexLock(&lock);
    int i = findBlock((uintptr_t)p);
    if (i >= 0 && blocks[i].used) {
        blocks[i].used = false;
        inUse -= blocks[i].size;
        if (i + 1 < blockCount && !blocks[i + 1].used) {
            blocks[i].size += blocks[i + 1].size;
            removeAt(i + 1);
        }
        if (i > 0 && !blocks[i - 1].used) {
            blocks[i - 1].size += blocks[i].size;
            removeAt(i);
        }
    }
    mutexUnlock(&lock);
}

}  // namespace

extern "C" {

void* __wrap_memalign(size_t align, size_t size) {
    if (size >= kMinSize)
        if (void* p = poolAlloc(align, size)) return p;
    return __real_memalign(align, size);
}

void* __wrap_aligned_alloc(size_t align, size_t size) {
    if (size >= kMinSize)
        if (void* p = poolAlloc(align, size)) return p;
    return __real_aligned_alloc(align, size);
}

void __wrap_free(void* p) {
    if (inPool(p)) poolFree(p);
    else __real_free(p);
}

void* __wrap_realloc(void* p, size_t size) {
    if (!inPool(p)) return __real_realloc(p, size);
    // Rare: a pooled block resized. Move it to the ordinary heap.
    size_t old = poolSizeOf(p);
    void* n = malloc(size);  // malloc is not wrapped
    if (!n) return nullptr;
    memcpy(n, p, old < size ? old : size);
    poolFree(p);
    return n;
}

}  // extern "C"

void heapPoolLog() {
    mutexLock(&lock);
    size_t use = inUse, pk = peak;
    uint64_t sv = served, fb = fallbacks;
    int n = blockCount;
    mutexUnlock(&lock);
    brls::Logger::info("gpupool: {} MiB in use (peak {}) of {}, {} blocks, {} served, {} sent to the heap (did not fit)",
                       use >> 20, pk >> 20, poolSize >> 20, n, sv, fb);
}

#else
void heapPoolLog() {}
#endif
