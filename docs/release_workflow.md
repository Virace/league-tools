# 从 test 到 package 发布 league-tools

日常开发和回归使用 `test`。默认分支 `package` 通过 PR 接收待发布的变更。发布 GitHub Release 后，[发布工作流](../.github/workflows/python-publish.yml) 会构建并上传到 PyPI。

## 发布前验证

在 `test` 核对版本和变更范围，确认 `pyproject.toml` 与 `uv.lock` 一致。检查 GitHub 标签和 PyPI，避免重复发布已有版本。

```sh
git status --short --branch
git diff --cached --name-only
git fetch origin package test --tags
uv lock --check
uv run pytest -q
uv build
```

含原生加速变更时，按[开发测试说明](development_testing.md#构建与验证原生加速包)安装并检查原生 wheel 和通用 wheel。默认配置下运行测试，另用独立进程验证强制后端。真实样本只在具备对应文件的环境中验证。

## 通过 PR 合并到 package

1. 对照 `origin/package` 检查待发布的文件和提交。此前若采用压缩合并，两个分支可能内容相同而提交历史不同。用 `git diff origin/package test` 检查实际差异。
2. 从最新 `origin/package` 创建发布分支，例如 `build/league-tools-X.Y.Z`。按顺序挑选本轮提交，保留发布分支上已有的维护更新。检查 `git diff --stat origin/package...HEAD`，确认没有重复引入历史版本或遗漏本轮文件。
3. 推送发布分支并向 `package` 创建 PR。核对变更文件、评论和 [Package CI](../.github/workflows/package-ci.yml)。检查包括两个 Python 版本的通用构建和五个平台的原生 wheel。解决冲突或失败后，重新检查最新提交。
4. 获准后压缩合并，记录合并提交。重新获取 `origin/package`，核对合并结果、版本号和提交内容。若合并期间分支前进，先确定实际待发布的提交，避免误标其他变更。

## 创建标签和 GitHub Release

将下列占位符替换为正式版本和已核对的合并提交。标签去掉 `v` 后须与项目版本完全一致。

```sh
git tag -a vX.Y.Z <合并提交> -m "vX.Y.Z"
git push origin refs/tags/vX.Y.Z
gh release create vX.Y.Z --verify-tag --target package --title vX.Y.Z --notes-file <发布说明文件>
```

推送标签后，发布 GitHub Release 才会触发自动上传。工作流检查 `release.target_commitish` 为 `package`，校验标签版本，再从同一提交构建全部产物。

## 核对发布结果

- [原生构建](../.github/workflows/native-wheels.yml) 覆盖 Windows x64、Linux x86_64 和 ARM64、macOS Intel 和 Apple Silicon。每个 abi3 wheel 都在目标平台的 CPython 3.10 和 3.15 上隔离安装、加载扩展并运行测试。
- 所有构建成功后，工作流核对 5 个原生 wheel、1 个通用 wheel 和 1 个 sdist。PyPI 的 Trusted Publisher 使用仓库 `Virace/league-tools`、工作流 `python-publish.yml` 和环境 `pypi`，无需在仓库保存上传令牌。
- 核对 GitHub Release、标签提交和 PyPI 的 7 个文件。从公开索引隔离安装指定版本，检查版本、模块来源和真实调用结果。完成后回到本地 `test`，核对与发布版本的差异。

## 发布失败时

先检查失败步骤和 PyPI 已有文件。若尚未上传，修复运行环境或 Trusted Publisher 配置后可以重新运行失败任务。手动触发 `python-publish.yml` 时传入 `tag_name`，工作流要求该标签指向当前 `package` 分支的最新提交。若已有部分文件，先核对文件名与摘要，避免重复上传。已发布的代码需要修正时，使用新版本号和新标签。
