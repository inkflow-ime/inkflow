// Runs in a separate process. Only unmute sessions that we actually changed.
#include <windows.h>
#include <mmdeviceapi.h>
#include <audiopolicy.h>
#include <wrl/client.h>
#include <vector>
using Microsoft::WRL::ComPtr;

static void mute_until_closed() {
    ComPtr<IMMDeviceEnumerator> devices;
    ComPtr<IMMDevice> device;
    ComPtr<IAudioSessionManager2> manager;
    ComPtr<IAudioSessionEnumerator> sessions;
    int n = 0;
    if (FAILED(CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL,
                                IID_PPV_ARGS(&devices))) ||
        FAILED(devices->GetDefaultAudioEndpoint(eRender, eConsole, &device)) ||
        FAILED(device->Activate(__uuidof(IAudioSessionManager2), CLSCTX_ALL, nullptr,
                                reinterpret_cast<void **>(manager.GetAddressOf()))) ||
        FAILED(manager->GetSessionEnumerator(&sessions)) || FAILED(sessions->GetCount(&n))) return;
    std::vector<ComPtr<ISimpleAudioVolume>> changed;
    for (int i = 0; i < n; ++i) {
        ComPtr<IAudioSessionControl> session;
        ComPtr<ISimpleAudioVolume> vol;
        AudioSessionState state;
        BOOL muted;
        if (SUCCEEDED(sessions->GetSession(i, &session)) &&
            SUCCEEDED(session->GetState(&state)) && state == AudioSessionStateActive &&
            SUCCEEDED(session.As(&vol)) && SUCCEEDED(vol->GetMute(&muted)) && !muted &&
            SUCCEEDED(vol->SetMute(TRUE, nullptr))) changed.push_back(vol);
    }
    char byte;
    DWORD read;
    ReadFile(GetStdHandle(STD_INPUT_HANDLE), &byte, 1, &read, nullptr);
    for (auto &vol : changed) vol->SetMute(FALSE, nullptr);
}
extern "C" void quiet_sessions() {
    if (SUCCEEDED(CoInitializeEx(nullptr, COINIT_MULTITHREADED))) {
        mute_until_closed();
        CoUninitialize();
    }
}
