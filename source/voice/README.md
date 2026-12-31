# InkFlow 录音宿主与听写插件

安装语音运行包并启用听写插件后，按住右 Ctrl 约 350 毫秒开始，松开提交。Ctrl + Alt + V 切换免提。Esc 取消。通过 CLI 独立开关听写。官方项目默认在本机识别，可开启松键后编辑确认。用户或 AI 可把识别换成指定 HTTP 服务，也可以只使用电平。入口、配置、发布和协议详见[插件 SDK](../../sdk/plugin/README.md)。

[插件运行时](../plugins/src/edit.rs)加载项目、调用 PsychoScript、管理任务和异步请求。[后台客户端](../plugin-client/src/edit.rs)管理编辑进程、超时和取消。[草稿处理](../plugin-client/client.h)接收按键、显示预编辑并请求确认。Fcitx5 自绘面板和 Windows 可绘制 Rune 视图，IBus 使用辅助文本显示浮层内容。插件通过 `overlay` 和 `preedit` 分别控制浮层与输入框预编辑。

[设备进程](src/main.rs)按 capture 请求启动。它只接收设备计划和停止信号，输出电平和带长度的音频块。设备线程负责输入设备、提示音及音量恢复。听写任务通过通用 workers 入口打开[语音包中的识别程序](src/asr.rs)，将 16 kHz Float32 采样交给[解码器](src/decoder.rs)。识别程序不持有麦克风。[录音模块](src/recording.rs)按需保留整段或分块采样。[信号处理](src/signal.rs)复用随包 Sherpa 的重采样和 WAV 封装。异步脚本拿到单声道 WAV、PCM16 或 Float32 的 Uint8Array，可通过[异步服务执行器](../services/src/lib.rs)发送二进制或自定义文本请求。电平模式不保留采样，默认本地解码逐块处理。

## 可选语音包资源

- [X-ASR-zh-en](https://huggingface.co/GilgameshWind/X-ASR-zh-en)，Apache-2.0。使用 sherpa-onnx 发布的 480 ms INT8 中英流式 Zipformer 模型和标点。随源码保存的 [bpe.vocab](bpe.vocab) 来自 [MSIME](https://github.com/metasequoiaime/msime/tree/5f7301e765ca39b7a7fabddf1beda985139dded6/resources/voice-models) 的 X-ASR 配套资源，沿用 [Apache-2.0](https://github.com/metasequoiaime/msime/blob/5f7301e765ca39b7a7fabddf1beda985139dded6/docs/third-party.md)。
- [sherpa-onnx 1.13.8](https://github.com/k2-fsa/sherpa-onnx/releases/tag/v1.13.8)，Apache-2.0。采用无 TTS 的 x64 CPU 共享库，随附 ONNX Runtime（MIT）。许可证及第三方声明在 resources/licenses/voice 下。
- 默认输入设备使用 CPAL。Linux 通过系统的 pulseaudio-utils 选择 PulseAudio / PipeWire 音源、播放提示音和控制音频流。Windows 使用 CPAL 选择设备，使用 Core Audio 调整播放会话。语音包中的识别运行库和模型由构建脚本按 source/pins.json 校验。
