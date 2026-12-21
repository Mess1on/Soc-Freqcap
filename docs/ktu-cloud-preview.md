# Soc 智能限频 · R4 预览与 AI 调节

- R4 使用原生 Android App。智能目标和性能画像走 Kin 策略接口；可调参数以模块能力和当前模式为准。先核对建议，确认后才写入。
- 旧版 WebUI 的 **功能 → AI 调节** 默认调节整机，单应用从应用详情进入，使用 `scripts/ai_workload.sh` 核验前台负载。**智能监控** 显示守护状态；FAS 的呈现帧观察独立于 AI 调节。详见[提示词说明](ai-prompt-presets.md)和[设备/模式说明](ai-device-context.md)。
- 旧版 WebUI 的 **我的 → AI 调节额度** 按随机安装标识免登录查询。独立后端保留旧客户端的账号接口，无需在新版客户端登录。

## 构建

在构建主机上按 [Android 构建说明](https://github.com/Mess1on/Soc-Freqcap-APP#构建) 准备 SDK 和 JDK。示例 HTTPS 地址需替换为自己的 SOC 后端；**不要把模型密钥写进 Android 工程、Gradle 配置或 APK**。

```sh
(cd /path/to/Soc-Freqcap-APP && sh gradlew --no-daemon -PsocPreview=true \
  -PsocApiBase=https://soc.example.org/socfreq/v1 :app:exportApk)
```

上述命令只导出预览 APK，不构建或安装模块。预览包使用 `.prism` 后缀，覆盖升级需包名和签名均一致。R4 模块预览由 [CI](../.github/workflows/soc-rust.yml) 调用 [R4 打包流程](../r4/package/preview.sh) 生成候选归档；未经签名和完整性校验的中间产物不能直接刷入。

## 主机验证

在仓库根目录运行。独立后端测试需要 Python 3.11+，Shell 测试需要 `rg`，旧版 WebUI 测试使用 Node.js；云端界面用例另需 jsdom 26.x。

```sh
python3 -B -m unittest discover -s server -v
sh legacy/c-reference/src/test_ai_context.sh
sh legacy/c-reference/src/test_ai_apply.sh
node legacy/c-reference/src/test_ui_parity.js
NODE_PATH=/path/to/node_modules node legacy/c-reference/src/test_cloud_ui.js
```

涉及模型、认证、幂等和账本的服务端约定见[后端说明](../server/README.md)。主机测试不代表已在真机上验收。

## 历史来源

早期预览基于 [Soc-Freqcap `f5452f6`](https://github.com/Mess1on/Soc-Freqcap/commit/f5452f6394db9fc2d33a586b2f999c457429b372)。当时引入的 [KTU `b1f4162`](https://github.com/kktwo2923-creator/powerd-freqcap/tree/b1f4162ac4fa025d04d7dafa942ffbd3acde8018/ktu) 代码仍适用原 `GPL-3.0-or-later` 许可，不是 R4 的构建依赖。
