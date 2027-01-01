# 输入方案 API 2

通过 `project sdk` 传 `{"kind":"scheme","part":"example"}` 获取可独立运行的自有读音方案。用 `project check` 检查，`input simulate` 试打。跨方案增强、服务和编辑使用[功能插件](../plugin/README.md)。

## 制作与分发

源码目录以 manifest.json 为入口，可附 modules/main.js 和 data 下的数据。用 `project package` 的 scheme-build 构建 ZIP，包内数据只接受词典 `data/<sha256>.lex` 和二元表 `data/<sha256>.msng`。用普通 ZIP 的存储或 Deflate 模式，只添加文件，不含目录项、注释、加密、链接或 ZIP64。清单与算法合计最多 512000 字节，词典解包合计上限 1 GiB。不要把用户参数、学习记录或凭据打进包。

最小数据包只需一个文件。

```json
{"kind":"scheme","api":2,"id":"symbols","name":"符号","license":"CC0-1.0","base":"table","search":"direct","scoring":"frequency","table":[["a","甲",2],["a1","乙",3],["λ","函数",4]]}
```

- ID 由 1–48 个小写英文字母、数字或下划线组成。可写 author、language 和 direction（auto/ltr/rtl）。方向为元数据，具体绘制取决于前端。requires 接受 text、preedit、selection、module-v1、lexicon-v3、spelling-v1、sentence-v1、position、repeat、reselect，未知要求拒绝安装。使用 spelling 或显式返回 token_mode 必须声明 `"requires":["spelling-v1"]`，旧宿主按能力检查拒绝。
- base 可选 table、raw、inline 或内置布局 quanpin、xiaohe、ziranma、microsoft、shoudao、smart_abc。search 选 direct 或 sentence，scoring 选 frequency 或 length。拼音 parser 默认 tolerant，exact 只接受准确映射及声明为零代价的等价拼法（alias），禁缩写、补全、模糊和纠错。例 `"base":"xiaohe","layout":{"qq":"bei","vv":"jing"},"parser":"exact"`，保留其他键位。默认跟随整包基础词典。显式设置 lexicon 会锁定选用词典的摘要，不匹配时阻止更新。独立 phonetic 资源继续按自身摘要校验。
- 可显式选择 sources。拼音必须保留 pinyin。initials 是缩写开关：内置布局按官方声明，自有布局声明了 abbreviation 规则即可启用，不再限定布局名；未显式列出 sources 时，带缩写规则的拼音方案默认启用。混输可用 terms 和 english，表情用 emoji。有表时须包含 table。use_entries 控制个人词库和短语。personal 控制偏好，仍需全局学习许可。
- 小表 table 每项为编码、文字、分数，最多 10000 行。大表使用 `"index":{"license":"CC0-1.0","redistribute":true}` 和 words.tsv。 编码 1–64 字节且无空白，文字 1–160 字节，同码最多 4096 行。无需预排序。
- prefix_search 开启前缀候选。reverse_key 指定反查起始字符，并用 reverse 和 reverse.tsv 声明反向表，格式同 index，交换查询键与结果。max_code 控制独立表码长，overflow 选 reject 或 commit。direct 的 auto_commit 只在完整、唯一、无续码且没有待处理贡献时生效。ends 是结束字符，suffix 是选词后附加文字。启用 create_words 还需 personal 和本机确认，完整投递后按连续确认的编码学习。可用 `"word_code":[1,1]` 取两段各首位组成新码。编码语义改变时更新 learning_version，普通改键保持不变。
- extension 声明模式、toggle 动作与起始键，沿用[共享校验](../../source/project-data/src/extension.rs)。options 按键名声明 title、type、default。支持 boolean、带 minimum/maximum 的 integer 和带 values 的 enum。整数跨度最多 512。当前值随输入快照交给模块。target 可指定码表的 auto_commit、prefix_search、max_code、invalid（literal/retain），拼音的 split、mixed、punctuation，以及确认键 confirm（space/enter/both）。preferences 和 creation 只控制已声明且获准的学习行为。
- 拼音可用 groups 把一个逻辑键映射到多个小写字母，不能同时提供 layout。字母不能跨组重复。separator 可指定独立分隔键。例如 `"groups":{"2":"abc","3":"def","4":"ghi","5":"jkl","6":"mno","7":"pqrs","8":"tuv","9":"wxyz"},"separator":"1"`。输入 `64426` 可选“你好”。
- 自选键位用 `"options":{"second":{"title":"第 2 键","type":"key","slot":"2","default":"w"}}` 的形式为**每个**逻辑键声明一项，包括分隔键。字符随布局变化，`pos:17` 固定在标准键盘 W 的位置。不能重复绑定。续码优先于数字选词。`input simulate` 的 events 可用 `[{"position":38},{"position":36}]` 这样的编号序列试打物理键，不依赖文本框的键盘布局。

