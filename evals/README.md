# InkFlow 评测

[模块评测](modules.md) · [Linux 全拼横评](comparison.md) · [Linux 组件验收](components.md)

| 要看什么 | 入口 |
| --- | --- |
| 实际按空格提交了什么 | [Fcitx5 同机横评](#同机横评) |
| 不加载插件时的候选和耗时 | [核心回放](#仅测-inkflow-核心) |
| 用公开语料训练可选重排模型 | [学习排序](#学习排序) |
| 焦点、隐私、插件、主题与平台交互 | [手动检查](#手动检查) |

外部语料、第三方程序、模型和逐次结果放在仓库外。核心调用与前端回放分别计时。

## 音节解码

从[水杉公开集](https://github.com/metasequoiaime/chinese-ime-lm/tree/main/eval/sentences-ctx-v1)取得 sampled.jsonl.gz，放在仓库外。分别在改动前后的配套构建中运行。记录只含题号、命中情况和统计。详见[对照结果](modules.md#音节解码器对照)。

```bash
python3 -B evals/decoder.py "$sampled" --jobs 3 > "$work/a.json"
# 换用新核心与布局，保留相同主表
python3 -B evals/decoder.py "$sampled" --jobs 3 --baseline "$work/a.json" > "$work/b.json"
python3 -B evals/run.py --idle 35 --json
```

## 整句对照

A、B 分别使用改动前和改动后的核心，按上文命令回放。C 使用 B 的构建和配套方案，单独给 decoder.py 和 run.py 设置 `INKFLOW_EVAL_BIGRAM` 为本机水杉 dict-v2.1.2 的 msime-bigram.bin 路径。回放器校验摘要，将全拼复制到临时目录，启用 pairs 和 scale=2，不下载模型。C 省略 --baseline，配置不同，按题号配对并核对其余元数据。此变量不控制 Fcitx5。真实前端需单独在沙箱内安装同一方案，核实激活版本。

## 同机横评

[compare.py](compare.py) 用 bubblewrap 隔离文件系统、网络和进程，每次新建 D-Bus、Fcitx5 和用户目录。需要 Linux、bubblewrap 0.11、Fcitx5、Python 3.12+、python3-dbus 和 python3-gi。沙箱不可用时停止。只用可信的解包目录，无需安装或切换输入法。

```bash
assets="$HOME/.cache/inkflow-evals/assets"
out=$(mktemp -d)
for im in inkflow pinyin; do
  nice -n 15 /usr/bin/python3 -B evals/compare.py "$im" --assets "$assets" \
    --cases evals/blind.tsv > "$out/$im.json" || exit 1
done
/usr/bin/python3 -B evals/compare.py --report "$out"/*.json
```

- 上例只需本地 InkFlow 构建和系统拼音。[其他输入法的资源布局](comparison.md#复现)列在报告中。
- 每轮用独立输出目录。新题倒序加 `--reverse --idle 35`，自建集改用 `--cases evals/cases.tsv`，公开集用下文的 `--cases "$data" --per-domain 10`。省略 `--per-domain` 回放全部。末键等待用 `--delay` 指定毫秒数，默认 50。等待时间复核用新题加 `--per-domain 4`，分别设置 `--delay 0` 和 `--delay 200`。
- 汇总时须有 InkFlow，且语料摘要、样本顺序、键数、等待和闲置时间一致。多个 InkFlow 构建或配置按 JSON 文件名区分，首个 InkFlow 为配对基准。活跃 PSS 统计每 100 句及结束时输入服务与子进程的内存总和，取各次快照中位数。JSON 中 `rows` 依次记录编号、严格提交命中、前五排名（0 表示未找到）、是否读到候选、是否有有效提交、首项和提交是否不同、是否提前提交、按键是否全部处理、编辑距离和参考字数。只传合成或获准评测的语料。

### 复现 1,000 句全拼横评

固定 [Tatoeba 中文](https://tatoeba.org/en/downloads)快照（CC BY 2.0 FR），使用 pypinyin 0.56.0、opencc-python-reimplemented 0.1.7。前 30,000 行留给之前的排序训练，第 30,906 行的拼音与既有样本重合。以下命令在仓库外生成与[本次评测](comparison.md)相同的题集。

```bash
set -eo pipefail
echo "dc296c9808dabaf2c5c6ed17d74a9fdf7331fb1a4b171fe555acbe720884a010  $dump" | sha256sum -c -
python3 -B evals/train_rank.py prepare "$dump" --limit 31001 |
  awk 'BEGIN {print "id\tdomain\tpinyin\tsentence"} NR>30000 && NR!=30906 {printf "H%04d\ttatoeba\t%s\n", ++n, $0}' > "$out/cases.tsv"
echo "2856dc781a7f60378b2c22581f4dbdc469994bc85be4df513f000d8cf28d31b1  $out/cases.tsv" | sha256sum -c -
for name in nova qingjian pinyin rime msime base plus; do
  method=$name
  args=()
  case "$name" in
    base|plus) method=inkflow; args=(--bundle "$bundles/$name");;
  esac
  python3 -B evals/compare.py "$method" --assets "$assets" --cases "$out/cases.tsv" \
    --delay 50 --idle 35 "${args[@]}" > "$out/$name.json" 2> "$out/$name.log"
done
python3 -B evals/compare.py --report "$out"/{base,plus,nova,msime,qingjian,pinyin,rime}.json
```

`$bundles/base` 和 `$bundles/plus` 都按[隔离目录约定](#学习排序)准备，相同核心和词典，均关闭学习。base 使用默认全拼，plus 通过 CLI 安装并启用 smart_pinyin 和 smart_rank。系统已安装 NumPy 时 site 可为空目录。核对水杉日志中的实际模型档位，以及增强版 JSON 的 active_pss 是否包含重排进程。

## 仅测 InkFlow 核心

在仓库根目录使用 Python 3 标准库。需要同一版的 [Linux 构建产物](../source/README.md)、`build/linux/lib/libinkflow_core.so`、`build/linux/resources/lexicon/` 和协议定义。更改 C ABI 后同步核对 [core.py](core.py) 的结构和签名。

```sh
# 100 条自建样例、9 项操作、单进程延迟
python3 -B evals/run.py

# 本机已有公开集时，使用报告中的并发度
data="$HOME/.cache/inkflow-evals/nova-eval/data/nova-eval.tsv"
python3 -B evals/run.py --nova "$data" --jobs 6
```

首次获取公开集可在仓库外执行以下命令。运行器不下载数据，读取时校验 SHA-256。只使用 TSV，不加载第三方程序。语料授权见[各来源说明](https://github.com/nova-ime/nova-eval/blob/548065dc900821a39224f5d7f3cd856e48ebebee/SOURCES.md)。

```sh
data="$HOME/.cache/inkflow-evals/nova-eval/data/nova-eval.tsv"
mkdir -p "$(dirname "$data")"
curl -fL https://raw.githubusercontent.com/nova-ime/nova-eval/548065dc900821a39224f5d7f3cd856e48ebebee/data/nova-eval.tsv -o "$data"
```

默认向终端输出 Markdown。加 `--json` 可将结构化汇总重定向到仓库外。比较同一语料的两次结果时，旧的 `miss_ids` 减去新的得到改对的编号，反向相减得到退步的编号。先核对语料哈希和配置，把 `error_ids` 单列。操作不通过或整组没有首屏命中时退出码非零，单条错误留在统计内。

## 测量边界

- **输入链路**　[回放器](run.py)通过[公开 C 接口](../source/core/input.h)调用 `ink_runtime_new` 和 `ink_key`。每进程使用临时工作目录、独立 `input.conf` 和空用户档案指针。使用内置全拼、简体、混输开启、5 项候选，清空短语和词库，不学习，不读取前文。每句前清空会话，连续输入字母，保留显式单引号，最后按一次空格。
- **语料**　[cases.tsv](cases.tsv) 每类 10 条，覆盖常用输入、长句、错拼和简拼。新增合成样例时编号唯一，拼音可用空格分音节，运行时会去掉空格。答案按 `|` 分隔，第一项是严格参考。公开集使用 [Nova-eval](https://github.com/nova-ime/nova-eval/tree/548065dc900821a39224f5d7f3cd856e48ebebee) 的全部 5,736 条，按原顺序交错分给独立进程，不使用上下文列或任何智能候选模型。
- **准确率**　末键后检查候选正文，整句匹配才计入首选、前三和首屏。空格指标还要求实际返回目标提交值且组词结束。提前提交的文字计入前缀。字符错误率是首选与第一参考的总编辑距离除以总参考字数。无法完成调用或没有候选时按空输出计。另按公开集口径忽略空白，将“其它”归为“其他”、“她/它”归为“他”、“地/得”归为“的”。长度按第一参考字数分组。
- **操作和性能**　操作覆盖空格、数字、按页令牌选词、翻页、退格、取消、提交原码和旧令牌。吞吐回放结束后，单进程另开会话测一次首键，再用自建集测成功编码键的 `ink_key` 调用耗时，分位数取向上整排名。不含清空、末尾空格、渲染、应用写入。首键可能命中系统磁盘缓存。

## 另行验证的能力

| 能力 | 观察方法 |
|---|---|
| 桌面输入与隐私 | 按[试用清单](#手动检查)检查实际应用的焦点切换、选词一致性、密码框和无痕隔离，记录平台、应用和复现步骤 |
| 学习、纠错与效率 | 在独立可写档案中比较学习前后、重启和清空后的排名。按同一目标记录选词、翻页、退格和总按键数 |
| 引擎与扩展 | 同一操作序列换方案、搜索或评分，记录首键、降级、恢复和是否修改基座。插件用隔离的真实执行路径，分别记录初始页和异步稳定页 |
| 主题与创作 | 桌面验证标识、排列和实际选中项，检查草稿确认、取消、过期结果和目标切换 |

以上项目不能由本次只读回放判定通过。可复现的吞键、重复提交、写错输入框或隐私泄露应独立阻止发布，不用平均成绩抵消。

## 手动检查

- [ ] **日常输入**　输入 `nihao`，试翻页、退格、Esc、中英文切换。空格、数字键和鼠标选择同一项时，上屏应一致。IBus 只看键盘。
- [ ] **切换方案**　在隔离目录切换[示例码表](../sdk/scheme/README.md)和全拼，分别输入 `7a` 和 `ni`，确认首键完整。
- [ ] **候选排序**　启停[书信用语](../sdk/plugin/examples/salutation.json)和[长词优先](../sdk/plugin/examples/longer.json)，检查 `ni` 的排序、选择和恢复。
- [ ] **上屏改写**　启用[信件称呼校对](../sdk/plugin/examples/letter.json)，选中“你好”后继续打字。分别确认、取消和切换输入框，检查是否漏字、重复或写错位置。
- [ ] **文稿创作**　比较并接受一个[修订版本](../sdk/plugin/README.md#草稿与外部选区)。改动原文后旧建议应失效，未授权的服务应跳过。
- [ ] **组合期按键**　在组词和空闲时分别试 Tab。检查用户覆盖、解绑、恢复、冲突提示、连续筛选、零匹配、删除与光标回末尾。确认按下和释放只触发一次。
- [ ] **独立创作**　从空目录仅用安装版 CLI 和 SDK 制作方案，换 ID、改键、打包、导入、启用和撤销。检查脚本超时和版本冲突后仍可正常输入。
- [ ] **平台验证**　分别记录 Fcitx5、IBus 和 Windows x86/x64 TSF 的实际输入、切换焦点、隐私保护与配置刷新。合成试打不能替代桌面输入。
- [ ] **恢复使用**　停用试用插件，恢复原方案，退出 CLI，检查本地输入和其他应用的偏好。

## 学习排序

Linux 下使用本仓库构建的核心、配套词典及[重排插件](../sdk/plugin/examples/neural/README.md)。prepare 使用 pypinyin 和 opencc-python-reimplemented，collect 和 fit 使用 NumPy、ONNX Runtime，fit 另需 [LightGBM](https://lightgbm.readthedocs.io/en/latest/Parameters.html#objective)。使用 [Tatoeba 中文导出](https://tatoeba.org/en/downloads)（贡献者署名，CC BY 2.0 FR），或直接提供每行「连续小写拼音、制表符、目标句」的授权语料。同一拼音只保留一条。所有中间文件放在仓库外。

```bash
python3 -B evals/train_rank.py prepare "$WORK/cmn_sentences.tsv.bz2" > "$WORK/train.tsv"
python3 -B evals/train_rank.py collect "$WORK/train.tsv" "$PROFILE" "$OBJECTS" "$MODEL_DIR" > "$WORK/groups.jsonl"
python3 -B evals/train_rank.py fit "$WORK/groups.jsonl" --output "$WORK/rank.json" --source "$ATTRIBUTION"
```

PROFILE 为隔离 CLI 发布的带版本完整方案 JSON，OBJECTS 含按摘要命名的二元和三元表，MODEL_DIR 含 ORT 权重。ATTRIBUTION 记录来源、许可、处理方式和模型版本。可将 collect 分成 N 份，分别传 `--parts N --part 0` 到 `--part N-1`，fit 一次传入全部分片。

每条拼音在无个人数据的核心中逐键回放，默认截取前 20 项。只对含正确答案且有竞争项的组训练。按拼音 SHA-256 取模分组，2～9 训练，1 早停并选融合权重，0 留出核对。离线命中只比较同一池内的语言模型和融合分，未计实际插件过滤及响应时限。最终以独立新题的 Fcitx5 空格提交为准。

`compare.py inkflow --bundle DIR` 使用显式隔离目录下的 build/linux 构建、build/linux/studio/{runtime.conf,objects} 和 site Python 依赖。只用新建的评测配置，不传个人目录。只比较排序插件时，先核对两组输出的 `input_sha256` 和 `core_sha256` 一致。另存 `runtime_sha256` 追溯发布版本。
