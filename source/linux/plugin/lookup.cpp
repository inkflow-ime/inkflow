// Preview uses the same core with no access to the installed personal profile.
#include "../../core/input.h"
#include <cstdlib>
#include <cuchar>
#include <clocale>
#include <iostream>
#include <memory>
#include <string>
int main(int argc, char **argv) {
    if (argc != 2 && argc != 3)
        return 1;
    auto resources = std::string(argv[1]) + "/resources";
    std::unique_ptr<InkRuntime, decltype(&ink_runtime_free)> runtime{
        argc == 2 ? ink_runtime_preview(resources.c_str(), argv[1])
                  : ink_runtime_new(resources.c_str(), argv[2], nullptr), ink_runtime_free};
    std::unique_ptr<InkSession, decltype(&ink_session_free)> session{ink_session_new(runtime.get(), PANEL_MAX_CANDIDATES),
                                                                     ink_session_free};
    if (!session)
        return 2;
    std::setlocale(LC_CTYPE, "C.UTF-8");
    std::string line;
    while (std::getline(std::cin, line)) {
        unsigned long page = 1;
        auto sep = line.find('\t');
        if (sep != std::string::npos) {
            page = std::strtoul(line.c_str() + sep + 1, nullptr, 10);
            line.resize(sep);
        }
        ink_clear(session.get());
        InkFrame frame{};
        bool ok = line.size() <= 80 && page <= 10000;
        auto key = [&](uint32_t k) { return ink_key(session.get(), k, 0, 0, 0, &frame) == 0; };
        std::mbstate_t state{};
        for (size_t offset = 0; ok && offset < line.size();) {
            char32_t c{};
            auto n = std::mbrtoc32(&c, line.data() + offset, line.size() - offset, &state);
            if (!n || n > line.size() - offset || c < 32 || (c >= 127 && c < 160)) {
                ok = false;
                break;
            }
            offset += n;
            ok = key(c <= 126 ? c : c | 0x1000000);
            if (ok && *frame.commit) {
                std::string text(frame.commit);
                if (text.find_first_of("\t\r\n") == std::string::npos)
                    std::cout << text;
            }
        }
        for (unsigned long i = 1; ok && i < page; ++i) {
            auto prev = frame.offset;
            ok = key(INK_NEXT) && frame.offset != prev;
        }
        for (uint32_t i = 0; ok && i < frame.count; ++i) {
            const std::string word(frame.words[i]);
            if (word.find_first_of("\t\r\n") == std::string::npos)
                std::cout << (i ? "\t" : "") << word;
        }
        std::cout << std::endl;
    }
}