## 拼写规则

用 `input simulate` 传 `{"id":"own_abbrev","text":"beij","trace":true}` 查看合成输入的末帧。`alignment` 按当前页顺序记录每项的原码终点 end 和各段终点 boundaries，单位为 UTF-8 字节。示例中“北京”对应 `[3,4]`。私密状态、异步未完成或无法确认对应关系时不返回该字段。

音节方案（内置布局或 inline）可用 `spelling` 声明公开的有限拼写映射，内置与个人方案走同一校验与装配。table 和 raw 拒绝该字段。用 `project sdk` 的 `kind=scheme, part=spelling` 获取完整示例。所有子字段均可省略。

```json
{"requires":["spelling-v1"],"spelling":{
  "rules":[
    {"code":"b","kind":"abbreviation","readings":["ba","bei"],"cost":1},
    {"code":"j","kind":"abbreviation","readings":["ji","jing"],"cost":1},
    {"code":"be","kind":"alias","readings":["bei"],"cost":0},
    {"code":"li","kind":"fuzzy","readings":["ni"],"cost":2,"option":"fuzzy_nl"}
  ],
  "completion":true,
  "correction":true,
  "neighbors":[["n","l"],["g","h"]]
}}
```

- rules 每条含输入串 code、类别 kind、目标规范单元集合 readings 和非负 cost。kind 取 alias（等价拼法）、abbreviation（缩写）、fuzzy（模糊音）、correction（固定误拼）。允许多字符 code 和多读音；readings 非空、有序去重，目标必须属于装配后的合法音节（inline 对照 layout，内置布局对照主词典），检查时拒绝空串、非法目标、重复定义、非有限 cost 和超限展开。规则不递归应用。
- 上限：rules 最多 4096 条，每条 readings 最多 1024 个，全部规则合计最多 65536 个读音，同一 code 的解释数同样不超过 1024；cost 0–100；code 1–64 字节且无空白或控制字符；spelling 序列化不超过 262144 字节。内置布局同样受这些上限约束，超限会在安装前拒绝。
- option 可关联本方案已声明的 boolean 选项，关闭时该规则不生效；被规则引用的选项不要求模块。completion 控制末尾未完成音节，correction 控制局部单次编辑；邻键关系只用 neighbors 声明的有限键对（最多 512 对，单字符、无自环和重复），未声明时不凭物理位置猜测。双拼和九键不自动继承全拼声母或 QWERTY 邻键。用户开关沿用方案参数，按已发布版本生效。
- 使用拼音词典并开启 correction 时，若整串无法按精确、等价或模糊音节读通，还会尝试相邻字母交换。仅处理 4～24 个 ASCII 字母、无分隔符的输入，要求单义音节组成完整多音节词。原码不变，不拼接纠错片段。脚本替换音节图时跳过此步骤。
- parser=exact 与显式开启的缩写、补全、模糊、纠错或非零代价 alias 冲突，检查时报告；默认策略不会暗中开启扩展。tolerant 只启用方案允许的扩展。
- 规则的 code 首字符计入方案首键。大规则体与 layout 一样只保存在校验过的方案对象中，配置快照仅保留有界摘要（规则数、选项名、completion、correction）。

