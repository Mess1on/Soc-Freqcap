# C 参考分支

为让 main 保持 Rust 生产主线，旧版 C 实现没有删除，而是原样保存在：

- 分支：[`legacy/c-reference`](https://github.com/Mess1on/Soc-Freqcap/tree/legacy/c-reference)
- 基线：`db9ce222e002cc5dac9982fd9e8bb4dcf6eded64`
- 内容：`src/` C 守护与测试、Rust/C 迁移桥接、C 对照台架和历史构建脚本

该分支用于行为回放、历史审计和迁移复核；main 的 R4 生产构建不编译或链接其中的文件。
