# audcore-midi-control

[声核（AudCore）](https://github.com/audcore/audcore-document) 本地 API 的 MIDI 控制器桥接程序：把 MIDI CC 物理推子 / 按钮映射到声核通道的音量与静音。
纯 Win32 + GDI 自绘，不依赖任何 GUI 框架。
本项目含 AI 量为 99%，主要功能已测试无异常

## 功能

- 读取声核 `/channels`，按通道绘制推子、dB 数值、静音按钮，推子拖动实时下发 `gain_db`
- MIDI CC 推子 / 按钮 → 音量、静音；支持「学习」绑定，静音可设自锁或点动
  - 目前仅支持 MIDI CC，暂不支持其他类型的 MIDI 输入
- 顶栏直接选择 MIDI 输入 / 输出设备（下拉列表），输出用于按钮 LED 反馈
- 托盘常驻：隐藏即销毁窗口，进程留在托盘，CPU 占用可低至 0.1%
- 界面缩放 100% / 125% / 150% / 200%，侧栏宽度与展开状态可调

## 构建

需要 Windows 10/11 x64、Rust stable、MinGW-w64（`x86_64` 目标）：

```powershell
rustup target add x86_64-pc-windows-gnu
.\build.ps1
```

产物为 `dist\audcore-midi-control.exe`。
若仓库内存在 `toolchain\` 便携工具链则优先使用它，没有就走系统 PATH 里的 `cargo` / `gcc`。

## 运行

从 [Releases](https://github.com/Maho9x/audcore-midi-control/releases/latest) 下载可运行文件，双击即可运行，无需安装。

首次连接需要在声核「设置 → API 连接管理」里允许本程序；授权凭证、配置与日志都写在 exe 同级的
`data\`（`credential.txt` / `settings.json` / `app.log`）。

## 目录

```
src/main.rs        入口、单实例、消息循环
src/app.rs         主窗口生命周期、消息分发、重绘桥接
src/ui.rs          GDI 界面、命中测试与全部交互逻辑
src/paint.rs       双缓冲画布、字体缓存、按钮/复选框
src/state.rs       共享状态、配置持久化、推子 dB 映射
src/api.rs         声核 WebSocket 客户端线程
src/ws.rs          极简 WebSocket 实现
src/midi.rs        winmm 设备枚举、MIDI 线程、LED 反馈
src/tray.rs        托盘图标与右键菜单
src/platform.rs    DPI、单实例、开机自启（HKCU Run）
src/win32.rs       Win32 FFI 声明
tools/             界面验证脚本（截图 + 窗口消息模拟，非产品代码）
```

## 依赖

仅 `serde` / `serde_json`；Win32 全部通过 `extern "system"` 直接调用。

## 许可证

[MIT](LICENSE) © 2026 Maho9x
