# 离线核对 Wwise 对象和媒体引用

这里只放开发工具。脚本不下载程序，不搜索 PATH，也不创建 pickle。使用自己确认来源的 [wwiser.pyz](https://github.com/bnnm/wwiser/releases/tag/v20260808)，不需要把它加入 Git。此次验证使用 v20260808，官方发布附件 SHA-256 为 `f4ba1368895adab285f27fa37b142e5da805bcc6fb77e8daba282dac65d89411`。

在仓库根目录执行。已有虚拟环境时指向独立的 UV_PROJECT_ENVIRONMENT。导出使用当前 Python，每次指定新的输出目录，不覆盖既有 XML 或记录。

~~~powershell
$banks = Get-ChildItem tests/fixtures/external/bnk/*events.bnk | ForEach-Object FullName
uv run --locked python tools/wwiser/export_xml.py --tool tools/wwiser/wwiser.pyz --out .temp/reference/xml @banks
uv run --locked --group reference python tools/wwiser/compare_hirc.py --xml .temp/reference/xml @banks
uv run --locked --group reference pytest -q tools/wwiser
~~~

已经有 XML 时直接运行第二条。指定单一 XML 文件时只传对应的 BNK。只保留特定子图时增加 `--partial`，该模式跳过整库对象 ID 集合比较，仍检查所给对象的字段和事件映射。例子如下。

~~~powershell
$dir = 'tests/fixtures/external/valorant'
uv run --locked --group reference python tools/wwiser/compare_hirc.py --partial --xml "$dir/layer.xml" "$dir/SB_Weapons_Base.bnk"
~~~

导出时每份 JSON 记录工具版本、工具摘要、输入与 XML 摘要。比对工具按原始动作、子关系、音乐播放列表与决策树独立遍历，逐库输出一行 JSON。差异包含对象 ID、字段、XML 值和原生值，退出码非零。媒体比较采用 referenced_ids，包含非播放动作的目标关系。产品端应检查事件状态并使用 media_ids。实际状态组合、概率、所有 HIRC 类型及未提供的 Bank 版本未在此比较。