## 静态词典

三类源使用 UTF-8，每行一条，用制表符分列。以下文件名相对方案目录。

| 类型 | 绑定与文件 | 示例列 |
| --- | --- | --- |
| direct | index 对应 [data/words.tsv](table.tsv)，reverse 对应 data/reverse.tsv | `λ`、`函数`、`4` |
| phonetic | phonetic 对应 data/phonetic.tsv，规范单元用单个空格隔开 | `one two`、`组合`、`-1`，可加第四列读音代价 0–100 |
| mapping | traditional、radical、english、emoji、terms 各用 data/同名.tsv | `发`、`發`，多值分行，按原顺序去重。用途决定实际选取规则 |

自有读音示例。将下列清单和上表的三列读音数据放到同一项目，输入 ab 后按空格。inline 用自己的 layout 和 phonetic 或小表 readings。在内置布局上声明 phonetic 可替换主词典，规范单元须与布局匹配。

```json
{"kind":"scheme","api":2,"id":"tryphon","name":"自有读音","base":"inline","parser":"exact","scoring":"frequency","search":"direct","layout":{"a":"one","b":"two"},"phonetic":{"license":"CC0-1.0","redistribute":true,"weight":"score"},"license":"CC0-1.0"}
```

每份 TSV 在清单中声明对应字段、license 和 redistribute。直接表及读音表默认 weight 为 score（−100 到 100），也可声明 frequency（非负频次，编译时取对数并校准）。组句累加分数，多个正分短词可能超过长词。建议用同源频次或可累加的对数分数。映射不带权重。显式列出 sources 时必须包含已绑定的 terms、english、emoji。radical 用于临时拆字查询，traditional 在繁体输出时生效。

独立编译适合多来源或跨方案复用。通过 stdin 分别提交以下请求。

```sh
printf '%s' '{"kind":"phonetic","sources":[{"path":"data/phonetic.tsv","format":"tsv","weight":"score","license":"CC0-1.0","redistribute":true}],"output":"sample.lex"}' | inkflow lexicon compile --input -
printf '%s' '{"path":"sample.lex"}' | inkflow lexicon inspect --input -
```

- 指定新输出路径，源文件合计和单个成品各限 1 GiB，最多 800 万条。只读普通文件，不跟随链接。独立编译须显式声明权重类型，同批不能混用。action 默认 add，同键同文先到优先，后续 override 改权，exclude 排除。仅 phonetic 的 frequency 添加源可用 derive 补空码，检查 sources 中的歧义和未解数量。
- format 为 rime 时只解析以 `...` 结束头部的词表子集，默认正文顺序 text、code、weight，可用 columns 的逐行列表指定列。多文件逐个列入 sources，不解析导入路径、百分比权重或执行 YAML。
- 将编译结果 data.resource 整体填入对应字段，移除同用途 TSV。将成品放在 data 下按摘要命名，或用 `resource import` 登记 path、sha256 和 size。inspect 只核验结构和摘要，无法证明许可。保留来源和许可材料。
- 用 `project check` 检查目录，`input simulate` 传 path 和合成 text。分发用 scheme-build、scheme-inspect、scheme-import。禁转发对象仅附引用，按 missing 登记合法副本后再导入。检查、试打和编译均不会启用方案。发布按 [CLI 预览与版本规则](../../docs/AI.md) 操作。

## 包内算法

将下列清单和脚本分别保存为 manifest.json、modules/main.js，运行 `zip example.zip manifest.json modules/main.js`。脚本最后一个表达式产生返回对象。不要使用 import、require、插件 API 或跨键全局变量。

```json
{"kind":"scheme","api":2,"id":"kana_sample","name":"转写示例","author":"InkFlow","license":"MPL-2.0","base":"raw","initial":"k","search":"direct","scoring":"frequency","options":{"instant":{"title":"直接提交","type":"boolean","default":false}}}
```

