# Soc 智能限频 · KTU / 账号 / AI 预览源码

此预览分支基于上游 [`f5452f6`](https://github.com/Mess1on/Soc-Freqcap/commit/f5452f6394db9fc2d33a586b2f999c457429b372)（Beta9），不替换正式 V2.5 分支，也不直接发布 APK、模块或 OTA。

- 帧提交采样移植自 [KTU `b1f4162`](https://github.com/kktwo2923-creator/powerd-freqcap/tree/b1f4162ac4fa025d04d7dafa942ffbd3acde8018/ktu)。**功能 → 智能监控 → 帧提交采样**按需运行，优先 eBPF，可降级到 tracefs。读数是 `queueBuffer` 提交速率，不是屏幕显示 FPS。
- **我的 → 账号**提供注册、登录、退出和额度查询。Android 仅通过原生 HTTPS 联系构建时配置的后端，用 Android Keystore 保护会话。无后端地址时不能使用云端功能。
- **功能 → AI 调节**显示当前配置，支持内置和自定义提示词。默认整机；逐应用入口在应用详情。参考[提示词说明](ai-prompt-presets.md)和[设备/模式说明](ai-device-context.md)。

## 构建

建议在 ARM64 Alpine 构建原生端（GCC、make、zlib-dev、Python 3），Android 按 `app/README.md` 准备 SDK 和 JDK。示例 HTTPS 地址需替换为自己的 SOC 后端；**不要把模型密钥写进 Android 工程、Gradle 配置或 APK**。

```sh
BUILD=$(mktemp -d)
sh tools/build_ai_app_caps.sh "$BUILD"
make -C native/ktufps OUT="$BUILD" test
python3 tools/package_ktu_preview.py \
  --probe "$BUILD/ktufps" --daemon "$BUILD/socfreqd" --out "$BUILD/Soc-Freqcap-AI-preview.zip"
(cd app && ./gradlew -PsocPreview=true \
  -PsocApiBase=https://soc.example.org/socfreq/v1 :app:assembleRelease)
```

仓库自带的上游 `socfreqd` 是对照，不是重新编译后的预览守护。打包脚本验证 `ai-context-version=2`、ARM64 静态 16 KiB 对齐和探针，不内置 APK 或 OTA 配置。模块仍为 `soc_freqcap`，替换而不是并装。预览 APK 包名 `com.mess1on.socfreqcap.ktwo.preview`，可与官方 App 共存；覆盖既有预览 App 需相同签名。预览无障碍组件禁用；授予 Root 后可以操作已装模块。

## 验证命令

```sh
python3 -B -m unittest discover -s server -v
sh src/test_ai_context.sh
sh src/test_ai_apply.sh
NODE_PATH=/path/to/node_modules node src/test_cloud_ui.js  # jsdom 26.x
```

涉及模型、认证、幂等和账本的服务端约定见[后端说明](../server/README.md)。宿主夹具验证不代表已刷入真机或验收实际游戏帧率。
