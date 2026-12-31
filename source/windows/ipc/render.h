#pragma once
#include "client.h"
#include <deque>

// One outstanding transfer, polled by the popup's timer. Never wait for a
// compiler or GPU in a TSF edit session. Packet storage survives until completion.
class RenderPipe {
    enum Stage { Idle, Write, Header, Pixels } stage = Idle;
    HANDLE pipe = INVALID_HANDLE_VALUE;
    OVERLAPPED op{};
    bool waiting{};
    DWORD offset{}, length{};
    std::vector<unsigned char> request;
    ULONGLONG deadline{};
  public:
    enum Result { Pending, Ready, Unchanged, Failed };
    std::vector<unsigned char> output;
    struct Event { uint32_t kind; float x, y, dx, dy; };
    std::deque<Event> events;
    std::string command;
    uint64_t token{};
    ~RenderPipe() { close(); }
    void close();
    Result poll(HMODULE module, const Frame &page);
};
