# ADR-0004 · 更新包验签

> 状态：已采纳（已实现）
> 相关：`omp-core/src/app_update.rs`、`omp-core/update_pubkey.txt`、`scripts/publish-gitee-release.mjs`

## 背景

应用内自动更新需要防止下载的安装包或校验清单被篡改。早期版本只校验 `SHA256SUMS` 的摘要，没有对清单本身做签名验证。

## 决策

1. **签名对象**：`SHA256SUMS` 原文（UTF-8 字节）的 ed25519 签名，独立文件 `SHA256SUMS.sig`（base64）。
2. **客户端**：`omp-core/src/app_update.rs`
   - `verify_manifest_signature(manifest, signature_b64)`（用内置公钥 `UPDATE_PUBLIC_KEY_B64`，来源 `omp-core/update_pubkey.txt`）；
   - `verify_signature_with_key` 校验公钥 32 字节、签名 64 字节、ed25519 验证；
   - `verified_manifest_hash` 先验签再取资产摘要：签名无效时清单本身不可信，不拿它比对哈希；
   - 签名失败 → 拒绝更新，错误文案「更新清单签名无效（签名不匹配或清单被篡改）」。
3. **发布端**：`scripts/publish-gitee-release.mjs` 生成 `SHA256SUMS.sig`；
   私钥来源 `$OMP_UPDATE_SIGNING_KEY` > `$OMP_UPDATE_SIGNING_KEY_FILE` > `~/.omp-update-key.pem`；
   无私钥时不生成 `.sig` 并打印警告「客户端会拒绝自动更新（手动下载安装包不受影响）」。
4. 测试包与正式包使用同一套验签逻辑。

## 后果

- 没有 `SHA256SUMS.sig` 的发布不会被客户端自动安装。
- 篡改清单或安装包时，验签或摘要校验失败。

## 现状与剩余缺口

- 验签已实现（`docs/28` P0-3 中「缺少 ed25519 验签」的描述已过时，已在该文档加校准说明）。
- 剩余：公钥轮换流程未文档化；升级失败自动回滚的端到端测试尚未落地（`docs/28` P0-3 剩余项）。
