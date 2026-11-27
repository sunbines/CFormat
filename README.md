# CFormat

CFormat 是一个可作为 Rust 库使用的 C 命令行格式化工具。它按 YAML 中显式启用的规则生成局部编辑，保留源文件的参数分行。指针空白只有显式启用指针对齐后才会调整。默认查找当前目录的 .clang-format。

## 构建和使用

首期目标平台为 Linux x86_64。构建需要稳定版 Rust、Cargo 和可用的 C 编译器。

```sh
cargo build --release --locked
./target/release/cformat --list-rules
./target/release/cformat --init -c project.conf
./target/release/cformat --validate-config -c project.conf
./target/release/cformat -c project.conf file.c
./target/release/cformat -c project.conf --diff file.c
./target/release/cformat -c project.conf --check -r src
./target/release/cformat -c project.conf -i -r src
./target/release/cformat -c project.conf --stdin < file.c
```

省略 -c 时读取当前目录下的 .clang-format。--init 独占创建示例文件，也可以用 -c 指定目标。默认模式把单文件或 stdin 的结果输出到 stdout。--diff 输出统一差异，--check 用退出码指示结果，-i 写回实际变化的文件。诊断写入 stderr。使用 -r 或旧版配置的 Files.Recursive 开启目录扫描，目录项排序去重，忽略符号链接。显式输入中的符号链接会被拒绝。

| 退出码 | 含义 |
| --- | --- |
| 0 | 成功。check 模式下所有选中的文件均通过 |
| 1 | check 发现需要格式化的文件 |
| 2 | 配置内容或参数错误 |
| 3 | I/O 失败，包括配置文件不存在 |
| 4 | 解析或规则失败，或 check 中有跳过的文件 |
| 5 | 编辑权限、输出一致性或幂等性校验失败 |

## 配置

参见 [带中文注释的 .clang-format](.clang-format) 和 [设计文档](docs/design.md)。默认模板只声明语言，逐项取消注释即可启用相应规则。旧版 clang-format 用 Cpp 标识 C 和 C++。CFormat 接受 C 或 Cpp，源码使用 C 语法解析。

```yaml
BreakBeforeBraces: Custom
BraceWrapping:
  AfterFunction: true
  AfterControlStatement: Never
PointerAlignment: Right
```

BreakBeforeBraces 支持 Attach、Linux、Mozilla、Stroustrup、Allman、Whitesmiths、GNU、WebKit 和 Custom。预设应用 CFormat 支持的 C 大括号布局。仅 Custom 使用 BraceWrapping 的子项，省略子项时保留该位置的原布局。新模板同时保留注释、宏、未设置的指针对齐和其他未指定的规则。配置仍采用 clang-format 的 YAML 语法，文件名无需扩展名。

顶层 PointerAlignment 支持 Left、Right、Middle。顶层缩进支持 IndentWidth、TabWidth、UseTab、IndentCaseLabels 和 IndentGotoLabels。UseTab 单独设置时只转换行首空白，TabWidth 单独设置时提供制表位参数。SpaceBeforeParens 支持 ControlStatements、ControlStatementsExceptControlMacros 及 Custom 下的 SpaceBeforeParensOptions.AfterControlStatements。CFormat 使用适用于自身 C 规则的配置子集。BasedOnStyle、其他未支持项以及多文档配置会报错。

### 旧版配置

旧版 Version: 1 文件仍可用 -c 显式加载。Files.Recursive、Extensions、Exclude、Safety 和 Rules 是旧版字段。默认扫描 .c 和 .h，排除 .git、build 和 third_party，解析失败时跳过文件。以下为旧版规则字段。

| 规则 | 配置 |
| --- | --- |
| Indentation | Enabled、IndentWidth、TabWidth、UseTab (Never / ForIndentation)、ContinuationStyle (KeepOriginal / Relative)、IndentCaseLabels、IndentGotoLabels、PreserveStructMemberIndentation |
| TabConversion | Enabled、TabWidth、Style (Tab / Space) |
| Whitespace | Enabled、SpaceBeforeControlParens、SpaceBeforeControlBrace |
| BraceWrapping | Enabled、AfterCaseLabel、AfterFunction、AfterControlStatement、AfterStruct、AfterEnum、AfterUnion、BeforeElse、BeforeWhile、IndentBraces、SplitEmptyFunction、SplitEmptyRecord |
| PointerAlignment | Enabled、Style (Left / Right / Middle / Preserve) |

Enabled 默认关闭。启用 Indentation 或 TabConversion 时，对应宽度和样式字段必填，宽度范围为 1–16。这两条规则互斥。TabConversion 只转换非空行行首的制表符与空格，维持视觉列。Indentation 按函数、语句块、聚合类型、常见控制语句和显式配置的标签层级计算缩进。省略标签选项时保留相关结构。启用 Whitespace 后，每个子项独立生效。true 表示一个空格，false 表示零个空格，省略表示保留。支持 if、for、while、switch 的关键字与左括号间隔及同一物理行的右括号与直接块左大括号间隔。do-while 的尾部只处理 while 与左括号的间隔。

