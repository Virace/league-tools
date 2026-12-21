# 开发测试说明（单元测试 + 真实样本链路）

本文面向项目开发者，目标是让“改完代码后做完整验证”可重复、可追溯。

与 RiotManifest 联合开发时，每次开始或恢复工作都要查看同级 `../PyManifest` 的 HEAD、近期相关提交和本地改动。内部共用 PyManifest 文档区的 `specs/joint-development.md`，从本仓根目录执行 `python "$HOME/.agents/scripts/resolve_project_document_root.py" --project ../PyManifest` 定位文档根。涉及[区间源与条目窗口](formats_wad.md#区间源与条目窗口)时，用双方当前开发版核对真实读取、缓存和关闭行为，并更新共用记录。独立构建与使用本库无需安装 RiotManifest。双库组合测试由调用方示例维护，使用两份 wheel 按同级 `../PyManifest/docs/TESTING.md` 中的「双库离线验证」运行。它覆盖跨清单目录比较、BIN 回填和输出保护，不进入本仓依赖或默认测试集。

## 0. 开发环境（Windows / WSL）

3.0 由 Maturin 构建。安装 Rust 工具链、平台 C/C++ 编译器和 uv。使用本平台的原生工具和已有虚拟环境，Windows 与 WSL 各自使用独立的构建目录和 Python 环境。标准 CPython 3.10 起支持，开发默认 3.15。先检查现有环境的解释器与项目固定的版本是否一致。版本不一致时使用下文的隔离安装命令。

```powershell
uv lock --check
uv run --no-project --python 3.15 --with ruff ruff check .
uv run --no-project --python 3.15 --with ruff ruff format --check .
cargo fmt --manifest-path native/Cargo.toml --all --check
cargo clippy --manifest-path native/Cargo.toml --locked --workspace --all-targets -- -D warnings
cargo clippy --manifest-path native/Cargo.toml --locked -p league-tools-wasm --target wasm32-unknown-unknown --all-features -- -D warnings
```

全仓 Ruff 检查包括 `.github/scripts`、`tools/wwiser` 和文档中的 Python 示例。最后一条 Clippy 命令用于 Web 改动，需要安装 `wasm32-unknown-unknown` 目标。

## 1. 适用范围

- Python 包的常规测试和独立安装验证。
- 真实样本的 WAD、BIN、events.bnk、audio.bnk、WPK、事件映射及所选 WEM 全链路。
- Web 的独立事件查询、按区间读取和单文件离线调用。参阅 [Web 构建及验证](../web/README.md)。

### 构建与验证原生包

`uv build` 构建 sdist 并从中生成平台 wheel。直接构建当前工作树的 wheel 可调用 Maturin。标准 Python 包导入时加载 `league_tools._native`。3.0 不提供通用 wheel 或后端开关。

```powershell
uv build --python 3.15
# 只需要本机 wheel 时
uv run --no-project --python 3.15 --with maturin==1.16.0 maturin build --locked --release --out dist
```

PR 检查与发布共用 [native-wheels.yml](../.github/workflows/native-wheels.yml)，每种架构在对应的运行器上构建一次，在 CPython 3.10 和 3.15 分别验证。Windows 开发机的本地验证仅覆盖本机平台。

| 平台 | 架构 | 构建方式 |
| --- | --- | --- |
| Windows | x64 | Rust MSVC |
| Linux | x86_64、aarch64 | Maturin 和 Zig，manylinux2014 |
| macOS | Intel、Apple Silicon | 对应架构的 Rust 工具链 |

Linux 发布构建使用以下命令。

```bash
uv run --no-project --python 3.15 --with 'maturin[zig]==1.16.0' --with 'ziglang==0.15.2' maturin build --locked --release --zig --compatibility manylinux2014 --out dist
```

### 隔离 wheel 验证

以下 PowerShell 示例选择本次构建的 Windows x64 包。`--only-group dev` 只安装测试依赖，`--with` 加入指定 wheel，`python -I` 隔离当前目录和用户安装的包。真实样本按后文附加参数。已有其他版本的 `.venv` 时，无需切换或替换它。

```powershell
$wheel = (Get-Item -LiteralPath './dist/league_tools-3.0.0.dev0-cp310-abi3-win_amd64.whl').FullName
foreach ($py in '3.10','3.15') {
    uv run --isolated --locked --only-group dev --python $py --with $wheel python -I -c "import league_tools as lt; print(lt.__file__, lt._native.__file__)"
    if ($LASTEXITCODE) { throw '未加载原生模块' }
    uv run --isolated --locked --only-group dev --python $py --with $wheel python -I -m pytest -q tests
    if ($LASTEXITCODE) { throw '安装包验证失败' }
}
```

与项目解释器一致时，可在开发环境用 `uv run --locked pytest -q`。可编辑安装从 `src/league_tools` 导入，Rust 文件变更后须重新编译扩展。若磁盘上仍是旧扩展，使用对应环境的 `uv pip install --python <解释器路径> --no-deps --reinstall-package league-tools -e .`，重新启动进程核对导入路径。

### 性能和 Web

`scripts/benchmark_audio.py` 对同版本英文客户端默认皮肤运行完整链路。默认先建图，`--direct` 直接映射两份 BNK。两种调用分别加 `--verify` 核对完整摘要，避免将校验和序列化计入耗时。输出包含解释器、版本、包与扩展路径。历史对照在独立目录安装 2.3.0，见[音频性能实测](audio_performance.md)。

Web 需要 `wasm32-unknown-unknown` 目标。构建会列出每种入口的原始、gzip、Brotli 和单文件大小。`verify` 复用现有 VALORANT 样本及 wwiser 参考文件。

```powershell
cargo clippy --manifest-path native/Cargo.toml --locked -p league-tools-wasm --all-features --target wasm32-unknown-unknown --profile web -- -D warnings
npm --prefix web ci --ignore-scripts
npm --prefix web run build
npm --prefix web run verify
```

## 2. 约束与前置条件

- 真实链路测试依赖本地游戏目录（`Champions` 路径）。
- 默认 `NativeHIRC` 路径不依赖 `wwiser.pyz`。
- 样本提取不产生 XML。独立导出和对照见 [tools/wwiser](../tools/wwiser/README.md)。

目录约定（示例）：

```bash
<游戏根目录>: .../英雄联盟 或 .../League of Legends
<Champions目录>: <游戏根目录>/Game/DATA/FINAL/Champions
```

## 3. 测试分层与推荐执行顺序

VALORANT 的 Layer/Blend 真实文件专项测试直接使用已提取的本地 BNK 和官方 wwiser 参考结果。当前不自动收集或下载 VALORANT 样本，准备方式见 [样本目录说明](../tests/fixtures/README.md)。

发布前运行：

```powershell
uv run pytest -q tests/test_valorant_hirc.py --require-valorant-fixtures
```

原生测试核对真实 Layer 父子关系和两个刀具事件的媒体集合。

### 3.1 快速回归（每次改动后至少执行）

```bash
uv run pytest -q
```

### 3.2 已有样本联合测试（不重新提取）

```bash
uv run pytest -q \
  tests/test_audio_fixture_integrity.py \
  tests/test_fixture_manifest.py
```

说明：

- 执行 `tests/test_audio_fixture_integrity.py` 时会自动生成完整链路报告：
  - pytest 的 test_generate_full_chain_report 临时目录下的 full_chain_report.json
- 同一次测试中多个英雄（例如 `--fixture-sample-size 2`）会写入同一个报告文件的 `champions` 数组。

### 3.3 完整链路测试（推荐，优先级最高）

已有样本需保留时，把 --fixture-output 指向任务专用的新目录并传 --fixture-no-clean --fixture-keep-temp。提取与两个验收文件使用同一输出目录。英文客户端传 --fixture-locale en_US。已有不同版本的 .venv 时，把下面的 pytest 参数接在[隔离 wheel 验证](#隔离-wheel-验证)的命令后。

让 pytest 在会话启动前自动提取真实样本，然后执行联合测试：

```bash
uv run pytest -q \
  tests/test_audio_fixture_integrity.py \
  tests/test_fixture_manifest.py \
  --prepare-fixtures \
  --fixture-game-root "<Champions目录>" \
  --fixture-locale zh_CN \
  --fixture-skin 1 \
  --fixture-sample-size 5
```

说明：

- `--fixture-sample-size 5` 表示收集 5 个“完整样本英雄”。
- 脚本默认 `allow_incomplete=False`，不完整样本会跳过，不会进入清单。

## 4. 提取脚本完整用法（`scripts/extract_wad_fixtures.py`）

### 4.1 直接提取（不通过 pytest 钩子）

```bash
uv run python scripts/extract_wad_fixtures.py \
  --game-root "<Champions目录>" \
  --locale zh_CN \
  --skin 1 \
  --sample-size 5 \
  --output tests/fixtures/external
```

### 4.2 常用场景命令

单英雄复现（定位某个英雄问题）：

```bash
uv run python scripts/extract_wad_fixtures.py \
  --game-root "<Champions目录>" \
  --champion Urgot \
  --locale zh_CN \
  --skin 1 \
  --output tests/fixtures/external
```

随机抽样（可复现）：

```bash
uv run python scripts/extract_wad_fixtures.py \
  --game-root "<Champions目录>" \
  --sample-size 5 \
  --shuffle \
  --seed 20260301
```

### 4.3 参数说明（完整）

- `--champion`：单英雄模式（如 `Aatrox`）；不传则多英雄模式
- `--skin`：皮肤编号，默认 `1`
- `--locale`：区域，默认 `zh_CN`
- `--sample-size`：多英雄模式抽样数量，默认 `5`
- `--seed`：随机种子（与 `--shuffle` 配合可复现）
- `--shuffle`：打乱候选英雄顺序
- `--champion-source`：候选来源，支持 `hardcoded/communitydragon/local`
- `--champion-summary-url`：`communitydragon` 模式的数据地址
- `--allow-incomplete`：允许不完整样本（默认不允许）
- `--game-root`：必填，`Champions` WAD 目录
- `--output`：输出目录，默认 `tests/fixtures/external`
- `--include-root-bin`：额外提取 `root.bin`
- `--no-clean`：不清空输出目录
- `--keep-temp`：保留中间临时目录

## 5. pytest 自动提取参数（`tests/conftest.py`）

当使用 `--prepare-fixtures` 时，可用以下参数：

- `--fixture-game-root`（也可用环境变量 `LEAGUE_TOOLS_GAME_ROOT`）
- `--fixture-output`
- `--fixture-locale`（也可用 `LEAGUE_TOOLS_FIXTURE_LOCALE`）
- `--fixture-skin`（也可用 `LEAGUE_TOOLS_FIXTURE_SKIN`）
- `--fixture-sample-size`（也可用 `LEAGUE_TOOLS_FIXTURE_SAMPLE_SIZE`）
- `--fixture-seed`（也可用 `LEAGUE_TOOLS_FIXTURE_SEED`）
- `--fixture-include-root-bin`
- `--fixture-no-clean`

## 6. “完整链路已通过”的判定标准

至少满足以下条件：

1. `tests/test_audio_fixture_integrity.py` 与 `tests/test_fixture_manifest.py` 全部通过。
2. `tests/fixtures/external/manifest.json` 中每个英雄都满足：
   - `missing` 为空数组
   - 存在 `bin/sfx_audio_bnk/sfx_events_bnk/vo_audio_bnk/vo_events_bnk/vo_audio_wpk`
3. 全量回归通过：`uv run pytest -q`

### 6.1 完整链路报告文件（关键核验）

报告路径：

```text
pytest 临时目录 / test_generate_full_chain_report* / full_chain_report.json
```

报告包含：

- 顶层元信息：`schema_version`、`generated_at`、`manifest_meta`
- `champions`：每个英雄一条聚合记录
  - `bin`：类别、事件数量、引用 bank 文件、SFX/VO 事件名
  - `bnk`：版本/ID/支持性、WEM ID 列表、events bank 的 HIRC 摘要
  - `wpk`：声明文件数、提取文件数、WEM ID 列表
  - `mapping`：
    - `sfx_event_to_file_ids`
    - `vo_event_to_file_ids`

`mapping` 的最新结构（已精简）：

- `source_file_ids`：源文件 ID 全量集合（SFX 来自对应 audio BNK；VO 来自对应 WPK）
- `event_to_file_ids`：事件名为 key，value 为命中的 ID 列表
  - 结构示例：`"Play_sfx_ZoeSkin01_Homeguard_intro": [153363794]`
- `unmatched_source_file_ids`：源 ID 中未命中任何事件名的 ID 列表

可选快速检查（查看每个英雄的未命中源 ID 数量）：

```bash
uv run python - <<'PY'
import json
from pathlib import Path

p = Path("请替换为本次 pytest 输出的 full_chain_report.json 路径")
obj = json.loads(p.read_text(encoding="utf-8"))

for c in obj.get("champions", []):
    name = c.get("champion")
    sfx = c.get("mapping", {}).get("sfx_event_to_file_ids", {})
    vo = c.get("mapping", {}).get("vo_event_to_file_ids", {})
    print(
        name,
        "sfx_unmatched=", len(sfx.get("unmatched_source_file_ids", [])),
        "vo_unmatched=", len(vo.get("unmatched_source_file_ids", [])),
    )
PY
```

可选快速检查（读取 manifest）：

```bash
uv run python - <<'PY'
import json
from pathlib import Path
p = Path("tests/fixtures/external/manifest.json")
obj = json.loads(p.read_text(encoding="utf-8"))
required = ["bin","sfx_audio_bnk","sfx_events_bnk","vo_audio_bnk","vo_events_bnk","vo_audio_wpk"]
ok = True
for c in obj.get("champions", []):
    files = c.get("files", {})
    miss = [k for k in required if not files.get(k)]
    if miss or c.get("missing"):
        ok = False
    print(c.get("champion"), "missing_keys=", miss, "missing_field=", c.get("missing"))
print("all_complete=", ok)
PY
```

## 7. 改动类型与最低测试要求

- 仅文档/注释修改：`pytest -q` 可选执行。
- 仅纯函数或解析小逻辑改动：至少执行 `pytest -q`。
- 涉及 `WAD/BIN/BNK/WPK` 解析、路径模板、`audio_mapper`、`_HIRC`、`wwiser` 交互：
  - 必须执行完整链路测试（3.3）
  - 然后执行全量回归（3.1）

## 8. 常见问题

- 错误：缺少 `--fixture-game-root`
  - 原因：未传参数且未设置 `LEAGUE_TOOLS_GAME_ROOT`
- 日志出现大量 `[MISS]`
  - 含义：候选路径未命中，脚本会继续回退尝试；最终以 `manifest` 与 pytest 结果判定
- 核对工具版本时查看开发导出目录中的 JSON 摘要。
