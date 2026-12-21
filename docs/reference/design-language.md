# 视觉语言：G2 连续圆角与层次

[文档目录](../README.md) · [项目首页](../../README.md)

> 本文记录 WebUI 与早期 Android 界面的共用规范。当前原生控制端的两套渲染器见[控制端仓库](https://github.com/Mess1on/Soc-Freqcap-APP#原生界面)。

本项目的界面按 Apple HIG 的三条原则收敛：**连续曲率、内容与功能分层、系统字体层级**。
目标不是复刻 iOS，而是让模块 WebUI 与 Android 控制端看起来是同一套材质。

## 一、G2 连续圆角

圆角不是“半径多大的圆弧”，而是曲率如何接入直边：

| 级别 | 条件 | 视觉结果 |
|---|---|---|
| G0 | 位置连续 | 折角 |
| G1 | 单位切向连续 | 圆弧圆角，接点曲率从 0 跳到 1/R |
| G2 | 曲率矢量连续 | 曲率从 0 平滑升起再回落，接点无突变 |
| G3 | 曲率对弧长导数连续 | 曲率变化率也连续，工业设计中的高阶过渡 |

实现用超椭圆：

```
|x/a|^n + |y/b|^n = 1
x = a·sgn(cos t)·|cos t|^(2/n)
y = b·sgn(sin t)·|sin t|^(2/n)
```

`n=4` 时，45° 处曲率半径约为边长的 19.8%；Apple 图标常引用的 22.37% 对应 `n≈3.6`。
本项目取 `n=4`，在卡片、弹层这类大表面上与系统控件的观感更接近。

### WebUI

- 支持 `corner-shape: squircle` 的 Chromium 直接启用（计算值为 `superellipse(2)`）。
- 不支持的 WebView 自动退回 `border-radius`，仍是 G1，不影响布局。
- 只作用于**容器表面**：卡片、瓦片、搜索框、弹层、底栏、Toast。
- 不对按钮、分段控件、列表行逐条启用：小尺寸下 G2 与 G1 肉眼无差别，
  但大量元素同时启用会让滚动重绘变慢；列表行保持 G1 是有意的性能取舍。

### Android 控制端

`SquircleShape`（Compose `Shape`）用同样的超椭圆采样生成 `Outline.Generic`，
用于玻璃面板、顶栏底角、底部导航、导航选中块与按钮。参数 `n=4`，采样 20 段/角，
在 1x–3x 屏幕上足够平滑，避免引入外部依赖。

## 二、材质分层

按 HIG 的 Liquid Glass 用法：

- **功能层**（顶栏、底栏、弹层、Toast）：玻璃、模糊、细描边、轻微高光。
- **内容层**（卡片、列表、设置分组）：半透明标准材质，弱化 `backdrop-filter`，
  保证长文本和表格数字的对比度。
- 不再给每个列表项加玻璃，避免“整页都在发光”的廉价感。

## 三、字体与控件

- 字体栈以 `-apple-system` / `SF Pro` 优先，Android 上回退 `MiSans` / `Noto Sans CJK`。
- 大标题 `-0.02em` 字距、正文 15px、辅助 13px、说明 12px；数字使用等宽数字。
- 分段控件改为“灰槽 + 白色浮块”；开关 51×31；状态按钮改胶囊。
- 触控目标不小于 44px；禁用态降低不透明度并保留可读标签。

## 四、验收

在[归档工作树](../archive/legacy-c-reference.md#检出历史版本)根目录运行。最后一项只适用于内置 WebUI 资源的历史 APK，不用于 R4 原生应用。

```sh
node src/test_ui_parity.js
python3 src/test_parity_api.py
python3 src/test_apk_parity.py "${LEGACY_APK:?请指定旧版 WebUI APK 的路径}"
```

浏览器检查项：

1. 首页、应用页、我的页在浅色/深色下无文字裁切；
2. 弹层贴底，顶部圆角连续；
3. 列表滚动时无持续掉帧（`corner-shape` 不施加于长列表行）；
4. 不支持 `corner-shape` 的内核退回圆弧后布局不塌。

## 五、Apple Native Experience 对照

`ui-ux-pro-max` 的 `apple-native-experience` 条目要求 4.5:1 文字对比、44px 触控目标、
可见焦点、语义控件与 reduced-motion/transparency 回退。落地值：

| 项 | 值 |
|---|---|
| 浅色强调色 | `#0066CC`（白字 5.57:1；`#007AFF` 只有 4.02:1，不用于小字号按钮） |
| 深色强调色 | `#0A84FF`（深色底上的白字按钮改用深色前景） |
| 三级文字 | 浅色 `rgba(0,0,0,.58)`、深色 `rgba(255,255,255,.46)` |
| 状态按钮 / 图标按钮 | 44px；底部导航 52px；开关带 43px 命中区 |
| 高对比模式 | `prefers-contrast:more` 加深分隔线与次级文字 |

顶部与底部功能区保留玻璃；内容卡片用标准材质。Apple 的 Liquid Glass 不是硬性要求，
不支持 `backdrop-filter` 或 `corner-shape` 时页面仍保持可读与可用。

## 六、Dynamic Island 胶囊

胶囊（`border-radius: 999px`）的端部是半径 `R=H/2` 的半圆，内容不能只按几何中心留白：

```
textHalf = fontSize * 0.52
endInset = R - sqrt(R² - textHalf²)
padding  = R + endInset + max(2, H * 0.06)
```

- `R + endInset` 是文字行高不进入端部圆弧的物理内边距。
- `max(2, H*0.06)` 是大圆角下额外补的视觉余量，抵消端部留白收缩。
- 图标尺寸 `clamp(12, round(H*0.46), 22)`；SVG 用 `getBBox()` 的视觉中心相对 `viewBox` 中心求 `dx/dy`，只平移图标盒，不移动文字。
- 文字与图标作为一组居中；标签类胶囊按 22px、版本标签按 20px 单独计算。
- `fitCapsules()` 在渲染、状态切换、弹层打开和窗口尺寸变化后重新计算，写入 CSS 变量，不改变 DOM 结构。

实现位置：`webroot/index.html` 的 `.capsule` / `.cap-ico` 与 `fitCapsules()`。