大括号换行先执行，然后调整同行空格和缩进，最后处理显式配置的大括号缩进。Indentation 默认使用 KeepOriginal，并在锚点列变化会影响既有对齐时保留整个多行单元。Relative 对可确认属于同一个锚点的续行做等量平移。负列、保护行冲突或行内锚点不明确时保留相关缩进。组合启用关键字空格与缩进时，保留跨行控制头的缩进，控制头以外的可靠结构仍可调整。

函数参数重排、结构体成员列对齐、空行、头文件排序、注释格式和行尾空白规则处于规划阶段。配置中填写未实现的规则会报错。

### 大括号和结构体成员

在 .clang-format 中选择 BreakBeforeBraces: Custom，再取消模板中 BraceWrapping 子项的注释，即可让函数左大括号另起一行，让控制语句及 struct、enum、union 的左大括号同行，并合并右大括号与 else 或 do-while 的尾部 while。该示例会将已换行的空函数体合并为 {}。旧版配置使用 Rules.BraceWrapping.Enabled 激活同一组自定义选项。

- AfterFunction、AfterStruct、AfterEnum、AfterUnion、BeforeElse 和 BeforeWhile 中，true 表示换行，false 表示同行。省略子项时保留相应布局。
- AfterControlStatement 可设为 Never、MultiLine 或 Always。明确指定同行的大括号会保留一个空格，例如 if (x) {。旧版 Whitespace.SpaceBeforeControlBrace 可以覆盖控制语句的空格数。
- IndentBraces 仅处理采用换行布局的大括号。false 将独立大括号与声明或语句对齐，true 增加一级。启用 Indentation 时采用该规则的宽度。单独使用时每级为四列。
- SplitEmptyFunction 适用于左大括号已换行的空函数。false 合并成 {}，true 将两个大括号分行。
- 缩进规则会保留结构体成员行内的纵向对齐、单空格和指针空格。需要主动缩进其他结构同时保留成员行首时，可用旧版配置设置 Rules.Indentation.PreserveStructMemberIndentation: true。TabConversion 是独立的行首转换规则。
- 大括号规则只编辑相邻语法 token 之间的空白。跨越空白行、注释、宏或其他保护区域的换行会保留。文件中已有的换行编码保持原样，新增换行沿用附近的编码。

### 指针对齐

在 .clang-format 中设置顶层 PointerAlignment 为 Left（int* ptr）、Right（int *ptr）或 Middle（int * ptr）。省略该项可保留结构体成员已有列对齐和星号空白。旧版配置也支持 Rules.PointerAlignment.Style: Preserve。

同一行的多级指针将连续星号合并成一组。逗号后的声明没有紧邻的类型，星号贴近变量名。函数指针括号内的星号也贴近名称。指针级 const、volatile 等限定符保留原有次序。跨行的指针位置、保护行和无名指针类型保留原样。乘法和解引用表达式保持原样。局部语句若以裸类型名开头且语法也可能表示乘法，保守保留。

## Linux 内核语法

CFormat 内置识别以下遍历宏。在语句位置使用时，已启用的缩进、控制括号空格和大括号换行规则按循环处理。宏名字和参数保留在原始源码中。

- 链表：list_for_each、list_for_each_safe、list_for_each_entry、list_for_each_entry_safe、list_for_each_entry_rcu
- 哈希链表：hlist_for_each_entry、hlist_for_each_entry_safe、hlist_for_each_entry_rcu
- CPU 和节点：for_each_cpu、for_each_cpu_and、for_each_online_cpu、for_each_possible_cpu、for_each_node
- 网络设备、Scatterlist 和 XArray：for_each_netdev、for_each_netdev_safe、for_each_netdev_rcu、for_each_sg、xa_for_each

遍历宏还包括 Linux 链表的反向、继续、安全及常见 RCU 变体。list_entry、list_first_entry、list_last_entry、hlist_entry 等宏可使用 struct、union 或 enum 标签作为类型实参，赋值及类型参数保留原语法。声明中的 __maybe_unused、__init、__exit、__cold、__always_inline、noinline、notrace、__user、__iomem 和 __rcu 会按内核语法解析。container_of 的标签类型参数也可识别。printk(KERN_INFO "...", ...) 等相邻宏与字符串字面量由 C 语法树识别，字面量所在行沿用原有保护。

单独成行的自定义函数式宏如果在当前文件有可确认的定义，且展开为完整语句或结构体成员声明，CFormat 会自动识别。写法可以有分号，也可以省略已有宏自带的分号。行首可按缩进规则调整，宏名、参数和原有分号原样保留。头文件中另一个 typedef 之前独立成行的 DEFINE_OPTIONAL_TYPE 也可自动识别。nz_vector_push_back 单独成行且省略分号时，按完整语句处理。对于在其他文件定义、调用处省略分号的语句宏，可以在 .clang-format 使用 StatementMacros。

```yaml
StatementMacros:
  - REQBASE_INIT
```


## 按行处理

```sh
cformat --line-only --diff -r src
cformat --line-only -i -r src
```

--line-only 跳过 C 语法解析和分号判断。用 IndentWidth 时，根据文本中可见的大括号层级处理行首缩进。单独使用 UseTab 时只转换行首 Tab 和空格，保持视觉列。保留行内文本、行数和换行编码。宏定义、续接行、注释、字符串以及格式化关闭区域按原样保留。预处理分支分别计算缩进，分支结束层级不一致时保留后续结构缩进。复杂续行保持原缩进。

此模式只应用行首缩进规则。指针对齐、控制语句空格和大括号换行属于默认格式化模式。--syntax-log 用于默认模式诊断，按行模式可以搭配 --check、--diff 或 -i。

## 收集解析失败的源码片段

```sh
cformat --check --syntax-log cformat-syntax.log -r ./src
```

日志记录跳过的文件、原因、解析失败的行列和附近的源码。每个文件最多列出 20 个位置，每处附前后各 5 行，较长的错误跨度会截断并标注结束行。重复运行时使用新的日志文件名。Linux 上默认仅创建者可读写日志。--check 保留源码原样，遇到跳过仍返回退出码 4。分享日志前可删去敏感内容，保留相关宏定义和出错上下文。

## 保护与限制

- 保留预处理指令、反斜杠拼接链、注释或字面量所在的整行，以及真实注释中的 cformat off/on 和 clang-format off/on 区域。各分支能独立配对括号且语法可解析时，可格式化分支内的 C 代码，包括头文件保护宏内部。指令与续行原样保留。条件中类似 #if DESC("") 的宏调用允许直接使用字符串参数。分支结构不明确时跳过整个文件。
- Tree-sitter 的 ERROR 或 missing 节点默认触发整文件跳过，Error 策略则返回失败。解析诊断给出前几个异常位置的行列，以及意外源码片段或期望的语法标记。列号从 1 开始，按 UTF-8 字节计算。如果内核语法适配能减少解析错误，日志优先报告适配后仍未解决的位置，行列和片段仍对应原始源码。识别到结构不明确的宏或 GNU 扩展时保留相应区域或跳过文件。初始化列表、复杂声明和旧式函数定义的缩进采用保守策略。宏展开和 C 语义验证仍由 C 工具链完成。
- 仅接受合法 UTF-8，无 BOM，支持 LF、CRLF 和无末尾换行。裸 CR 和可能改变指令或括号解释的三字符组会触发保守跳过。
- 编辑按规则校验目标和权限，然后重新解析并比较 CST 与叶 token。写回前运行第二次格式化验证幂等性。
- 写回前先验证全部计划。每次写回在同一目录创建临时文件，保留 Unix 文件权限，再检查原文件的身份、元数据及内容后原子替换。Linux 上拒绝替换多硬链接文件。请避免同时编辑文件，最后检查与 rename 之间仍存在竞争窗口。
- 写回的原子性按文件提供。某次替换失败时，CLI 会报告已经修改的文件。写回无法可靠保留 ACL、xattr、文件所有者和组等额外元数据。未修改的文件不会替换，已修改文件的时间戳正常更新。

Rust 库入口为 cformat::format_source，接受原始 UTF-8 文本和通过 Config::from_yaml 加载的配置，返回输出、变化标记、跳过标记及诊断。

## 制作 RPM

从项目根目录在目标 Linux 发行版和架构上运行。准备 rpmbuild、GCC、Rust 和 Cargo，版本要求见 [cformat.spec](cformat.spec)。先用 Cargo 收集锁定的依赖，再从同一份源码归档离线构建并测试。 [Cargo vendor](https://doc.rust-lang.org/cargo/commands/cargo-vendor.html) [RPM spec 说明](https://rpm.org/docs/latest/manual/spec.html)

```sh
set -eu
project=$PWD
topdir="$project/target/rpmbuild"
name_version=$(rpmspec -q --srpm --qf '%{NAME}-%{VERSION}\n' cformat.spec)
stage=$(mktemp -d)
source_dir="$stage/$name_version"
mkdir -p "$topdir/SOURCES" "$source_dir/.cargo"
cp -R Cargo.toml Cargo.lock .clang-format README.md cformat.spec docs src tests "$source_dir/"
(cd "$source_dir" && cargo vendor --locked vendor > .cargo/config.toml)
tar -C "$stage" -czf "$topdir/SOURCES/$name_version.tar.gz" "$name_version"
rpmbuild -ba --define "_topdir $topdir" "$project/cformat.spec"
```

二进制包在 target/rpmbuild/RPMS 下，源码包在 target/rpmbuild/SRPMS 下。安装二进制包后运行 cformat --init，可在当前项目生成 .clang-format。应用与 RPM 版本应同步更新。仓库当前未声明项目许可证，spec 的 License 字段使用 Unspecified。

## 开发验证

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo build --release
./target/release/cformat --list-rules
```
