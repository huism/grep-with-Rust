# GNU grep 与 macOS BSD grep 参数行为对照表

## 提示词

```tex
grep 在macos BSD 和 GUN 上各个参数的行为是什么，以及差异是什么？ 汇聚成表格展示给我
```

## 1. 正则表达式与匹配控制


 |  短参数 |  	   长参数 |  	   GNU grep |  	  macOS BSD grep |  	  对比 |  
 |   ----  |   ----  |   ----  |   ----  |   ----  |  
 |   -G  |   	--basic-regexp  |   	BRE 基本正则  |  	BRE 基本正则	 |   ⚠️ 正则引擎不同 |  
 |   -E  |   	--extended-regexp  |   	ERE 扩展正则  |  	ERE 扩展正则	 |   ⚠️ 正则引擎不同 |  
 |   -F  |   	--fixed-strings  |   	字面字符串匹配  |  	字面字符串匹配	 |   ✅  |  
 |   -P  |   	--perl-regexp  |   	PCRE 正则  |  	不支持	 |   ❌  |  
 |   -e  |   	--regexp  |   	指定匹配模式，可重复  |  	同左	 |  ✅ |  
 |   -f  |   	--file	 |   从文件读取匹配模式  |  	同左	 |  ✅ |  
 |   -i  |   	--ignore-case  |   	忽略大小写  |  	同左	 |  ✅ |  
 |   —	  |   --no-ignore-case  |   	取消 -i  |  	不支持	 |  ❌ |  
 |   -v  |   	--invert-match  |   	选择不匹配的行  |  	同左	 |  ✅ |  
 |   -w  |   	--word-regexp	 |   完整单词匹配  |  	同左	 |  ✅ |  
 |   -x  |   	--line-regexp  |   	完整行匹配  |  	同左	 |  ✅ |  
 |   -y  |   	—	 |   -i 的旧别名  |  	同左  |  	 |  ✅ |  

 两者都支持基本正则与扩展正则，但 GNU 和 Apple 使用不同的正则实现，因此不能认为所有表达式、Unicode、字符分类和边界匹配的结果都完全相同。

 ## 2. 输出控制参数

| 短参数 |  长参数 |  GNU grep |  macOS BSD grep |  对比 |
| ---- |  ---- |  ---- |  ---- |  ---- |
| -c |  --count |  输出选中行数量 |  同左 |  ✅ |
| -l |  --files-with-matches |  输出存在匹配的文件名，抑制-c输出 |  输出存在匹配的文件名 |  ✅ |
| -L |  --files-without-match |  输出不存在匹配的文件名，抑制-c输出 |  输出不存在匹配的文件名 |  ✅ |
| -q |  --quiet / --silent |  静默，匹配后结束整个程序 |  静默，结束当前文件搜索 |  ⚠️ |
| -s |  --no-messages |  抑制文件相关错误信息 |  同左 |  ✅ |
| -m N |  --max-count=N |  每个输入源最多选择 N 行 |  同左，边界处理有差异 |  ⚠️ |
| -o |  --only-matching |  仅输出非空匹配片段 |  仅输出匹配片段 |  ⚠️ 边界情况需测试 |
| — |  --color |  支持颜色输出 |  支持颜色输出 |  ⚠️ 配置方式不同 |
| — |  --colour |  --color 的别名 |  同左 |  ✅ |

注意：
- -c 统计的是匹配的行数，而不是正则表达式匹配的次数。
- -l 在第一次匹配后可以结束当前文件的搜索。
- -q 不等于 -s，静默模式仍可能向 stderr 输出错误。
- -m N 的计数针对每个输入源，不是所有输入源累计。

## 3. 文件名、行号和字节偏移

| 短参数 |	长参数	| GNU grep	| macOS BSD grep	| 对比 |
| ---- |  ---- |  ---- |  ---- |  ---- |
| -n |	--line-number	| 输出行号，从 1 开始	| 同左	| ✅ |
| -b |	--byte-offset	| 输出字节偏移，从 0 开始	| 同左	| ✅ |
| -H |	--with-filename	| 强制显示文件名前缀	| 同左	| ✅ |
| -h |	--no-filename	| 禁止文件名前缀	| 同左	| ✅ |
| — |	--label=NAME	| 自定义 stdin 名称	| 同左	| ✅ |
| -T |	--initial-tab	| 使用 Tab 对齐输出	| 不支持	| ❌ |
| -Z |	--null（GNU）	| 文件名后使用 NUL 字节	解压 gzip | 文件后搜索	| ⚠️ |
| — |	--null	| 文件名后使用 NUL 字节	| 同左	| ✅ |

特别注意 -Z，同一个短参数在两个平台上表示完全不同的功能。

如果需要跨平台使用 NUL 分隔文件名，应使用长参数 --null。

