# 交接：Acorn 改造（去供应商管理，接入 Oak 登录）

更新时间：2026-12-09 17:31:41 +00:00
分支：Acorn `main`（基于 `4dc4bdc6`，未提交）；Oak 侧 `new-api-desktop-auth` worktree 的 `feat/desktop-authorize` 分支（基于 `oak@e87fb733b`，未提交）。

## 目标与验收

把 CC Switch 分支改造成 Acorn：删除手动“供应商”管理，改为登录 Oak 平台后在各工具页选择或新建 Oak 密钥，一键写入工具配置。

已确认的决定：

- 登录：系统浏览器授权，回环地址 + PKCE（RFC 8252 / RFC 7636），换取限定范围的 Oak PAT。
- 工具：18 个工具全部展示，统一流程为“选择或新建密钥 → 选模型 → 写入配置”。
- 删除：供应商管理界面与预设、通用供应商、聚合（stack）模式、云同步（WebDAV/S3/自动同步）、各工具的官方账号登录。
- 保留：MCP、Skills、提示词、会话、用量等其他模块。
- 路由网关：保留本地代理的“路由”能力，作为内置 Oak 网关，按 Oak `/api/status` 的 `server_address` + `api_info` 顺序做地址顺延（例：`oak.qingshukeji.top` 失败改用 `cn.oak.qingshukeji.top`）。网关配置内置，用户不可配置、修改或查看。
- 品牌：名称 Acorn，logo 用用户提供的橡树图；自动更新指向 `Mengxisuki/Acorn` 的 GitHub Releases。

验收：浏览器授权后，各工具实际通过 Oak 完成调用；退出登录后令牌在 Oak 侧失效；构建、类型检查、单元测试通过。

## 已完成

Oak 侧（`/Users/mengxi/Desktop/mengxi/XianYuPj/oak/new-api-desktop-auth`）：

- `controller/desktop_authorize.go`：`GET/POST /api/desktop/authorize`（仅网页会话，POST 需 `access_token.generate` 二次验证）、`POST /api/desktop/token`（匿名 + PKCE S256，code 先消费再校验）、`DELETE /api/desktop/token`（PAT 只能撤销自己）。固定权限：`api_key:read/reveal/write`、`profile:read`、`usage:read`，有效期 30 天，令牌名 `Acorn · <设备名>`。
- 复用 `auth_flows`（新增用途 `desktop_authorize`）和 `user_access_tokens`，没有改表结构。`CreateAccessToken` 改用共享的 `issueUserAccessToken`。
- 网页授权页：路由 `/desktop/authorize`（`web/src/features/desktop-authorize/`），参数为 `redirect_uri`、`code_challenge`、`code_challenge_method=S256`、`state`、`device_name`；成功跳回 `redirect_uri?code=…&state=…`，拒绝跳回 `?error=access_denied&state=…`。七种语言文案已通过脚本补齐。
- 验证：`go test ./router ./middleware ./controller ./model ./service` 通过；桌面授权三库矩阵 SQLite 3.50.4 / MySQL 8.4.2 / PostgreSQL 14.17 连续 3 轮通过（临时实例数据在 `/tmp/oak-mysql`、`/tmp/oak-pg`）；前端 `tsgo -b`、oxlint、vitest（5 项）、`bun run build` 通过。

Acorn 侧：

- 本地 Rust 1.95.0 通过 rustup 安装在 `~/.cargo`，未修改 shell 配置，使用时需把 `~/.cargo/bin` 加入 PATH。网络需走本机代理 `HTTPS_PROXY=http://127.0.0.1:10808`。
- pnpm：项目锁定 `pnpm@10.12.3`，本机全局 pnpm 是 12.x，自动切换版本会卡住；用 `npm_config_manage_package_manager_versions=false npx -y pnpm@10.12.3 <命令>`。
- 图标源文件在 `/tmp/acorn-icon/`（透明徽标、圆角应用图标、托盘模板图），生成脚本思路：按圆心 (390.5, 350.5)、半径 333.5 裁切，按亮度生成透明度，统一着色 `#244B2A`。
- 前端已完成文案品牌替换（`CC Switch` → `Acorn`）和侧边栏、关于页的 logo 替换。
- 品牌（Rust/配置）已完成：`tauri.conf.json` 名称 Acorn、identifier `top.qingshukeji.acorn`、深链 `acorn://`、更新源 `Mengxisuki/Acorn`；Cargo 包 `acorn` / `acorn_lib`；数据目录 `~/.acorn`、数据库 `acorn.db`、日志 `acorn.log`；`tauri icon` 已生成全套图标，托盘模板图已替换。**更新签名公钥仍是 CC Switch 的**，需用户生成 Acorn 签名密钥后替换（否则更新包验签失败）。
- Oak 模块（Rust）已完成并通过 `cargo check --all-targets`（0 警告）：`src-tauri/src/oak/`（`endpoints` 地址顺延、`login` PKCE 回环登录、`credential` 钥匙串存放、`api` Oak 接口、`tools` 各工具协议/地址/托管卡写入）、`src-tauri/src/commands/oak.rs`（10 个命令已注册）、共享钥匙串 `src-tauri/src/secret_store.rs`（由 `skill_repo_tokens.rs` 抽出）、`deeplink::build_managed_provider`（含 CodeBuddy 形状）、`Database::delete_setting`。
- **单元测试尚未运行**：磁盘只剩约 700 MB，`cargo test` 编译失败（No space left on device）。

