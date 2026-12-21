# 从 test 到 package 发布 league-tools

日常开发和回归使用 `test`。默认分支 `package` 通过 PR 接收待发布的变更。发布 GitHub Release 后，[Python 工作流](../.github/workflows/python-publish.yml) 会构建并上传到 PyPI。[Web 发布到 npm](#web-发布到-npm) 由独立标签触发。

## 发布前验证

在 `test` 核对版本和变更范围，确认 `pyproject.toml` 与 `uv.lock` 一致。Python 正式版使用 `X.Y.Z`，修改版本后运行 `uv lock`。Web 包独立管理版本，不随 Python 发布。检查 GitHub 标签和 PyPI，避免重复发布已有版本。

```sh
git status --short --branch
git diff --cached --name-only
git fetch origin package test --tags
uv lock --check
uv run --locked pytest -q
uv build
```

从 3.0 起，Python 包依赖 Rust 扩展。构建机需要 Rust 和 C 编译工具链。`uv build` 先用 Maturin 生成 sdist，再从该源码包编译当前平台的 wheel。检查 sdist 包含 `native/Cargo.lock`、PyO3 绑定、`core` 和 `media`，并按[开发测试说明](development_testing.md)隔离安装 wheel，确认 `league_tools._native` 的加载路径。真实样本只在具备对应文件的环境中验证。

Python 的 `xxhash` 和 `zstd` 只用于测试对照。Dependabot 将它们归入开发依赖，开发依赖更新不会触发自动合并或补丁发布。当前没有 Python 运行时依赖，Rust 依赖更新需单独检查 `native/Cargo.lock` 和原生构建。

## 通过 PR 合并到 package

1. 对照 `origin/package` 检查待发布的文件和提交。此前若采用压缩合并，两个分支可能内容相同而提交历史不同。用 `git diff origin/package test` 检查实际差异。
2. 从最新 `origin/package` 创建发布分支，例如 `build/league-tools-X.Y.Z`。按顺序挑选本轮提交，保留发布分支上已有的维护更新。检查 `git diff --stat origin/package...HEAD`，确认没有重复引入历史版本或遗漏本轮文件。
3. 推送发布分支并向 `package` 创建 PR。核对变更文件、评论和 [Package CI](../.github/workflows/package-ci.yml)。检查包括两个 Python 版本的源码测试、从 sdist 构建以及五个平台的原生 wheel。解决冲突或失败后，重新检查最新提交。
4. 获准后压缩合并，记录合并提交。重新获取 `origin/package`，核对合并结果、版本号和提交内容。若合并期间分支前进，先确定实际待发布的提交，避免误标其他变更。

## Web 发布到 npm

[Publish Web Package](../.github/workflows/web-publish.yml) 手动运行时只构建和试装，可下载 `league-tools-web` 归档。只有新推送的 `web-vX.Y.Z` 正式版标签会触发 npm 发布。无需创建 Web GitHub Release。

### 首次绑定

1. 在 GitHub 为 `Virace/league-tools` 配置环境 `npm`，部署来源仅允许标签 `web-v*`。确认 `web-publish.yml` 已进入 `package`。
2. [npm trust](https://docs.npmjs.com/cli/v11/commands/npm-trust/) 要求包已存在。本包已用 `league-tools-web@0.0.0` 占位，无需再次从本机发布。首次上传后 `bootstrap` 和 `latest` 都指向占位包，不含运行时代码。首个正式版由工作流更新 `latest`。
3. 在 npm 包设置的 [Trusted publishing](https://docs.npmjs.com/trusted-publishers/) 中选择 GitHub Actions，填入下方命令对应的仓库、工作流文件名和环境，仅允许 `npm publish`。也可在已登录的本机执行以下命令，任选一种方式即可。

```powershell
npm trust github league-tools-web --repo Virace/league-tools --file web-publish.yml --env npm --allow-publish --registry=https://registry.npmjs.org
```

新绑定需在 [48 小时内](https://github.blog/changelog/2026-10-02-unvalidated-npm-trusted-publishing-configurations-now-expire/) 通过工作流成功发布一次。只有发布作业有 OIDC 权限，仓库无需配置 `NPM_TOKEN`。

### 每次发布

1. 同步 `web/package.json` 和 `web/package-lock.json` 的版本，按 [Web 构建及验证说明](../web/README.md) 在本地核对。合入 `package` 后确认目标提交和 npm 上的已有版本。
2. 用实际版本和已核对的提交替换下例占位符。工作流检查标签与包版本一致，且提交已合入 `package`。

```sh
git tag -a web-vX.Y.Z <合并提交> -m "league-tools-web X.Y.Z"
git push origin refs/tags/web-vX.Y.Z
```

3. 工作流构建全部预设 Wasm，离线安装并加载打包后的事件入口，再将同一份归档发布到 npm。用 `npm view league-tools-web dist-tags --registry=https://registry.npmjs.org` 核对 `latest`。若发布失败，先确认该版本未上传，再重跑失败作业。

## Python 创建标签和 GitHub Release

将下列占位符替换为正式版本和已核对的合并提交。标签去掉 `v` 后须与项目版本完全一致。

```sh
git tag -a vX.Y.Z <合并提交> -m "vX.Y.Z"
git push origin refs/tags/vX.Y.Z
gh release create vX.Y.Z --verify-tag --target package --title vX.Y.Z --notes-file <发布说明文件>
```

推送标签后，发布 GitHub Release 才会触发自动上传。工作流检查 `release.target_commitish` 为 `package`，校验标签版本，再从同一提交构建全部产物。

## 核对发布结果

- [原生构建](../.github/workflows/native-wheels.yml) 覆盖 Windows x64、Linux x86_64 和 ARM64、macOS Intel 和 Apple Silicon。每个 abi3 wheel 都在目标平台的 CPython 3.10 和 3.15 上隔离安装、加载扩展并运行测试。
- 发布工作流从同一提交生成 sdist 并验证能编译。该步骤仅上传 sdist，5 个原生 wheel 均来自通过测试的平台任务。上传 PyPI 前核对版本和这 6 个文件。PyPI 的 Trusted Publisher 使用仓库 `Virace/league-tools`、工作流 `python-publish.yml` 和环境 `pypi`，无需在仓库保存上传令牌。
- 核对 GitHub Release、标签提交和 PyPI 的文件。从公开索引隔离安装指定版本，检查版本、模块来源和真实调用结果。完成后回到本地 `test`，核对与发布版本的差异。

## 发布失败时

先检查失败步骤和 PyPI 已有文件。若尚未上传，修复运行环境或 Trusted Publisher 配置后可以重新运行失败任务。手动触发 `python-publish.yml` 时传入 `tag_name`，工作流要求该标签指向当前 `package` 分支的最新提交。若已有部分文件，先核对文件名与摘要，避免重复上传。已发布的代码需要修正时，使用新版本号和新标签。
