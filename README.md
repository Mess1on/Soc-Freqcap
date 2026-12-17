# Soc智能限频 · FAS 帧感调频

这是 [V2.6 Beta4](https://github.com/Mess1on/Soc-Freqcap/tree/1fc2716eab760121cf2246c8144dfe5f59f70aca) 的 **FAS 专项源码分支**。只包含 FAS 实现、配置、接入片段和测试，不是可直接刷入的模块。要安装完整版本，请前往 [Releases](https://github.com/Mess1on/Soc-Freqcap/releases)。

FAS 默认关闭。它根据游戏实际呈现的帧间隔识别帧档，结合线程驻留选择一个 CPU 调频域，条件满足时仅尝试下调相邻一档上限。仅观察模式不提交频率请求。详见[使用说明与判断条件](docs/fas.md)和[默认配置](fas.conf)。

## 源码导航

| 文件 | 内容 |
| --- | --- |
| [fas_plan.h](src/fas_plan.h) | 帧间隔、帧档识别、均帧与 1% Low、短窗修正及相邻频点选择 |
| [fas_window.h](src/fas_window.h) | 前台窗口身份、可见性与呈现图层匹配 |
| [fas_probe.h](src/fas_probe.h) | Android 数据采集、温压检查、线程驻留差分和主域投票 |
| [fas_runtime.h](src/fas_runtime.h) | 会话、观察、试降、撤回、退避及状态上报 |
| [integration](integration/) | 守护配置、游戏循环、Shell 接口、独立 App 页面逻辑与样式摘录 |

## 独立运行算法测试

在有 C11 编译器和 POSIX 接口的环境中，从分支根目录执行：

```sh
cc -std=c11 -O2 -Wall src/replay.c -o fas-replay
./fas-replay
```

测试使用合成帧序列和窗口文本，不需要 root、游戏或真实调频节点。`FAS_REPLAY_ONLY` 只用于测试入口，四份生产头文件与 Beta4 原件一致。通过测试不代表实机帧率或节电效果。

## 接入完整工程

`integration/` 下的是宿主代码片段，不能单独启动守护或替换完整文件。以下链接固定到提取时的提交：

- [守护](https://github.com/Mess1on/Soc-Freqcap/blob/1fc2716eab760121cf2246c8144dfe5f59f70aca/src/socfreqd.c#L8920) 在游戏交权后调用 `fas_begin`、`fas_poll`，在失焦、配置变化、熄屏及退出时撤回。依赖宿主的前台核验、拓扑、线程身份、调度互斥和[统一频率账本](https://github.com/Mess1on/Soc-Freqcap/blob/1fc2716eab760121cf2246c8144dfe5f59f70aca/src/cap_journal.h)。不要绕过这些检查直接写频率。
- [Shell 接口](https://github.com/Mess1on/Soc-Freqcap/blob/1fc2716eab760121cf2246c8144dfe5f59f70aca/api.sh#L268) 复用配置校验、写锁、命令分发和回读。`fas_games` 读取参与列表，`fas_game` 更新单个游戏的排除状态。
- [独立 App 页面](https://github.com/Mess1on/Soc-Freqcap/blob/1fc2716eab760121cf2246c8144dfe5f59f70aca/webroot/index.html#L2396) 依赖宿主的原生桥、共享配置队列、路由和通用样式。
- 完整集成测试依赖 Beta4 的 [SF_TEST 夹具](https://github.com/Mess1on/Soc-Freqcap/blob/1fc2716eab760121cf2246c8144dfe5f59f70aca/src/test_real.c)、`api.sh` 和 [UI 测试环境](https://github.com/Mess1on/Soc-Freqcap/blob/1fc2716eab760121cf2246c8144dfe5f59f70aca/src/test_ui_parity.js)。本分支未复制其他功能的实现。

## 许可与参考

Copyright (C) 2026 梦笙Mess1on & Ktwo。按 [PolyForm Noncommercial 1.0.0](LICENSE) 授权，仅限非商业用途。相对主项目，本分支提取了 FAS 专属部分，并增加独立测试入口。

设计参考：[Smart-FAS](https://github.com/kktwo2923-creator/Smart-FAS/tree/6821eebdd6b2d045f42f71419245b9a68da3397d)（GPL-3.0）。本分支不包含上游守护或控制页面。参见[原项目许可与来源说明](https://github.com/Mess1on/Soc-Freqcap/blob/1fc2716eab760121cf2246c8144dfe5f59f70aca/NOTICE.md)。