```js
const x = JSON.parse(input);
const text = x.raw === "ka" ? "か" : "";
text && x.options.instant ? {commit:text} :
  {display:text || x.raw, items:text ? [{text,score:1}] : [],
   state:{length:x.raw.length}, composing:x.raw.length > 0}
```

raw 要求 initial 和算法，跳过原生词图。可附带 table 或 index，input 解析后的 matches 提供最多 16 个当前原码精确匹配的 {text,score}。table 或拼音可附加模块对本地结果排序。例如 `const x=JSON.parse(input); x.items.length>1 ? {order:[1,0]} : {}`。order 只保留列出的下标，延用原来的提交跨度和身份。

| 输入 | 约定 |
|---|---|
| event、key、flags | key、caret、select、delete 或 recode。按键值见[协议](../../source/bindings/spec/protocol.json)，非 ASCII 字符编码为 Unicode 标量加 0x1000000 |
| previous、raw、caret、start、prefix | 编辑前原码、编辑后原码、原码光标、未确认段起点和已确认文字。previousCaret 和 previousAnchor 为上一帧原码光标和可选锚点。所有位置按 UTF-8 字节计算 |
| state、options、modes、items | 上次返回的私有状态、有效参数、当前方案模式和最多 64 个本地候选字符串。无前文、文件、网络、编辑器或进程句柄 |

| 可选返回 | 效果 |
|---|---|
| state、raw、caret、stops | 状态最多 4096 字节。仅 raw 路径且无确认段时可替换原码。停靠点严格递增，最多 128 个 |
| display、cursor、continuation、status | 预编辑、显示光标、可继续输入的字符和提示。不要用 JS 的 UTF-16 长度计算字节位置 |
| alignment、anchor | 预编辑的原码映射及选区固定端，见下文。 |
| order 或 items | 不重复的合法下标，或按 score 降序的最多 64 项 {text,note?,score?,end?}。end 为消费结束字节，默认到原码末尾 |
| reject、composing、commit | 拒绝本次变更、显式保留或结束组合、申请上屏。直接提交仍经插件与平台检查。提交并续接时同时返回 composing=true 和新 raw |

### 转写与选区

返回 display 时，可用 alignment 提供最多 129 个 [原码偏移, 显示偏移]。两侧从 0 开始、严格递增、以各自字节长度结束，按文本逻辑顺序填写，双向排版交给平台。只允许完整字素簇的边界。caret、anchor、stops 和候选结束位置必须能映射。显式 cursor 必须与映射相符。

例如原码 ka 返回 `{display:"か",alignment:[[0,0],[2,3]]}`。左右键、退格、删除和预编辑点击按整段移动。原码 ab 返回 `{display:"🌲ب",alignment:[[0,0],[1,4],[2,6]],caret:0,anchor:1}`，选中第一个符号，光标在左侧逻辑端。输入替换选区，删除只移除所选原码。平台转发 Shift 加方向键时可扩展选区。未提供映射的自定义显示仍可指定光标，但引擎不会猜测转换文本中的点击位置。

### 在编辑和搜索中参与决策