另外，-h 只控制文件名前缀，不代表禁止 -l 输出文件名。

## 4. 上下文控制

| 短参数| 	长参数	| GNU grep | 	macOS BSD grep	| 对比 |
| ---- |  ---- |  ---- |  ---- |  ---- |
| -A N| 	--after-context=N | 	匹配行之后 N 行	| 同左	✅ |
| -B N	| --before-context=N | 	匹配行之前 N 行| 	同左	✅ |
| -C N| 	--context=N	 | 匹配行前后各 N 行| 	同左	✅ |
| -C |	 —	| 缺少参数，报错 | 	默认前后各 2 行	| ⚠️ |
| -N（数字）| 	—	 | 等价于 -C N	| 同左	| ✅ |
| —	| --group-separator=SEP | 	自定义上下文组分隔符	| 不支持	❌ |
| —	| --no-group-separator | 	不输出上下文组分隔符	| 不支持	❌ |

默认的上下文输出格式基本一致：
```tex
文件名:行号:匹配内容
文件名-行号-上下文内容
--
```
匹配行使用 :，上下文行使用 -，不连续的上下文组使用 -- 分隔。

## 5. 文件、目录及符号链接

| 短参数 |	长参数	| GNU grep	| macOS BSD grep	| 对比 |
| ---- |  ---- |  ---- |  ---- |  ---- |
| -r |	--recursive	| 递归，跟随命令行指定的符号链接	| 递归，默认不跟随符号链接	| ⚠️ |
| -R |	--dereference-recursive（GNU）	| 递归，跟随所有符号链接	与 -r | 相同	| ⚠️ |
| -O |	—	| 不支持	| 仅跟随命令行指定的符号链接	| ❌ |
| -p |	—	| 不支持	| 不跟随符号链接	| ❌ |
| -S |	—	| 不支持	| 跟随所有符号链接	| ❌ |
| -d | ACTION	--directories=ACTION	| 目录处理方式	| 同左，递归链接策略不同	| ⚠️ |
| -D | ACTION	--devices=ACTION	| 设备、FIFO、socket 处理方式	| 同左	| ✅ |
| — |	--include=GLOB	| 包含指定文件	| 同左，匹配规则有差异	| ⚠️ |
| — |	--exclude=GLOB	| 排除指定文件	| 同左，匹配规则有差异	| ⚠️ |
| — |	--exclude-dir=GLOB	| 排除指定目录	| 同左，匹配规则有差异	| ⚠️ |
| — |	--include-dir=GLOB	| 不支持	| 包含指定目录	| ❌ |
| — |	--exclude-from=FILE	| 从文件读取排除规则	| 不支持	| ❌ |

Apple 源码确认 -r 和 -R 进入同一递归逻辑，并使用 -O、-p、-S 单独控制符号链接。


递归行为等价关系：

| 目标行为 |	GNU grep	| macOS BSD grep |
| ---- |  ---- |  ---- |
| 递归且不跟随任何符号链接 |	无直接等价的单一选项	| -rp |
| 递归且仅跟随命令行指定的链接 |	-r	| -rO |
| 递归且跟随所有符号链接 |	-R	| -rS |

## 6. 二进制文件与输入数据

| 短参数 |	长参数	| GNU grep |	macOS BSD  grep	| 对比 |
| ---- |  ---- |  ---- |  ---- |  ---- |
| -a |	--text	| 二进制数据按文本处理	| 同左	| ✅ |
| -I |	—	将二进制文件视为无匹配	| 同左	| ⚠️ | 检测机制不同 |
| -U |	--binary	Linux | 下基本无效果	| 恢复二进制文件处理模式	| ⚠️ |
| -z |	--null-data	NUL | 作为输入、输出记录分隔符	| 支持，但部分输出分支仍使用换行	| ⚠️ |
| — |	--binary-files=text	| 等价于 -a	| 同左	| ✅ |
| — |	--binary-files=without-match	等价于 -| I	| 同左	| ✅ |
| — |	--binary-files=binary	| 二进制文件处理模式	| 同左，输出行为不同	| ⚠️ |
| — |	--line-buffered	| 行缓冲输出	| 同左	| ✅ |
| — |	--mmap	GNU 3.12 | 不支持	| 支持内存映射读取	| ❌ |
| -u |	—	旧兼容选项	Apple 源码进入 | mmap | 模式，但手册称无效果	| ⚠️ |

还有一个容易忽略的区别：

| 二进制匹配提示 |	GNU grep 3.12	| macOS BSD grep |
| ---- |  ---- |  ---- |
| 输出位置 |	stderr	| stdout |
| 提示内容 |	grep: 文件名: binary file matches	| Binary file 文件名 matches |

