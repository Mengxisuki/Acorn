# 经验与易踩的坑

## 2026-12-09 17:31:41 +00:00 — 本机 pnpm 版本自动切换会卡住

- 现象：在 Acorn 目录运行 `pnpm install`、甚至 `pnpm --version` 长时间无输出，CPU 为 0。
- 根因：`package.json` 锁定 `pnpm@10.12.3`，本机全局 pnpm 是 12.x，会先在后台下载并切换到锁定版本，这一步卡住。
- 规避：`npm_config_manage_package_manager_versions=false npx -y pnpm@10.12.3 <命令>`。

## 2026-12-09 17:31:41 +00:00 — 命令行下载需显式走本机代理

- 现象：rustup 下载约 8 KB/s，首次安装还因无法写 `~/.tcshrc` 失败。
- 规避：用 `--no-modify-path` 安装；下载类命令加 `HTTPS_PROXY=http://127.0.0.1:10808`（系统代理），CLI 不会自动读取 macOS 系统代理。

## 2026-12-09 17:31:41 +00:00 — 系统代理会让回环连接类测试失败

- 现象：`cargo test` 全量运行时 `proxy::error::tests::describe_reqwest_error_keeps_cause_and_drops_url` 与 4 个 `services::coding_plan::tests::*transient*` 失败，收到的是 `HTTP 503` 且响应头带 `proxy-connection: close`。
- 根因：`reqwest::Client::new()` 跟随 macOS 系统代理，本应“连接被拒绝”的 127.0.0.1 请求被代理接走并返回 503。与业务改动无关，单独运行时可能通过。
- 规避：在关闭系统代理的环境（或 CI）中验证这几项；排查时先看响应头是否有 `proxy-connection`。

## 2026-12-10 05:36:00 +00:00 — 发布构建时过程宏被剥离符号导致加载失败

- 现象：`tauri build` 报 `can't find crate for serde_derive / zerofrom_derive / proc_macro_hack` 等，日志里有 `dlopen ... mis-aligned LINKEDIT string pool`。
- 根因：`[profile.release] strip = "symbols"` 也作用于过程宏与构建脚本的 dylib，在本机 macOS（Darwin 27）上剥离后 dylib 损坏，rustc 无法加载。
- 规避：构建时设置 `CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_STRIP=false`，只让过程宏与构建脚本跳过剥离，最终二进制仍剥离。已损坏的产物需 `cargo clean --release -p <包名>` 后重建。
- 另：tauri 自带的 DMG 脚本可能因 `hdiutil detach` “资源忙”失败，`.app` 已生成时可用 `hdiutil create -srcfolder` 手动打 DMG。
