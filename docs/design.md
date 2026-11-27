# CFormat 设计文档

CFormat 是用 Rust 实现的 C 源码格式化工具，可通过命令行或库调用。它从 Tree-sitter 具体语法树（CST）定位可修改的空白，用局部文本编辑应用显式启用的规则。每个编辑阶段都会检查权限和输出，有改动时再验证整套规则的幂等性。本文记录当前实现，并给出宏对齐的扩展设计。

## 目标与适用范围

- 面向 Linux 上的 C 源码，支持处理单文件、标准输入和递归目录。
- 支持按项目选择缩进、制表符转换、控制语句空格、大括号换行和指针对齐。
- 参数原有分行、结构体成员空白、宏及其他受保护文本由各规则的权限约束共同保障。大括号换行可修改相邻语法标记间的行数。
- 支持合法 UTF-8、LF、CRLF 和无末尾换行。UTF-8 BOM 会被拒绝。CST 和标记一致性用于验证编辑，宏展开、类型解析和编译语义由 C 工具链负责。

## 模块职责

| 模块 | 职责 |
| --- | --- |
| [config.rs](../src/config.rs) 与 [clang_style.rs](../src/config/clang_style.rs) | 严格读取配置，将 clang-format 顶层选项解析为内部规则，并校验旧版配置。 |
| [lib.rs](../src/lib.rs) | 提供库入口，注册已启用规则，执行分阶段格式化和幂等性检查。 |
| [source.rs](../src/source.rs) | 构建 CST 和物理行索引，识别保护行与无法可靠处理的源码。 |
| [kernel_loops.rs](../src/kernel_loops.rs) | 将语句位置的内置 Linux 遍历宏适配为解析用的循环节点。 |
| [indentation.rs](../src/indentation.rs) | 计算结构层级和续行视觉列，生成缩进或 Tab 转换编辑。 |
| [whitespace.rs](../src/whitespace.rs) | 定位控制语句中允许修改的两个同行间隔。 |
| [brace_wrapping.rs](../src/brace_wrapping.rs) | 定位大括号、else 和 do-while 尾部的换行边界，处理显式的大括号缩进。 |
| [pointer_alignment.rs](../src/pointer_alignment.rs) | 查找指针声明中的星号及相邻空白，处理多级指针和指针限定符。 |
| [edit.rs](../src/edit.rs) | 校验编辑、应用修改、重新解析，并检查保护行和非目标字节。 |
| [main.rs](../src/main.rs) 与 [file_io.rs](../src/file_io.rs) | 处理 CLI 参数、发现文件、生成差异及执行原子写回。 |

## 配置与处理顺序

CLI 默认读取当前目录的 .clang-format，也可用 -c 指定。顶层选项采用 clang-format 命名，省略的选项保留原样。Version: 1 的旧版配置可通过 -c 继续加载，并以 Rules 下的 Enabled 激活各条规则。两种配置均拒绝未知字段、重复键、错误类型和非法枚举。示例文件也作为 --init 的内置模板。参见 [带注释的示例配置](../.clang-format)。

BreakBeforeBraces 支持 Attach、Linux、Mozilla、Stroustrup、Allman、Whitesmiths、GNU、WebKit 和 Custom。选择预设时只执行对应的 C 大括号布局。选择 Custom 时按 BraceWrapping 中显式出现的子项调整。顶层 PointerAlignment 支持 Left、Right 和 Middle，省略该项即保留现有指针写法。缩进、Tab 和控制括号空格也采用支持的 clang-format 顶层键。 [配置说明](../README.md)

本例只修改函数和控制语句的左大括号布局。指针、宏、缩进和其他大括号选项保留原样。

```yaml
BreakBeforeBraces: Custom
BraceWrapping:
  AfterFunction: true
  AfterControlStatement: Never
```

### 执行阶段

1. 校验配置。若没有实际启用的规则，合法输入直接返回。
2. 解析源码并检查保护范围。默认策略 SkipFile 返回原文件及原因，Error 返回错误。
3. 依次执行大括号位置、控制语句空格、指针对齐、结构缩进或 Tab 转换。每个阶段基于当前文本重新解析。Indentation 和 TabConversion 使用同一类行首范围，因此配置上互斥。
4. 在各阶段完成后应用显式设置的 IndentBraces。这个顺序使大括号额外缩进按照最终行布局计算。
5. 若输出有修改，用相同配置重新执行完整规则序列。第二次输出须与第一次逐字节相同，否则整个格式化请求返回校验错误。

Rust 库入口 [format_source](../src/lib.rs) 接受 &str 和 &Config，返回 FormatResult，包含输出、变化标志、跳过标志和诊断。规则通过 FormatRule 产生 TextEdit。每项编辑携带 UTF-8 半开字节区间、原文、替换文本和 RuleId。

## 规则权限与行为

