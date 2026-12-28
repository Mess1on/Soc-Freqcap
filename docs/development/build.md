# Rust 守护构建与自检

[文档目录](../README.md) · [项目首页](../../README.md)

## 主线边界

R4 从 [运行时清单](../../r4/runtime/Cargo.toml) 构建 ARM64 守护，共 9 个本地 Rust crate，不链接项目 C 源码或旧版守护。控制端单独构建，见[预览 APK 与后端](r4-preview.md)。

旧版 C 守护、C 头文件、迁移桥接、差分台架和历史测试完整保存在 [`legacy/c-reference`](https://github.com/Mess1on/Soc-Freqcap/tree/legacy/c-reference)。需要复核 R3 行为时，在[单独的归档工作树](../archive/legacy-c-reference.md#检出历史版本)运行对应测试；不要把历史 C 文件复制回 main 的生产图。

## Rust 构建

[GitHub Actions](../../.github/workflows/soc-rust.yml) 在 Ubuntu 构建机上运行[模块脚本](../../rust/ci/module.sh)。在仓库根目录用第一条命令检查构建输入；第二条只在 Linux 的 GitHub Actions 环境中使用。

```sh
# 仅检查 9 个 R4 crate、锁文件和固定资源的白名单
python3 -B r4/package/cleanroom.py --check

# CI 中的完整预览构建：Rust 测试、clippy、ARM64 静态链接、QEMU、
# ELF 加载检查、安装模拟和候选包暂存
bash rust/ci/module.sh
```

产物位于 `candidate/`，证据位于 `out/r4/flash/`。预览构建只生成暂存候选，不等于刷机、安装、发布或生产切换。

直接运行运行时单元测试：

```sh
cargo test --manifest-path r4/runtime/Cargo.toml --locked --features preview
cargo clippy --manifest-path r4/runtime/Cargo.toml --locked --features preview --all-targets -- -D warnings
```

## 发布前验收

完整要求见[迁移验收清单](../../r4/whole-app-gate.md)。预览工作流通过不等于下列项目全部通过，须分别记录：

1. Rust 编译和 clippy 通过；
2. ARM64 ELF、16 KiB 对齐、静态加载和 QEMU 命令通过；
3. 配置迁移、安装、停止、重启、崩溃恢复和卸载恢复通过；
4. 在受控签名主机保留原签名、包名和版本约束后再封包；
5. 真机 A/B 验证 CPU/GPU 下压、系统 Min/WALT 所有权、游戏交权和恢复。

仓库当前的 [module.prop](../../module.prop) 与 R4 Preview 4 / 2601223 一致；构建和候选包仍须以[打包阶段](../../r4/package/preview.py)的校验结果为准。
