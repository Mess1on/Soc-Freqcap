# 开发与自检

（返回 [README](../README.md)）

## 主线边界

`main` 的生产守护是 R4 Rust 实现，由 `r4/runtime/Cargo.toml` 及其 9 个本地 crate 构建 ARM64 独立 ELF。主线不包含项目 C 源码，也不把 C 或预编译守护链接进候选包。

旧版 C 守护、C 头文件、迁移桥接、差分台架和历史测试完整保存在 [`legacy/c-reference`](https://github.com/Mess1on/Soc-Freqcap/tree/legacy/c-reference)。需要复核 R3 行为时，在该分支运行对应台架；不要把历史 C 文件复制回 main 的生产图。

## Rust 构建

GitHub Actions 在 Ubuntu 构建机上执行，移动端不承担编译任务：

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

必须分别记录：

1. Rust 编译和 clippy 通过；
2. ARM64 ELF、16 KiB 对齐、静态加载和 QEMU 命令通过；
3. 配置迁移、安装、停止、重启、崩溃恢复和卸载恢复通过；
4. 在受控签名主机保留原签名、包名和版本约束后再封包；
5. 真机 A/B 验证 CPU/GPU 下压、系统 Min/WALT 所有权、游戏交权和恢复。

`module.prop` 是描述文件。未经单独确认不得修改；本次 C/Rust 分支整理不修改它。