| 规则 | 编辑范围 | 关键选项与行为 |
| --- | --- | --- |
| Indentation | 非空、未保护行的行首 ASCII 空格和 Tab | 按函数、聚合类型、语句块、控制结构和显式启用的标签策略计算层级。IndentWidth 和 TabWidth 取 1–16。 |
| TabConversion | 非空、未保护行的行首 ASCII 空格和 Tab | 按视觉列转换为 Tab 或 Space。Tab 前进至下一制表位，保持原缩进列数。 |
| Whitespace | 同一行控制关键字到左括号，以及条件右括号到直接块左大括号的间隔 | 子项 true 输出一个空格，false 输出零个空格，省略则保留。do-while 的尾部只调整 while 与左括号之间的空白。 |
| BraceWrapping | 支持的相邻语法标记间空白，以及符合条件的大括号行首 | 支持函数、控制语句、struct、enum、union、else 和 do-while 尾部。可在合法间隔内插入或合并一个换行。 |
| PointerAlignment | 同一行指针声明中经 CST 确认的空白间隔 | Left 为 int* p，Right 为 int *p，Middle 为 int * p。旧版 Style: Preserve 或顶层省略该字段可保留现状。 |

### 缩进与结构体成员

UseTab 设为 Never 时，规则调整的块缩进和续行缩进都使用空格。ForIndentation 以 Tab 表示完整制表位，并用空格补齐余量及对齐列。Relative 用锚点的视觉列变化量平移续行。锚点不明确、续行会变成负列，或平移会涉及保护行时，保留相关缩进。KeepOriginal 保留续行原有的行首字节，在调整锚点会破坏对齐时也保留该锚点。

PreserveStructMemberIndentation: true 让结构缩进规则保留 struct 成员原有行首。成员声明里的纵向对齐和单空格写法均可保留。TabConversion 仍按自身规则处理行首。显式启用 PointerAlignment 的 Left 或 Right 时，允许调整指针成员的星号附近空白。需要保留原有字段排版时使用 Preserve。

### 大括号与指针的边界

AfterControlStatement 支持 Never、MultiLine 和 Always。AfterCaseLabel、AfterFunction、AfterStruct、AfterEnum、AfterUnion、BeforeElse 与 BeforeWhile 的布尔值控制换行或同行。SplitEmptyFunction 只处理左大括号已换行的空函数，false 将其写为同一行的 {}。两个语法标记之间包含注释或空白行时保留布局。新插入的换行沿用附近行的编码。

常规多级指针的相邻星号可以合并成一组。逗号后的声明、函数指针括号内部的星号靠变量名。指针限定符保留次序。跨行的指针位置、无名指针类型和可能被解析成乘法的裸类型名局部语句保留原样。普通乘法与解引用不属于指针对齐规则的范围。

## Linux 内核循环宏语法适配

基于原始 CST 查找语句起始处的内置遍历宏调用。候选来自实际标识符和参数节点。解析缓冲区用等字节长度的循环头表示候选并重新解析，源码的物理行和字节偏移保持一致。只有候选与循环节点、括号范围和语句体匹配且重解析成功，才使用适配后的 CST。

