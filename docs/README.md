# Soc 智能限频 · 文档目录

[项目首页](../README.md) · [安装与升级](../README.md#安装与升级) · [Android 控制端](https://github.com/Mess1on/Soc-Freqcap-APP) · [更新日志](../CHANGELOG.md)

**先确认版本。** [模块描述](../module.prop)标记的是 R3，开发文档中的 R4 是预览版。使用时以设备上 `socfreqd version` 的输出为准。旧版 WebUI 入口和实验参数不一定适用于原生 App。

## 使用指南

| 想做什么 | 从这里开始 |
| --- | --- |
| 确认限频是否生效 | [读懂目标上限与实际上限](../README.md#如何判断限频是否生效) · [只读诊断](guide/cli.md#只读诊断) |
| 查机型预设、对比功耗 | [日用限频与校准](guide/daily-profiles.md) · [预设表](guide/daily-profiles.md#预设表) · [建议验收](guide/daily-profiles.md#建议验收) |
| 排查熄屏耗电、闹钟和唤醒 | [深度睡眠](guide/deep-sleep.md) · [闹钟与提醒](guide/deep-sleep.md#闹钟与提醒) |
| 暂停或恢复守护 | [命令行与音量键](guide/cli.md) · [音量键菜单](guide/cli.md#音量键菜单) |
| 解决安装失败、重启或卸载问题 | [排查与恢复](guide/troubleshooting.md) |

## 配置与原理

- [配置项速查](reference/configuration.md)：[芯片预设](reference/configuration.md#按芯片套的预设)、[前台检测](reference/configuration.md#前台检测)、[线程高级调节](reference/configuration.md#线程高级调节默认收起)。
- [芯片适配](reference/adaptation.md)：自动探测不到 CPU 簇或 GPU 节点时，如何导出适配信息。
- [FAS 帧率策略](reference/fas.md) · [内核调优参数](reference/kernel-tune.md)：对照旧版本的控制条件。R4 的 FAS 只观察帧率，不主动降频。
- [限频设计与行为](reference/design.md) · [界面设计规范](reference/design-language.md)：了解早期设计取舍与界面约定。

## 开发与验证

- [Rust 守护构建与自检](development/build.md)：模块构建、ARM64 检查和发布前验收。
- [预览 APK 与 AI 后端](development/r4-preview.md)：独立控制端、服务地址和主机测试。

## 历史归档

- [C 参考分支与历史验证记录](archive/legacy-c-reference.md)：检出固定版本，复现旧测试。
- 旧版 WebUI：[设备上下文](archive/ai-device-context.md) · [AI 提示词预设](archive/ai-prompt-presets.md)。
