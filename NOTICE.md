# InkFlow 许可与源码

Copyright © 2026 InkFlow contributors

除另有声明的文件和第三方内容外，InkFlow 主程序源码及文档采用 [MPL-2.0](LICENSE)。

> This Source Code Form is subject to the terms of the Mozilla Public
> License, v. 2.0. If a copy of the MPL was not distributed with this
> file, You can obtain one at https://mozilla.org/MPL/2.0/.

| 范围 | 许可 |
| --- | --- |
| 自有 SDK、示例及同源生成接口（actions.h、actions.rs），单独标注许可的项目除外 | [Apache-2.0](sdk/LICENSE) |
| InkFlow 自有插件、打字机样本、sdk/plugin/examples 下的自有插件 | [MIT](sdk/plugin/examples/LICENSE) |
| themes、sdk/ui、sdk/celadon、sdk/rescue 下的自有主题 | [MIT](themes/LICENSE) |
| Linux GNOME Shell 扩展 | GPL-3.0-or-later，安装目录附 COPYING |
| 独立开发的方案、插件和主题 | 作者自行选择许可，复用的代码与资源遵循各自许可 |

## 第三方内容

只适用当前构建包含的组件。版本与校验值见 `source/pins.json` 和各 Cargo.lock。

- **渲染与脚本**　Rune、PsychoScript（MIT），Rune 的 SVG 模块另含 BSD-3-Clause。InkFlow 调整了字体加载和依赖路径。Inter、IBM Plex Mono 使用 OFL-1.1。原文见 `licenses/renderer/`。
- **Rust**　发布包的 `licenses/rust/SOURCE.txt` 按目标列出依赖、版本及来源，含构建依赖。方案包读写使用 zip（MIT）和 flate2（MIT 或 Apache-2.0）。许可原文按包存放。self_cell、yaml-rust2 选用 Apache-2.0。oxc 0.159.0 与 dasp_sample 0.11.0 的 MIT 文本取自上游提交 d9483516 和 97c3bb9b。
- **平台**　Linux 动态使用系统 Fcitx5 或 IBus，见 `licenses/` 中对应的 copyright 和 LGPL 文本。Windows 使用 WindInput 的两个 MIT 头文件，见源码 `source/windows/third_party/windinput/` 或发布包 `licenses/windinput/`。
- **常用字搭配表**　InkFlow 用 [chinese-ime-lm rerank-v2 8×448](https://github.com/metasequoiaime/chinese-ime-lm/releases/tag/rerank-v2) 对单个汉字离线推理，扣除部分字频先验并量化为 `context.bin`。表按 [Apache-2.0](sdk/LICENSE) 分发。见[模型及训练数据署名](sdk/chinese-ime-lm.txt)和[生成脚本](source/engine/distill.py)。
- **OpenCC 1.1.9**（Apache-2.0）　使用 STPhrases 与 STCharacters 的首个映射生成简繁转换表，见随包 OpenCC 许可及源码归档。
- **雾凇拼音**　rime-ice 使用 GPL-3.0-only。构建程序从词表和方案提取读音、频率和布局，补码后生成索引。工具插件的独立数据 `data/symbols.json` 由同一版本的 `symbols_v.yaml` 转为查询表，沿用 GPL-3.0-only，原始符号来自 Squirrel。第三方词表保留上游声明。原始归档、许可与修改说明在 `resources/lexicon/licenses/`，构建方法见 [prepare_lexicon.py](source/engine/prepare_lexicon.py)。
- **可选语音包**　sherpa-onnx、X-ASR 和经 MSIME 引入的配套词表使用 Apache-2.0，ONNX Runtime 使用 MIT。见 `resources/licenses/voice/` 中的 `sherpa-deps.txt`。
- **图像与音效**　鲸鱼娘主题、桌宠和文档使用 Dejavu Moe 的角色素材（MIT），原始链接与许可全文在 [主题清单](themes/whale/manifest.json)。四组 Freesound 录音为 CC0-1.0，来源见独立音效作品的 `samples/KEYBOARDS.md` 和项目资源声明。

## 获取对应源码

Linux 发布包根目录含源码，安装后请保留原发布包。Windows 随附 `licenses/InkFlow-source.zip`。再分发二进制时请一并提供对应版本的源码、修改和许可声明。
