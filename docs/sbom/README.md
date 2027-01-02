# SBOM 与依赖风险说明

## 生成

- `docs/sbom/sbom.cdx.json` — CycloneDX 1.5，由 `node scripts/gen-sbom.mjs` 从 `Cargo.lock` 生成（949 个组件：945 个 crates.io registry + 2 个 git 依赖 + 2 个 workspace 本地 crate）。
- 校验：`node scripts/gen-sbom.mjs --check`（CI 的 `verify` job 已接入）。
- 重新生成：`node scripts/gen-sbom.mjs`（依赖变化后随提交更新）。

## git 依赖（单一来源风险）

| 依赖 | 来源 | 锁定 |
| --- | --- | --- |
| `my-gpui-kit`（features `syntax`/`speech`/`test-support`） | `https://gitee.com/argustang/my-gpui-kit` tag `v0.14.0` | `Cargo.lock` commit `95463c4e13c846cf26d84636702002e151875336` |
| `my-gpui-shell` | 同上 | 同上 |

风险：Gitee 仓库是唯一来源；仓库不可用时无法拉取该依赖（本机有 `~/.cargo/git` 缓存时可离线构建）。

### 第二来源方案（待执行，需人工建仓库）

1. 把 `my-gpui-kit` 镜像到 GitHub（`argustang/my-gpui-kit`，同一 tag/commit）；
2. 在本机 `.cargo/config.toml`（不入库）加入以下片段即可切到镜像：

```toml
[source."git+https://gitee.com/argustang/my-gpui-kit?tag=v0.14.0"]
git = "https://github.com/argustang/my-gpui-kit"
tag = "v0.14.0"
replace-with = "mirror"
```

> 注：cargo 的 `replace-with` 需要同名 source 定义；若不改 `Cargo.toml` 的 git 地址，也可直接把 `Cargo.toml` 的 git URL 换成镜像并提交 `Cargo.lock` 更新。两种方式都未在本轮执行（GitHub 仓库尚未创建）。

## 离线构建验证

`node scripts/verify-offline-build.mjs`：

1. `cargo fetch --locked`（有缓存时不出网）；
2. `cargo check --workspace --locked --offline`。

CI 的 `verify` job 在 `windows-latest` 上执行同一步骤（缓存 `~/.cargo/registry`、`~/.cargo/git`、`target`）。

## 其他供应链说明

- Node 脚本无第三方依赖（`package.json` 无 `dependencies`，脚本只用 Node 内置模块）。
- 发布工具链依赖本机 NSIS（`makensis` 或 Tauri 缓存的 NSIS）与 Rust 工具链（`rust-toolchain.toml` 固定 `1.101.0-x86_64-pc-windows-msvc`）。
- 发布产物附带 `SHA256SUMS` 与 `SHA256SUMS.sig`（见 `docs/adr/ADR-0004-update-signing.md`）。
