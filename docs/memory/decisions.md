# 决策记录

只追加，不修改历史条目；推翻旧决策时新增条目并引用被替代的条目。

## 2026-12-09 17:31:41 +00:00 — Acorn 用 Oak 浏览器授权替代手动供应商管理

- 背景：Acorn 由 CC Switch 分支而来，目标用户只使用 Oak 平台，手动添加供应商与预设不再需要。
- 备选：桌面端内账号密码登录（受人机验证、2FA、第三方登录限制）；粘贴 PAT（体验差）；系统浏览器授权。
- 选择：系统浏览器 + 回环地址 + PKCE S256（RFC 8252 / 7636）。Oak 新增 `GET/POST /api/desktop/authorize`（仅网页会话，POST 需 `access_token.generate` 二次验证）、`POST /api/desktop/token`（匿名，code 先消费再校验 PKCE）、`DELETE /api/desktop/token`（PAT 撤销自身）。复用 `auth_flows` 与 `user_access_tokens`，不改表结构。代码在 Oak worktree `new-api-desktop-auth` 的 `feat/desktop-authorize` 分支。
- 工具写入：每个工具一张固定 id `oak` 的托管卡（CodeBuddy 以模型名为 id），配置形状复用 `deeplink::build_managed_provider`，写入、切换复用 `ProviderService`；用户选择记在 settings 表 `oak.binding.<app>`。
- 令牌存放：复用原 Skills 仓库令牌的钥匙串实现，抽成 `src-tauri/src/secret_store.rs`，不新增 `keyring` 依赖。
- 代价：Oak 网页“导出到 CC Switch”生成的 `ccswitch://` 链接不再兼容 Acorn；不支持路由模式的工具只能直连，配置文件中可见 Oak 地址与 Key。

## 2026-12-09 17:31:41 +00:00 — Oak 线路内置并按“API 信息”顺延

- 选择：内置 `oak.qingshukeji.top`、`cn.oak.qingshukeji.top`；运行时读取 `/api/status` 的 `server_address` 与 `api_info`，顺序为服务地址 → API 信息 → 内置地址，去重后缓存 10 分钟。连接失败时任何请求都换线；超时和 502–504 只对可重放请求换线，写请求不重放。线路只在后端使用，界面不展示、不可配置。
- 待做：本地路由网关接入同一套线路顺延（见 `docs/handoff.md`）。
