# C 参考分支

[文档目录](../README.md) · [项目首页](../../README.md)

为让 main 保持 Rust 生产主线，旧版 C 实现没有删除，而是原样保存在：

- 分支：[`legacy/c-reference`](https://github.com/Mess1on/Soc-Freqcap/tree/legacy/c-reference)
- [固定快照 `db9ce222`](https://github.com/Mess1on/Soc-Freqcap/tree/db9ce222e002cc5dac9982fd9e8bb4dcf6eded64)：用于复现下列旧测试。
- 内容：`src/` C 守护与测试、Rust/C 迁移桥接、C 对照台架和历史构建脚本

该分支用于行为回放、历史审计和迁移复核；main 的 R4 生产构建不编译或链接其中的文件。

## 检出历史版本

在模块仓库根目录执行一次。命令在相邻目录创建独立工作树，不切换当前分支。已创建过时，直接进入该工作树即可。

```sh
git fetch origin refs/heads/legacy/c-reference
git worktree add --detach ../Soc-Freqcap-c-reference db9ce222e002cc5dac9982fd9e8bb4dcf6eded64
cd ../Soc-Freqcap-c-reference
```

`legacy/c-reference` 是分支名，不是 `main` 下的目录。历史 [AI 协议测试](ai-device-context.md#主机验证)、[视觉验收](../reference/design-language.md#四验收)和[深睡测试](../guide/deep-sleep.md#配置状态与排查)中的 `src/` 路径都相对这份工作树。完成后可用 `cd -` 回到原目录。

## 历史验证记录

以下两份日志随线程改动一起[从主线撤回](https://github.com/Mess1on/Soc-Freqcap/commit/f4c2f2abf425e1440f4984fa836bb5884a0e9bfc)。链接指向撤回前的快照 `5b37cfa3`，只供历史核对，不能作为 R4 发布验收依据。

- [版本输出](https://github.com/Mess1on/Soc-Freqcap/blob/5b37cfa3e3046180db891242e55caf8bcbe7f435/docs/verification/release-version.log)：`socfreqd 2.6 R3 Down Only`。
- [线程专项](https://github.com/Mess1on/Soc-Freqcap/blob/5b37cfa3e3046180db891242e55caf8bcbe7f435/docs/verification/threads-guest.log)：在 AArch64 虚拟机中执行 `/test_real threads`，175 项通过、0 项失败。
