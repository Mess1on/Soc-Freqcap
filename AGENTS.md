# Android 控制端

When writing UI with the COUI library (io.github.suqi8.coui.kmp), follow `.claude/skills/coui-app/SKILL.md` and the files in its `references/` folder.

- 采用 COUI 2.3.0 真实 Compose 组件。更新库时同步更新技能。不要以自绘控件冒充 COUI。
- 保留液态玻璃模式。两种外观共享同一份业务状态、校验与写入回调，配置入口遵循 `docs/UI-CORE-ALIGNMENT.md`。
- 此工程的构建根为 `app/`；使用 Gradle，勿将单个 DEX 重新套入旧 APK。
