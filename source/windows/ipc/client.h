#pragma once
#include <windows.h>
#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

#include "../../bindings/generated/pipe.h"

struct Frame {
    bool pending{}, resuming{}, composing{}, handled{}, native{}, panelPreedit{}, hasPrev{}, hasNext{};
    bool tool{}, url{};
    uint64_t continuation[2]{};
    uint64_t token{}, receipt{};
    std::string update,routing;
    uint32_t generation{};
    std::vector<unsigned char> visual;
    unsigned buttons{}, caret{}, anchor{}, selected{}, trailing{}, actions{};
    std::wstring status, display, commit;
    std::vector<std::wstring> words, annotations;
};

std::wstring installationRoot(HMODULE module);
HANDLE openPipe(HMODULE module, bool panel);

class Client {
    HANDLE pipe = INVALID_HANDLE_VALUE;
    const volatile LONG *routeWord{};
    DWORD transfer(bool writing, void *data, DWORD bytes, ULONGLONG deadline);

  public:
    uint64_t source{};
    bool privateMode{}, shift{}, paired{};
    Client() = default;
    Client(const Client &) = delete;
    Client &operator=(const Client &) = delete;
    ~Client() { reset(); }
    void reset();
    bool current(uint32_t generation) const {return routeWord && uint32_t(*routeWord)==generation;}
    HANDLE serverProcess() const;
    bool key(HMODULE module, uint32_t key, Frame &frame, uint64_t token = 0, uint32_t row = 0,
             std::string_view app = {}, std::string_view command = {}, uint32_t physical = 0,
             std::string_view before = {});
};
