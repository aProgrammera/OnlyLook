# OnlyLook

本地桌面阅读器，用来看代码、看 Git 历史、只读看数据库。

可以自由使用、修改、分发和商用。协议是 [MIT](LICENSE)，保留许可声明即可。

## 运行

需要 Node.js、Rust，以及系统里的 WebView（macOS 自带，Windows 使用 WebView2）。看历史需要本机 Git，看数据库需要本机 Python 和 `pymysql` 或 `oracledb`。

```bash
npm install
npm run tauri:dev
```

打包：

```bash
npm run tauri:build
```