## 本轮新增（2026-12-09 17:31:41 +00:00）

- 前端：`src/components/oak/`（登录卡、工具配置面板、新建密钥）、`src/lib/api/oak.ts`、`src/lib/query/oak.ts`；`App.tsx` 的工具页改为 `OakToolView`，并删除供应商列表、新增/编辑/复制/移除、用量脚本、终端、模式面板、云同步提示等入口；启动时的路由接管失败改为 toast 提示。八种语言已补 `oak.*` 文案。
- 删除无调用方的命令 `add_provider_to_live_config`、`remove_provider_from_live_config`（含注册、前端封装与测试中的调用）。
- 测试：`tests/integration/App.test.tsx` 删除已移除的供应商流程用例，新增 Oak 登录流程用例；新增 `tests/components/OakToolPanel.test.tsx`；MSW 增加 Oak 命令。
- 修改后重跑 Vitest 全量：376 个文件中 374 通过；`ciWorkflow` 已通过把 `secret_store.rs`、`oak/credential.rs` 加入 `.github/workflows/ci.yml` 的 macOS 路径修复；剩余 `tests/config/readmeParity.test.ts` 21 项失败，原因是 README.md 已改写为 Acorn，而 7 份多语言 README 仍是 CC Switch 内容（待用户决定删除或改写，见下方第 7 项）。
- 验证：`cargo check --all-targets` 0 警告、`cargo fmt --check` 通过；`cargo test` 5534 通过、5 失败（系统代理导致，见 `docs/memory/lessons.md`）；`pnpm typecheck` 通过；Vitest 全量曾跑出 39 失败，其中 App 供应商流程用例已删除，`registeredCommands` 已修复，Pi/IconPicker 为负载下的偶发失败（单独运行通过），`WorkBuddyProviderForm` 一项在原始代码上也失败。修改后定向重跑 App、OakToolPanel、registeredCommands、locale 对齐测试全部通过，
- 新文件中文注释密度约 19%，未达到规则要求的 30%。

## 打包（2026-12-10 05:36:00 +00:00）

- 已产出未签名更新包的本地试用包：`src-tauri/target/release/bundle/dmg/Acorn_4.0.51_aarch64.dmg`（ad-hoc 签名、未公证）与 `bundle/macos/Acorn.app`。
- 修复 `src-tauri/Info.plist` 仍注册 `ccswitch://` 的遗漏（改为 `acorn://`），WiX 模板进程名改为 `acorn.exe`；`flatpak/` 目录仍是 CC Switch 配置，未使用也未修改。
- 尚未实际启动安装包做端到端验证（登录 → 写入配置）。

## 未完成（按顺序）

1. 重跑 Vitest 全量，并在关闭系统代理的环境复核 5 项 Rust 失败。
2. ~~更新签名公钥~~：已替换为用户生成的 `~/.tauri/acorn.key.pub`（2026-12-10）；正式发布需在构建环境提供私钥与密码。
3. 删除剩余死代码：`src/components/providers/` 表单与预设、`src/config/*ProviderPresets*`、通用供应商、聚合（stack）模式、云同步（WebDAV/S3/自动同步，含设置页与 Rust 服务）、官方账号登录、深链供应商导入；托盘菜单里的供应商切换。用 `pnpm knip` 与 `cargo check` 逐步清理。
4. 内置 Oak 网关：支持路由模式的 6 个工具改为经本地代理按线路顺延；其余工具直连首选线路。
5. 提高新文件注释密度到 30%。
6. Oak 侧：决定是否把网页“导出到 CC Switch”改为导出到 Acorn；在 Oak 仓库提交 `feat/desktop-authorize` 并发布（发布需授权）。
7. 其他语言的 README（`README_*.md`）仍是 CC Switch 内容，需决定删除或改写。

## 注意

- Oak 网页的“导出到 CC Switch”对话框生成 `ccswitch://` 链接，Acorn 改名后不再兼容，后续需决定是否改为导出到 Acorn。
- 支持路由模式的只有 Claude Code、Claude Desktop、Codex、Gemini CLI、Grok Build、Antigravity；其余工具只能直连，配置文件里会出现 Oak 地址和 Key，“不可查看”无法完全做到。
- 路由模式下 Acorn 退出时会把工具配置指回直连（`lib.rs::cleanup_before_exit`），此时配置文件同样含有地址和 Key。