格式化规则沿用普通循环头与语句体的权限。关键字间隔和叶标记校验映射回实际宏名的范围，写回始终应用到原始源码。宏定义、表达式中的调用、保护行和未确认的宏用法按原有安全策略处理。支持的内置宏见 [内核遍历宏列表](../README.md#linux-内核语法)。

声明属性、自定义语句宏和链表类型实参的适配也使用等长解析缓冲区。通过声明位置、语句节点和参数节点校验后，记录适配位置的原始字节，并在应用编辑后逐项比较。就地定义的函数式宏通过尝试解析宏的替换文本来判断是否为完整语句或结构体成员声明，并追踪定义、取消定义、包含指令及条件分支。DEFINE_OPTIONAL_TYPE 在独立成行且解析器将它错连到后续 typedef 的位置单独识别。其他外部语句宏可通过 StatementMacros 配置。

## 保护范围与编辑验证

SourceContext 为每个物理行记录行首、缩进末尾、正文末尾和行尾字节位置。保护范围包含预处理指令、反斜杠拼接链、注释与字面量所在整行，以及真实注释标记的 cformat off/on 或 clang-format off/on 区域。未闭合的 off 保护至文件末尾。条件编译指令整行保护。各分支能独立配对且语法可解析时，按外围 C 作用域计算内部缩进。分支的括号配对无法确定时跳过整个文件。解析错误、缺失语法节点和部分不明确的语言扩展也会触发保守处理。

校验器从当前 CST 和配置重新计算允许的编辑位置。它检查字节区间、原文、替换文本和重叠情况，并拒绝会触及保护行的编辑。缩进和同行规则还检查行数、各行的换行编码和非目标字节。大括号换行使用独立路径校验合法性，并检查保护行的字节序列。应用任何一类编辑后，程序都会重新解析并比较 CST 节点结构和叶标记文本。

## 宏空白扩展设计

### 当前行为

所有 #define 行与反斜杠续行都处于保护范围内。宏名后留一个空格或留多个空格来做纵向对齐，当前都会原样保留，无需额外配置。现有 YAML 还没有用于改写宏对齐的选项。

```c
#define NZFS_MAGIC 0x41
#define NZFS_READY       1
#define NZFS_RETRY_LIMIT 3
```

### 拟议配置

采用 clang-format 同名的 AlignConsecutiveMacros 作为扩展方向。省略该项时沿用 CFormat 现有的逐字节保留策略。Consecutive 可用于对齐相邻宏的第一个替换标记。当前版本尚不能启用该项。 [LLVM 配置说明](https://clang.llvm.org/docs/ClangFormatStyleOptions.html#alignconsecutivemacros)

```yaml
AlignConsecutiveMacros: Consecutive
```

宏名后已有的单空格写法可通过省略该项保留。将所有宏统一成单空格属于单独的空白策略，clang-format 的 AlignConsecutiveMacros 只表达是否进行列对齐以及分组范围。

首批仅纳入同一缩进层级、相邻且带替换内容的单行对象式宏。空行、注释、条件编译边界及其他指令结束分组。条件编译组内部、多行宏、函数式宏、空替换列表和格式化关闭区域继续保留。函数式宏要求宏名与左括号相邻，因此把间隔误加到 #define F(x) 的 F 与左括号之间会改变宏的种类。对象式定义 #define F (x) 则必须保留这道分隔。

实现应为宏定义头建立专项编辑权限，保留现有预处理保护范围。每次编辑只替换宏名与首个替换标记之间的 ASCII 空格或 Tab。校验需要确认宏种类、宏名及替换标记序列一致，并检查其他预处理行原样保留。验收覆盖两种已有空格写法、按列对齐、按组断开、对象式括号替换、函数式宏、多行续接及幂等性。

## 按行处理模式

--line-only 通过独立的词法扫描调整行首，不调用 Tree-sitter。词法状态区分代码、块注释、行注释、字符串字面量和字符字面量。反斜杠拼接链完整保留，扫描时仅认定其一起组成一个逻辑行。结构缩进使用可见大括号层级，圆括号和方括号续行继续使用原缩进。各条件分支从同一入口深度开始。分支出口不同则保留后续结构缩进。源码中的分号、行内内容和换行不参与改写。语法相关规则继续由默认模式负责。

## CLI 与文件写回

递归处理由 -r 或旧版配置的 Files.Recursive 开启。默认仅选 .c 和 .h，按目录名排除 .git、build 和 third_party。文件发现跳过扫描到的符号链接，拒绝显式路径中的符号链接，并按规范路径排序去重。

```sh
cformat -c .clang-format --diff -r ./src
cformat -c .clang-format --check -r ./src
cformat -c .clang-format -i -r ./src
```

默认模式向 stdout 输出单文件或 stdin 的结果。--diff 输出统一差异。--check 仅检查。-i 仅写回有变化的文件。诊断写入 stderr。--syntax-log FILE 可显式创建独立日志，记录跳过原因、解析位置和源码片段。日志在开始源码写回前完成写入，已存在的日志路径会报 I/O 错误。

| 退出码 | 含义 |
| --- | --- |
| 0 | 成功。check 模式下所有被选中的文件均通过 |
| 1 | check 发现需要格式化的文件 |
| 2 | 参数或配置内容错误 |
| 3 | I/O 错误，包括配置文件不存在 |
| 4 | 解析或规则失败，或 check 遇到跳过的文件 |
| 5 | 编辑权限、一致性或幂等性校验失败 |

CLI 在写入前完成所有格式化计划和变更文件的预检查。每次写回在原目录创建临时文件，再复核原文件的身份、元数据和内容，最后原子替换。Linux 上保留 Unix 权限并拒绝改写多硬链接文件。原子性以文件为单位，批量中途失败会报告已经写回的路径。ACL、扩展属性及所有权可能随替换变化。并发编辑与最终替换之间仍有竞争窗口。

## 构建与验收

使用稳定版 Rust、Cargo 和 C 编译器构建。Linux x86_64 是当前验证目标。测试覆盖严格配置、规则组合、结构样例逐字节比较、LF 与 CRLF、受保护源码、幂等性、目录扫描、写回前文件变动及退出码。参见 [测试目录](../tests) 和 [构建说明](../README.md)。

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo build --release --locked
./target/release/cformat --validate-config -c .clang-format
```

函数参数重排、结构体成员自动列对齐、空行管理、头文件排序、注释格式和行尾空白清理属于后续规则。增加规则时，需要同时定义配置行为、编辑权限、与现有规则的顺序关系，以及相应的回归测试。
