<div align="center">

# Acorn

用 Oak 账号一键配置 Claude Code、Codex、Gemini CLI 等 AI 编程工具的桌面应用

</div>

## 简介

Acorn 基于 [CC Switch](https://github.com/farion1231/cc-switch)（MIT，版权见 `LICENSE`）改造：去掉手动的“供应商”管理，改为登录 [Oak 平台](https://oak.qingshukeji.top)后，在各工具页选择或新建 Oak API 密钥、选择模型，Acorn 自动写入工具配置。MCP、Skills、提示词、会话、用量等模块保留。

支持的工具：Claude Code、Claude Desktop、Codex、Gemini CLI、Grok Build、OpenCode、OpenClaw、Hermes、Pi、MiniMax Code、Kimi Code、DeepSeek Harness、Antigravity、Oh My Pi、Copilot CLI、WorkBuddy、CodeBuddy、ZCode、Qoder CLI。

## 使用流程

1. 在任一工具页点“在浏览器中登录”，系统浏览器打开 Oak 授权页；登录并完成二次验证后自动回到 Acorn。
2. 选择已有的 API 密钥，或点“新建密钥”。
3. 选择接口协议（工具支持多种时）和模型，点“写入配置”。

退出登录会请求 Oak 撤销桌面令牌；已写入工具的 API 密钥不受影响，可在 Oak 网页管理。

## Oak 接入设计

- **登录**：系统浏览器 + 回环地址 `http://127.0.0.1:<随机端口>/callback` + PKCE S256（RFC 8252 / RFC 7636）。Oak 侧签发限定权限的个人访问令牌（`api_key:read/reveal/write`、`profile:read`、`usage:read`，30 天），令牌存系统钥匙串（macOS 钥匙串 / Windows 凭据管理器；Linux 存应用目录下 0600 文件）。
- **线路**：内置 `oak.qingshukeji.top`、`cn.oak.qingshukeji.top`；运行时读取 Oak `/api/status` 的 `server_address` 与“API 信息”，按顺序顺延（连接失败、超时或 502–504 时换下一条）。线路只在后端使用，界面不展示、不可配置。
- **写入工具**：每个工具一张固定 id 为 `oak` 的托管卡（CodeBuddy 以模型名为 id），配置形状复用 `deeplink::build_managed_provider`；写入前向 Oak 重新核对 Key 的模型目录与协议。
- Oak 侧接口：`GET/POST /api/desktop/authorize`（仅网页会话）、`POST /api/desktop/token`（PKCE 换取）、`DELETE /api/desktop/token`（令牌撤销自身），网页授权页路由 `/desktop/authorize`。

## 目录导航

| 路径 | 职责 |
| --- | --- |
| `src/components/oak/` | Oak 登录卡、工具配置面板、新建密钥对话框 |
| `src/lib/api/oak.ts`、`src/lib/query/oak.ts` | Oak 命令封装、错误翻译、React Query 查询与变更 |
| `src-tauri/src/oak/` | Oak 业务：`endpoints` 线路顺延、`login` PKCE 登录、`credential` 令牌存放、`api` Oak 接口、`tools` 工具协议与托管卡写入 |
| `src-tauri/src/commands/oak.rs` | Oak 相关 Tauri 命令 |
| `src-tauri/src/secret_store.rs` | 系统钥匙串读写（Oak 令牌、Skills 仓库令牌共用） |
| `src-tauri/src/services/provider/`、`src-tauri/src/live/` | 把托管卡写进各工具的配置文件（沿用 CC Switch 实现） |
| `src-tauri/src/proxy/`、`src-tauri/src/mode/` | 本地路由网关 |
| `tests/` | 前端单元与集成测试（Vitest + MSW） |
| `docs/handoff.md` | 进行中改造的交接记录 |

应用数据目录为 `~/.acorn`（数据库 `acorn.db`，日志在 `logs/acorn.log`），深链协议为 `acorn://`。

## 开发

环境：Node 22（见 `.node-version`）、Rust 1.95（见 `rust-toolchain.toml`）、pnpm 10.12.3。

```bash
# 依赖（全局 pnpm 版本不同时用 npx 固定版本，避免自动切换版本卡住）
npx -y pnpm@10.12.3 install --frozen-lockfile

pnpm dev            # 开发运行（Tauri）
pnpm build          # 打包
pnpm typecheck      # 前端类型检查
pnpm test:unit      # 前端测试
cd src-tauri && cargo test   # Rust 测试
```

发布构建（本机 macOS 需让过程宏跳过符号剥离，原因见 `docs/memory/lessons.md`）：

```bash
CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_STRIP=false \
TAURI_SIGNING_PRIVATE_KEY="$(cat ~/.tauri/acorn.key)" \
TAURI_SIGNING_PRIVATE_KEY_PASSWORD='<私钥密码>' \
npx -y pnpm@10.12.3 tauri build
```

不生成更新包（无需私钥）的本地试用包：加 `--config '{"bundle":{"createUpdaterArtifacts":false}}'`。

### GitHub Actions 打包

推送 `main` 会自动构建试用包，无需签名密钥。打开对应的运行记录，在 Artifacts 下载 `acorn-windows-x64`（包含 `setup.exe` 和 `.msi`）或 `acorn-macos-arm64`（包含 `.dmg`）。[Release 工作流](https://github.com/Mengxisuki/Acorn/actions/workflows/release.yml)

正式发布前，在仓库的 Actions Secrets 设置 `TAURI_SIGNING_PRIVATE_KEY`（`~/.tauri/acorn.key` 文件全文）和 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`（私钥密码）。推送 `v*` 标签会发布 GitHub Release，并上传应用自动更新使用的 `latest.json`。[Actions Secrets 设置](https://github.com/Mengxisuki/Acorn/settings/secrets/actions)

## 未完成事项

见 `docs/handoff.md`：删除剩余的供应商管理代码与预设、聚合模式、云同步、官方账号登录；路由网关接入 Oak 线路顺延；更新签名公钥替换为 Acorn 自己的密钥。

## 许可

MIT。Acorn 衍生自 CC Switch，保留原作者版权声明（`LICENSE`）。