对于 -z，Apple 的源码中普通行输出使用 fileeol，但 -o 的匹配片段仍然直接输出换行符，因此不能简单认为 -z 在所有组合下完全一致。

## 7. 压缩文件相关参数

这些参数是 macOS BSD grep 特有的直接解压搜索功能。

| 短参数 |	长参数	 | GNU grep	| macOS BSD grep |
| ---- |  ---- |  ---- | ---- |
| -J |	--bz2decompress | 	不支持	| 搜索 bzip2 压缩文件 |
| -M |	--lzma | 	不支持| 	搜索 LZMA 压缩文件 |
| -X |	--xz | 	不支持	| 搜索 XZ 压缩文件 |
| -Z |	--decompress | 	表示文件名 NUL 分隔	| 搜索 gzip 压缩文件 |

GNU/Linux 通常使用 zgrep、xzgrep、bzgrep 等工具实现压缩文件搜索。

## 8. 帮助、版本与环境变量

| 参数或变量 |	GNU grep	 | macOS BSD grep  |	对比 |
| ---- |  ---- |  ---- | ---- |
| -V |	输出版本 |	输出版本 | 	✅ |
| -- |version |	输出版本 | 	输出版本	✅ |
| -- |help |	stdout 输出帮助，退出码 0	 | stderr 输出用法，退出码 2（所查源码）	⚠️ |
| -- |	结束选项解析 |	同左 | 	✅ |
| GREP_COLOR |	已废弃 |	控制匹配颜色 | 	⚠️ |
| GREP_COLORS |	多种输出元素颜色配置 |	不支持 GNU 的完整配置机制 | 	⚠️ |
| GREP_OPTIONS |	新版本已移除 |	支持默认选项	 | ⚠️ |
| LC_ALL |	控制 | locale | 	同左	 | ⚠️ 实现可能不同 |
| LC_CTYPE |	控制字符分类和编码 |	同左 | 	⚠️ |
| LANG |	设置 | locale	 | 同左	 | ✅ |

Apple 的 --help、GREP_OPTIONS 等行为可以从其参数解析源码直接确认。

补充修正：前面表格中不带参数的 -C，Apple 源码实际上也要求短选项 -C 提供参数；默认上下文为 2 行的分支适用于不带值的长选项 --context。

## 9. 组合参数行为对照表（重点）

单个选项的行为通常比较一致，真正需要做兼容处理的是组合选项。

假设测试数据如下：

```bash
printf 'hello hello\nhello\nworld\n' > a.txt
printf 'world\n' > b.txt
```

其中：
- a.txt：2 行匹配，3 次匹配。
- b.txt：0 行匹配。

| 命令	| GNU grep 输出	| macOS BSD grep 输出 |	差异 |
| ---- |  ---- |  ---- | ---- |
| grep -c hello a.txt |	2 |	2	| ✅ |
| grep -c hello b.txt |	0 |	0	| ✅ |
| grep -l hello a.txt |	a.txt |	a.txt	| ✅ |
| grep -l hello b.txt |	无 |	无	| ✅ |
| grep -L hello a.txt |	无 |	无	| ✅ |
| grep -L hello b.txt |	b.txt |	b.txt	| ✅ |
| grep -lc hello a.txt |	a.txt |	1\na.txt	| ⚠️ |
| grep -cl hello a.txt |	a.txt |	1\na.txt	| ⚠️ |
| grep -lc hello b.txt |	无	 | 0	| ⚠️ |
| grep -Lc hello a.txt |	无 |	2	| ⚠️ |
| grep -Lc hello b.txt |	b.txt	 | 0\nb.txt	| ⚠️ |
| grep -ql hello a.txt |	无 |	无	| ✅ |
| grep -qc hello a.txt |	无 |	无	| ✅ |
| grep -qL hello a.txt |	无 |	无	| ✅ |
| grep -qlc hello a.txt |	无 |	无	| ✅ |
| grep -nc hello a.txt |	2 |	2	| ✅ |
| grep -oc hello a.txt |	2 |	2	| ✅ |
| grep -vc hello a.txt |	1 |	1	| ✅ |
| grep -m1c hello a.txt |	1 |	1	| ✅ |
| grep -nl hello a.txt |	a.txt |	a.txt	| ✅ |
| grep -hl hello a.txt |	a.txt |	a.txt	| ✅ |
| grep -Hc hello a.txt |	a.txt:2 |	a.txt:2	| ✅ |
| grep -hH hello a.txt |	带文件名前缀 	| 不带文件名前缀（所查源码）	| ⚠️ |
| grep -lL hello a.txt |	无 |	| 无| 	✅ |
| grep -Ll hello a.txt |	a.txt |	a.txt	| ✅ |

