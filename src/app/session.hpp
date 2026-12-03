#pragma once

#include <cstdint>
#include <string>
#include <vector>

#include "core/engine.hpp"

// The Search tab's parallel search across every enabled source. The state and the worker
// pool live in the Rust core (rust/src/search.rs); this is a handle to its shared session.
struct SourceResult {
    std::string rule;
    std::vector<kz::SearchItem> items;
    std::string error;
};

class SearchSession {
public:
    static SearchSession& instance();

    void start(const std::string& keyword);
    uint64_t version() const;

    struct State {
        std::string keyword;
        int finished = 0, total = 0;
        std::vector<SourceResult> results;  // completion order, from the requested index on
    };
    // Only results from index `from` on are copied, so polling stays cheap.
    State state(size_t from) const;
    std::string keyword() const { return state(SIZE_MAX).keyword; }

private:
    // One shared session per mode (ids 1-3 in the core).
    static uint64_t global();
};
