# 预览 APK 与 AI 后端

[文档目录](../README.md) · [项目首页](../../README.md)

- R4 使用原生 Android App。智能目标和性能画像走 Kin 策略接口；可调参数以模块能力和当前模式为准。先核对建议，确认后才写入。
- 模块端的编译和检查见 [Rust 守护构建与自检](build.md)。旧 WebUI 的[提示词](../archive/ai-prompt-presets.md)与[设备上下文](../archive/ai-device-context.md)另行归档。

## 构建预览 APK

在构建主机上按 [Android 构建说明](https://github.com/Mess1on/Soc-Freqcap-APP#构建) 准备 SDK 和 JDK。示例 HTTPS 地址需替换为自己的 SOC 后端；**不要把模型密钥写进 Android 工程、Gradle 配置或 APK**。

```sh
# 在 Soc-Freqcap-APP 仓库根目录执行
sh gradlew --no-daemon -PsocPreview=true \
  -PsocApiBase=https://soc.example.org/socfreq/v1 :app:exportApk
```

上述命令只导出预览 APK，不构建或安装模块。预览包使用 `.prism` 后缀，覆盖升级需包名和签名均一致。R4 模块预览由 [CI](../../.github/workflows/soc-rust.yml) 调用 [R4 打包流程](../../r4/package/preview.sh) 生成候选归档；未经签名和完整性校验的中间产物不能直接刷入。

## 主机验证

在模块仓库根目录运行后端测试（Python 3.11+）：

```sh
python3 -B -m unittest discover -s server -v
```

旧版 WebUI 的模拟测试见[归档测试步骤](../archive/ai-device-context.md#主机验证)。

涉及模型、认证、幂等和账本的服务端约定见[后端说明](../../server/README.md)。主机测试不代表已在真机上验收。

## 历史来源

早期预览基于 [Soc-Freqcap `f5452f6`](https://github.com/Mess1on/Soc-Freqcap/commit/f5452f6394db9fc2d33a586b2f999c457429b372)。当时引入的 [KTU `b1f4162`](https://github.com/kktwo2923-creator/powerd-freqcap/tree/b1f4162ac4fa025d04d7dafa942ffbd3acde8018/ktu) 代码仍适用原 `GPL-3.0-or-later` 许可，不是 R4 的构建依赖。