- 清单的 `"decisions":["key","select","enter"]` 可只列要接管的事件。此时 deciding 为真，raw 仍是事件前的原码。单独返回 `{native:true}` 交给原生处理。选择事件的 selected 含 text、tag、end、full 和 boundaries。候选可带 tag 区分同字不同操作。
- slices 提供当前段至多 24 个后缀起点内的命中，最多 8 组 {start,end,matches}，每组最多 2 项。查指定片段用全局函数 `lookup(start,end)`，只查当前方案的表。按未确认范围内的 UTF-8 起止偏移查询，左闭右开，最长 64 字节。每次事件最多调用 8 次，每次最多 4 条，累计最多 16 条。越界或超预算会取消本次计算。
- 使用原生组句时可返回 tokens（最多 128 个 {start,end,reading,cost}，reading 须是词典读音）、edges（最多 64 个 {start,end,text,score}）或 weights（最多 64 个词到分数增量的映射）。位置指向未确认原码，按 UTF-8 字节计算。分值绝对值不超过 100。不能同时指定 order 或 items。raw 直出路径不接受这些搜索参数。
- tokens 默认**替换**未确认片段的原生音节解析（token_mode=replace，可省略）；脚本同时返回 `"token_mode":"augment"` 时改为叠加，原生边保留，脚本只扩展指定片段。token_mode 只在提供 tokens 的拼音方案中允许，显式指定模式须声明 requires spelling-v1。替换范围是未确认片段的音节图，不能从原码再偷偷生成另一份简拼；批量缩写交给声明式 spelling 规则，脚本继续返回确定 reading，禁止把脚本字符串当作任意查询表达式。脚本代价用于路径计分，不靠正负号授予匹配类型或学习权。

同一输入运行时按源码摘要复用隔离进程和字节码，每次调用重建脚本状态。普通数据方案不启动进程。源码上限 32 KiB，单次 25000 步、4 ms、2 MiB 解释器堆，输入包 64 KiB、结果 24 KiB。同一事件的脚本调用共用 6 ms，包含请求构造、查表、通信、执行和结果检查，原生编辑和解码另计。超时撤销结果并终止对应子进程，系统调度可能延迟实际返回。只安装可信包。

桌面输入时，脚本进程启动失败或启动 32 ms 后仍未就绪，当前组合使用原生编辑。进程就绪后从新组合接入，启动失败后间隔 1 秒再按需重试。离线校验仍报告启动错误。

脚本超时、执行失败或返回无效决策时，当前组合停用脚本。编辑前出错由引擎接手普通按键，编辑后出错保留已完成的编辑。可继续输入和退格，仅由脚本提供的候选可能消失。下次组合重新尝试脚本。显式 `reject` 仍拒绝本次操作。

## 词图与学习

`base:"inline"` 使用自己的 layout 和 readings，分别给出编码到读音的映射及 [空格分隔的读音, 文字, 权重]。公开布局见 `project sdk` 返回的 layouts。`preference` 可指定 scope（scheme 或 application）、threshold（1～255，默认 1）、boost（0～20，默认 3）和 cap（1～255，默认 5）。成功上屏积累的偏好值达到 threshold 后，加分为 min(偏好值, cap) × boost。改选同读音词时，未选词的正值减半取整，最低保留 1。同一轮选中的词互不削弱。拼音等音节方案默认开启 span_weighted，按词覆盖的剩余编码字节比例折算加分，多音节词至少保留 60%。设为 false 可始终使用全额加分。`project share` 用 ids、join 和目录 revision 显式共享或退出，要求编码语义匹配，不合并旧历史。影响规范编码解释的映射（layout、groups、spelling 规则的 code/kind/readings/option、completion、correction、neighbors）纳入共享检查；单纯调整规则 cost 不分裂学习记录。编码语义改变时更新 learning_version。

### 整句搜索与词间评分

`search:"sentence"` 沿词图生成整句和可确认前缀。`spacing` 选 auto、never、always，`direction` 选 auto、ltr、rtl。自定义搜索预算、二元或三元模型或脚本选路需声明 `sentence-v1`，不适用于 raw 或 direct。普通数据方案不启动脚本。

最小示例。目录下放 manifest.json 和 data/bigram.tsv。

```json
{"api":2,"kind":"scheme","id":"pairs_demo","name":"组合示例","license":"CC0-1.0","base":"inline","parser":"exact","layout":{"a":"one","b":"two"},"readings":[["one","甲",5],["two","乙",5],["two","丙",3]],"requires":["sentence-v1"],"search":"sentence","scoring":"frequency","sentence":{"beam":8,"nbest":4,"scale":1},"bigram":{"source":"demo-1","license":"CC0-1.0","redistribute":true}}
```

