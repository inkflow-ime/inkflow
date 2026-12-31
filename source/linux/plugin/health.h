#pragma once
#include <algorithm>
#include <array>
#include <cstdint>
#include <sstream>
#include <string>

// Single writer on the Fcitx event loop. No event history, keys, text or application IDs.
struct Timings {
    std::array<uint64_t, 128> values{};
    uint64_t total = 0;
    void add(uint64_t us) { values[total++ % values.size()] = us; }
    void write(std::ostream &out) const {
        auto copy = values;
        const auto n = std::min<uint64_t>(total, copy.size());
        std::sort(copy.begin(), copy.begin() + n);
        auto at = [&](size_t pct) { return n ? copy[(n * pct - 1) / 100] : 0; };
        out << "{\"total\":" << total << ",\"n\":" << n << ",\"p50\":" << at(50)
            << ",\"p95\":" << at(95) << ",\"max\":" << at(100) << "}";
    }
};

struct Health {
    Timings keys, frames;
    uint64_t skipped = 0, fallback = 0, failures = 0, retries = 0, errors = 0;
    std::string status(int host, int panel, bool ready, bool bound, bool recovering,
                       bool personal, bool incognito, const std::string &mode,
                       const std::string &backend) const {
        std::ostringstream out;
        out << "{\"host\":" << host << ",\"panel\":" << panel << ",\"ready\":" << ready
            << ",\"bound\":" << bound << ",\"asleep\":0"
            << ",\"recovering\":" << recovering << ",\"personal\":" << personal
            << ",\"private\":" << incognito << ",\"skipped\":" << skipped
            << ",\"fallback\":" << fallback << ",\"failures\":" << failures
            << ",\"retries\":" << retries << ",\"errors\":" << errors << ",\"keys\":";
        keys.write(out);
        out << ",\"renderer\":\"" << mode << "\",\"backend\":\"" << backend
            << "\",\"frames\":";
        frames.write(out);
        out << "}";
        return out.str();
    }
};
