# 离线整句重排

独立 rank 插件。Rust 版使用 [chinese-ime-lm 0.2.1](https://crates.io/crates/chinese-ime-lm/0.2.1)（Apache-2.0）。支持该库能加载的字级模型。权重、可执行文件单独登记，不随 InkFlow 安装。使用可信程序和权重，遵守模型署名和分发条款。

在本目录构建 Linux x86-64 版本，MODEL 指向本地 sentence-model.safetensors。生成器使用 Python 3.11+。

```sh
cargo build --locked --release
python3 project.py target/release/inkflow-neural-rank "$MODEL" --target linux-x86_64 --pool 24 --penalty 0 > project.json
```

Linux 也可用 [水杉按键模型](https://github.com/metasequoiaime/chinese-ime-lm/releases/tag/rerank-v2)目录，需含 lm_step.ort、model.json、vocab.json。仅此独立程序依赖 NumPy（BSD-3-Clause）与 ONNX Runtime（MIT），不打入引擎。ort_rank.py 首行指定的 Python 需能在隔离模式下导入两者。若使用虚拟环境，将首行解释器改成该环境的绝对路径后再生成清单。

```sh
python3 project.py ort_rank.py "$MODEL_DIR" --target linux-x86_64 > project.json
```

- 模型只读取组合内的候选及已获授权的前文。ORT 版复用同一组合的候选前缀，回删、前文变化或缓存超限后重新计算。
- target 使用 CLI 报告的平台，程序须为对应构建。生成前设置 --context 1～256 可申请光标前文，默认 0 不申请。启用前核对权限。
- pool 取 2～32，默认 20。debounce 默认 5 毫秒，0 关闭。penalty 默认 0。只对完整消费输入的候选评分，保留前缀项位置。每落后一位扣 penalty（0～10），越高越尊重引擎原顺序。模型不改写正文，不保存个人词条。
- 按生成清单 resources 中的 sha256、size 及各文件的绝对 path 分别走 CLI resource import。按权重实际来源补全 source、license。用 project check 检查插件，input simulate 可传 plugin_paths、execute、tasks、native 和合成 before_cursor。发布走 project apply，更新权重后重新生成并发布。无痕和敏感输入不执行候选任务。

## ORT 排序选项

| 参数 | 默认 | 作用 |
|---|---:|---|
| `--engine-weight` | 0.06 | 引擎分差按候选字数归一化，限制在 ±4 后乘此系数。0 忽略分差 |
| `--split-cost` | 0.25 | 精确读法比精确首选多出的每个字扣分，减轻过度切分 |
| `--correction-margin` | 0.8 | 同池有精确读法时，纠错结果额外扣分 |
| `--protect-word` | 开 | 保留精确单词首选。用 `--no-protect-word` 允许竞争 |
| `--threads` | 4 | 单次推理的 CPU 线程数，1～8 |
| `--prefix-budget` | 112 | 限制候选共享前缀数，1～512。至少比较两条合格读法 |

首项未覆盖全部原码时不换首选。非拼音项保留原位。上述选项由生成器写入插件，无需改引擎。

[横评全拼方案](scheme.json)使用雾凇词典和外部二元、三元表。先按清单摘要导入本地表，再用 CLI 发布方案和插件。表与神经权重分别登记，仓库只提供引用。更换表时同步更新来源、许可、条数、大小和摘要。自定义方案可单独调整组句参数，见[方案 SDK](../../../scheme/README.md)。

## 可选学习排序

ORT 插件支持从 [InkFlow 实际候选训练](../../../../evals/README.md#学习排序)的数值决策树。另行导入 rank.json 和对应 worker，按原流程发布。设置 WEIGHT 为训练输出的 `selected --rank-weight`。

```sh
python3 project.py ort_rank.py "$MODEL_DIR" --target linux-x86_64 \
    --rank-model "$WORK/rank.json" --rank-weight "$WEIGHT" > project.json
```

`--rank-weight` 取 0～2，省略时为 0.2。0 关闭加分，省略 `--rank-model` 即不加载。保留整词保护、纠错扣分、原始分差和候选范围限制。模型只对已生成的候选重排。更换语言模型、方案或候选池后建议重新训练。运行时沿用 Python、NumPy 和 ONNX Runtime，无需安装 LightGBM。