```tsv
甲	丙	8
甲	乙	-2
```

- 用 `project check` 检查目录，用 `input simulate` 传 path 和 text 为 `ab `。带表首选甲丙，去掉 bigram、scale 和数据文件后首选甲乙。
- beam 限制每位置保留路径数（1～64，缺省 24），nbest 限制完整多词结果的不同文本数（1～beam，缺省 min(8,beam)）。单词直达与部分词条独立保留，候选页大小不改变搜索。word_bias 每多一词加一次，范围 -16～16，缺省 0。音节方案可设 exact_bias（-16～16，默认等于 word_bias），完整音节或别名匹配的后续词用它替换 word_bias。char_weight（0～4，默认 0）调节词典内常用字搭配表的影响，只看当前组词，纯简拼词不加分。官方六方案设置 `"sentence":{"beam":32,"nbest":24,"recall":16,"prune_gap":14,"word_bias":2,"exact_bias":8,"char_weight":1}`。
- recall（1～64，缺省 16）控制非首位置同一跨度、同一匹配类型预选的词数，查表和整图另有总预算。分歧读音优先按深度逐层查词。组句从最长可确认终点向前排除无法接续的分支，保留原始词图供脚本选路。
- prune_gap（0～100，缺省不设置）限制中间位置与最好路径的分差，reserve 保留的不同历史不受此限制。终点按分数最多检查 4 × beam 条路径，合并重复结果后补足候选，编辑身份不同的项分别保留。外部排序要看更多结果时也要调整 rank 的 pool。
- UTF-8 三列用制表符分开。前词可空表示句首，当前词必填，词面最多 256 字节，增益为有限 f32。拒绝重复键。scale 仅在声明模型时可设，范围 0～4。gain 缺省 signed，句首和词对均按带符号增益乘系数，缺失按 0。稀疏语料可选 pairs，仅取非句首真实相邻词的正增益。已确认末词可延续关系。模型看不到应用光标前文。
- 可在清单顶层单独声明 trigram，或与 bigram 并用。元数据相同，二进制 kind 改为 trigram。data/trigram.tsv 每行用制表符分隔前两词、当前词、增益，共四列。三词均非空。MSNG 键按三个词的 UTF-8 字节以零字节相隔计算。二元、三元文件头相同，需按来源确认阶数。
- 例如 `"sentence":{"beam":16,"nbest":8,"reserve":4,"trigram_scale":0.5}`。reserve 为每位置优先保留不同历史的名额，0～beam，默认向上取整的 beam/4，剩余名额按分数竞争。trigram_scale 需声明 trigram，范围 0～4，默认 1。三元增益独立按符号累加，不受二元 gain 影响。只使用组合内的词和已确认前缀，凑不齐三词不加分。相应系数为 0 时跳过该模型加载。
- 已编译表放 data/<sha256>.msng，bigram 填 kind=bigram、format=1、entries、size、sha256、source、license 和 redistribute。MSNG v1 头为 MSNG 和三个小端 u32（1、条数、0），随后依次是严格递增的 u64 键数组和 f32 增益数组，均为小端。键为 FNV-1a 64，输入为前词、零字节、当前词，句首用 U+0001。最多 800 万条。受限表用 resource import 在本机按摘要登记，包只带引用。

### 自选路径

在上例清单的 requires 补 module-v1，增加 modules/main.js。非决策事件读取 e.graph，每条边有 id、start、end、text、reading、source、weight、match 和 boundaries，位置为完整原码的 UTF-8 字节偏移。weight 不含个人偏好。graph_status 为 ok、truncated（召回受限）或 unavailable（整图无法交付）。前两种都含本轮 graph_id，后者不给部分图。空对象保留原生结果。

```js
const e = JSON.parse(input);
const edges = e.graph || [];
const a = edges.find(x => x.start === e.start && x.text === "甲");
const b = edges.find(x => x.start === 1 && x.text === "乙");
a && b && a.end === b.start ? {graph_id:e.graph_id, paths:[[a.id,b.id]]} : {}
```

