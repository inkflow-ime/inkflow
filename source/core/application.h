#pragma once
#include <algorithm>
#include <string>
#include <string_view>

inline bool validAppId(std::string_view app) {
#ifdef _WIN32
    if (app.ends_with(".exe") || app.empty() || app.size() > 128) return false;
    return std::all_of(app.begin(), app.end(), [](unsigned char c) {
        return c >= 128 || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') ||
               c == '.' || c == '_' || c == '-';
    });
#else
    return !app.empty() && app.size() <= 128 &&
           app.find_first_not_of("abcdefghijklmnopqrstuvwxyz0123456789._-") == std::string_view::npos;
#endif
}

// A platform provides an executable path or a window class, never a title.
inline std::string applicationId(std::string_view input) {
#ifdef _WIN32
    input.remove_prefix(input.find_last_of("/\\") + 1);
#else
    input.remove_prefix(input.find_last_of('/') + 1);
#endif
    std::string name(input);
    for (auto &c : name)
        if (c >= 'A' && c <= 'Z') c += 'a' - 'A';
#ifdef _WIN32
    if (name.ends_with(".exe")) name.resize(name.size() - 4);
#endif
    return validAppId(name) ? name : std::string{};
}
