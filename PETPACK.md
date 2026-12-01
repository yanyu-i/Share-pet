# .petpack 格式

## 单宠包

单卷普通 ZIP 包包含 3–9 个文件，条目名精确匹配。中央目录最多 8 KiB。应用在内存中读取。格式 1 保持 M1 的三条目结构。添加自定义状态图后，导出使用格式 2。

| 条目 | 内容与限制 |
|---|---|
| manifest.json | UTF-8 JSON，上限 16 KiB。format_version 为 1 或 2，min_app_version 为 SemVer。files 保存其余文件的精确名称和小写十六进制 SHA-256。 |
| config.json | UTF-8 JSON，上限 16 KiB。必填 name、author（各 1–64 个可显示字符）、size（正整数像素值，类型为无符号 16 位整数）、bubbles（布尔值）。窗口显示会适配当前显示器，保留文件内的目标大小。额外配置字段读取后舍弃。 |
| assets/base.png | 单张可解码的 PNG，文件 ≤8 MiB，宽高各 ≤1024 像素。读取后重新编码为 RGBA PNG。 |
| assets/{状态}.png | 格式 2 可附带 normal、happy、bored、tired、starving、sleeping 各一张 PNG，应用相同的大小和解码规则。缺失的状态使用基础图。 |

整包及申报解压大小各上限 36 MiB。确认前只保留内存预览。确认后采用同目录临时文件替换当前活动包。取消不落盘。点击穿透是本机操作模式。

本地文件通过内部哈希验证清单一致性。应用可以读取 M1 的格式 1 单宠包。

## 小队包

小队包采用同一扩展名，外层为普通未压缩 ZIP，最大 192 MiB。包括 `team-manifest.json` 和依次编号的 `pets/0.petpack` 到 `pets/5.petpack`，成员数为 1–6。每个成员包独立通过单宠校验。

清单包含版本 `format_version: 1`、厂商列表 `providers` 和按顺序排列的 `pets`。每个成员声明固定路径、SHA-256 和可空的 `provider`。厂商值为 `deep_seek`、`kimi_cn`、`kimi_global`、`open_router`。空绑定代表聚合。清单保存厂商标识和形象设置，接收者在应用内连接自己的凭据。

带链接的导入使用 `pet://import?sha256=<整包64位十六进制摘要>`。应用先校验本地文件的整包 SHA-256，再验证内容和生成预览。