- paths 按返回顺序替换原生搜索，每条从未确认起点连续向前，最多 64 条、每条最多 32 边。空数组清空搜索结果。
- 仅调节某一对相邻边时将上例的 paths 字段改为 `transitions:[[a.id,b.id,20]]`。至多 64 个不同有序对，增量绝对值不超过 100。
- 两种输出都只接受本轮 graph_id 加一个字段。不可混用 tokens、edges、weights、items、order 或其他指令。过期标识、断边、越界与超时均拒绝整批结果。原生预算内完整交付仍受脚本时间和包大小限制。独立 items 不能取得词典学习权。

需要筛选学习回执时声明 `"preference":{"feedback":true}`。在模块内处理 `event === "feedback"`，对本轮可学习的 `items`（reading、text）返回等长布尔数组，例如 `{accept:e.items.map(()=>true)}`，其中 e 为解析后的输入。只能接受或拒绝已有条目。回执有效性、学习域和计数由宿主控制。

## 管理

`project package` 用 scheme-build 从目录打包，scheme-inspect、scheme-import、scheme-export 分别检查、导入和导出。`project apply` 提交 scheme 和目录 revision。`config apply` 单独提交 `{"scheme":{"id":"kana_sample","values":{"instant":true}},"revision":"目录版本"}`。用 null 恢复继承。需要预览时提交原请求并附 mode=commit 和 preview_id。空方案 ID 透传。

### 组合期按键

在带模块的方案清单中加入以下字段。仅当前方案可声明 edit，不能与 toggle、prefix 混用。enabledBy 可省略，指定时必须指向本方案的布尔选项，关闭后让出按键。scope.composing 必须为 true，可加 candidates=true 要求已有候选，或用 app、scheme、capability、modes 收窄范围。

```json
{
  "decisions":["action","key"],
  "options":{"navigate":{"title":"按段移动","type":"boolean","default":true}},
  "extension":{"actions":{"previous":{
    "title":"前一段","key":"Tab","edit":true,"enabledBy":"navigate",
    "scope":{"composing":true}
  }}}
}
```

```js
const e = JSON.parse(input);
e.event === "action" && e.action === "previous"
  ? {delegate:"syllable_left", state:{active:true}}
  : e.event === "caret"
    ? {state:{active:!!(e.state && e.state.active && e.caret < e.raw.length)}}
    : e.event === "key" ? {native:true} : {}
```

- action 接收局部动作名。可直接返回决策，或委托 syllable_left、syllable_right、left、right、home、end、erase_syllable。仅执行一次。无法移动时保留原状态。key 返回 `{delegate:"native",state:{}}` 可清除状态并执行原编辑，单独 `{native:true}` 也不保留上次输出。
- 委托仅改变光标时，同一预算内会再收到 caret。用它返回新的 state、status 或 order。点击引起的光标变化也按 caret 处理。用 raw 的字节长度判断末尾。取消、完成及失焦清除组合。
- 声明 action 后，breaks 是当前编辑路径的结束偏移，confirmed 是已确认段的结束偏移。segments[i] 对应 items[i]，每项为 [原码起点,原码终点,文字起点,文字终点,字素]，均为 UTF-8 字节半开范围。只提供有对齐依据的拼音词条，全帧最多 512 段，空缺不能猜测。
- 筛选时返回 `{composing:true,state,order,status}`。order 使用本次未筛选的原生 items 下标，空数组清空候选。连续筛选每次从本轮 items 计算。可以按目标原码范围从 segments 中取字素，再查作品自己的映射。不要把原生词条重新封装成 items。
- 用 `input simulate` 传 `{"events":["s","h","i",{"chord":"Tab"}],"execute":true,"path":"/path/to/scheme"}`。空闲 Tab 放行。按键未命中时检查 route、选项和应用范围。
