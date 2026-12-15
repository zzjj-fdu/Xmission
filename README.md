# Xmission 原版

Xmission 是一款桌面日程和待办应用。可以导入课表、查看日历、开专注计时，也可以把今天的任务放到桌面悬浮窗。四套画风各有自己的风景和桌面伙伴小狸。任务和备注保存在本机。

当前源码版本为 **0.69.11**。免费安装包及各平台版本见 [Xmission 官网](https://121.199.120.13/xmission/#download)。

- 可配置兼容 OpenAI API 的模型来整理任务和识别课表。配置由使用者自行提供。
- 可接入本地 OpenClaw。复旦 eLearning 支持从校园入口连接，上海交大与香港科大可从本校 Canvas 导入日历文件。使用者核对课程、作业和文件后确认提交。
- 本版修复了复旦 Canvas 使用校内附件存储时的上传问题。

## 开发

开发需要 Node.js、npm、Rust stable 及 [Tauri 2 的平台依赖](https://v2.tauri.app/start/prerequisites/)。Windows 需要 WebView2 Runtime。

```sh
npm ci
npm run check
npm run build
npm run tauri dev
```

原版发行打包还需由权利人授权提供启动影片 `public/onboarding/intro-cg.mp4`。官网提供已生成的安装包。

## 许可

源码采用 [PolyForm Noncommercial License 1.0.0](LICENSE)。第三方字体及其他素材适用各自的许可，字体许可见 `public/fonts/LICENSES/`。
