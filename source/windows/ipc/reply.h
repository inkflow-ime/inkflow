#pragma once
#include "../../bindings/generated/pipe.h"
#include <array>
#include <cstdint>
#include <cstring>
#include <vector>

namespace inkflow {
// The input pipe is a byte stream. Read the exact header before requesting the body.
// Only large replies need heap storage on the host application's UI thread.
template<class Read, class Consume>
bool readReply(Read read, Consume consume) {
    auto exact = [&](unsigned char *data, uint32_t size) {
        while (size) {
            auto n = read(data, size);
            if (!n || n > size) return false;
            data += n;
            size -= n;
        }
        return true;
    };
    uint32_t header[2]{};
    if (!exact(reinterpret_cast<unsigned char *>(header), sizeof(header)) ||
        std::memcmp(header, INK_REPLY, 4) || header[1] > INK_MAX_BYTES - sizeof(header))
        return false;
    std::array<unsigned char, 1024> local;
    std::vector<unsigned char> large;
    if (header[1] > local.size()) large.resize(header[1]);
    auto body = large.empty() ? local.data() : large.data();
    return exact(body, header[1]) && consume(body, header[1]);
}
}