Apple 源码表明，-c 与 -l、-L 的输出是独立处理的，而 -q 会抑制这些正常输出。此外，Apple 的 -h 会设置独立的隐藏文件名标志，后续 -H 没有将其清除。

## 10. 参数优先级

| 组合关系	| GNU grep |	macOS BSD grep | 
| ---- |  ---- |  ---- | 
| -q 与 -c |	-q 优先 | 	-q 优先 | 
| -q 与 -l |	-q 优先	 | -q 优先 | 
| -q 与 -L |	-q 优先 | 	-q 优先 | 
| -l 与 -c |	-l 优先	 | 同时输出 | 
| -L 与 -c |	-L 优先 | 	同时输出 | 
| -c 与 -o |	-c 优先 | 	-c 优先 | 
| -l 与 -L |	最后指定的有效	 | 最后指定的有效 | 
| -x 与 -w |	-x 优先	 | -x 优先 | 
| -h 与 -H |	最后指定的有效 | 	-h 优先 | 
| -E 与 -F |	冲突报错 | 	最后指定的有效 | 
| -i 与 --no-ignore-case	 | 最后指定的有效 |	不支持后者 | 

## 11. 多个输入源处理差异

| 行为 |	GNU grep	| macOS BSD grep |
| ---- |  ---- |  ---- | 
| 文件处理顺序 |	命令行指定顺序| 	同左 |
| 未指定文件 |	默认 stdin| 	同左 |
| - |	stdin	| 同左 |
| stdin 默认名称 |	(standard input)| 	同左 |
| 多个文件默认显示文件名前缀 |	是| 	是 |
| 每个文件独立统计 -c |	是| 	是 |
| 每个文件独立统计 -m |	是	| 是 |
| 每个文件重新计算行号 |	是| 	是 |
| 每个文件重新计算字节偏移 |	是| 	是 |
| -l 匹配后停止当前文件 |	是	| 是 |
| -L 匹配后停止当前文件 |	是| 	所查源码不主动停止 |
| -q 匹配后停止当前文件 |	是| 	是 |
| -q 匹配后停止整个程序 |	是| 	否 |
| -q 匹配后继续打开后续文件 |	否| 	是 |

Apple 的文件循环在 -l 或 -q 下会提前终止，但没有将 -L 纳入这个提前终止条件。外层文件遍历也没有在静默模式匹配成功后立即退出。

## 12. 退出状态码

| 搜索结果 |	GNU grep | 	macOS BSD grep | 
| ---- |  ---- |  ---- | 
| 存在选中行 |	0 | 	0 | 
| 不存在选中行 |	1 | 	1 | 
| 文件打开失败 |	2 | 	2 | 
| 正则表达式错误 |	2 | 	2 | 
| 参数解析错误 |	2 | 	2 | 
| 存在匹配，但发生文件错误 |	2 | 	2 | 
| -q | 存在匹配，但发生文件错误	0 | 	0 | 
| -q | 不存在匹配，且发生文件错误 | 	2 | 	2 | 
| -s | 发生文件错误	2 | 	2
| --help |	0 | 	2（所查源码） | 

特别注意，退出码不能简单地根据 stdout 是否有内容来判断。

例如 -c 即使输出 0，也可能返回状态码 1；-q 即使没有任何输出，也可能返回状态码 0。-L 的退出状态还存在历史版本差异，应当单独测试。

## 13. Rust 项目中的兼容性设计建议
根据上述差异，我建议将兼容性分为四个层次。

| 层次 |	负责处理的差异 |
| ---- | ---- |
| 参数解析 |	-P、-Z、-E/-F、-h/-H |
| 输入处理 |	递归、符号链接、二进制文件 |
| 搜索控制 |	-q、-l、-L、-m |
| 输出控制 |	-lc、-Lc、颜色、分隔符 |

## 14. 建议优先实现的差异

如果你目前正在逐步完善 grep，不需要一次性实现所有平台差异。

| 优先级 |	功能 |	实现难度 |
| ---- | ---- | ---- |
| P0 |	-lc、-Lc 组合输出 |	低 |
| P0 |	-q 全局提前退出 |	低 |
| P0 |	退出状态码 |	低 |
| P0 |	多输入源处理 |	中 |
| P0 |	-h、-H 优先级 |	低 |
| P1 |	-l、-L 提前终止 |	低 |
| P1 |	-E、-F 参数冲突 |	低 |
| P1 |	二进制文件处理 |	中 |
| P1 |	-A、-B、-C 上下文 |	中 |
| P2 |	-r、-R 符号链接 |	中 |
| P2 |	-z、-Z、--null |	中 |
| P2 |	文件过滤规则 |	中 |
| P3 |	PCRE 正则 |	高 |
| P3 |	压缩文件搜索 |	高 |
| P3 |	locale 与正则细节兼容 |	高 |