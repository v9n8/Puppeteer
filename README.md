<p align="center">
  <img src="public/logo.png" alt="Puppeteer logo" width="96" height="96">
</p>

<h1 align="center">Puppeteer</h1>

<p align="center"><strong>Đội dev AI của bạn, ngay trên máy của bạn.</strong></p>

<p align="center">
  <a href="https://github.com/v9n8/Puppeteer/releases/latest">Tải về</a> ·
  <a href="CHANGELOG.md">Changelog</a> ·
  <a href="#build-từ-source">Build từ source</a>
</p>

Puppeteer là app desktop để chạy các AI coding agent ngay trên máy của bạn. App chạy Claude và Codex bằng chính subscription của bạn, nên không cần AI API key và không có cloud nào của Puppeteer. Bạn chạy nhiều Session song song, để một Session chia mục tiêu thành nhiều worker chạy cùng lúc, và tự nắm mọi prompt, permission và account.

<!-- TODO: add 2 screenshots (the Board, Notes) under docs/screenshots/ -->

## Vì sao dùng Puppeteer

- **Không API key, không cloud.** Puppeteer dùng gói Claude subscription của bạn (và ChatGPT cho Codex) qua CLI chính thức. Code, lịch sử và cài đặt nằm trên máy bạn.
- **Nhiều agent cùng lúc, không sót việc.** Mỗi run cần bạn duyệt đều có permission window riêng, kể cả khi chạy nền, nên bạn làm việc với nhiều Session mà không bỏ lỡ prompt nào.
- **Agent không bao giờ thấy token của bạn.** Bạn gắn account GitHub, GitLab, AWS, Azure, Claude và Codex theo từng Project. App tự thêm token đúng vào mỗi lệnh CLI, git push hay request MCP, nên agent không thấy token.
- **Claude và Codex trong cùng một luồng làm việc.** Cùng lịch sử, cùng permission prompt; bạn chọn engine và model cho từng run.

## Cài đặt

Tải file cho hệ điều hành của bạn từ [bản release mới nhất](https://github.com/v9n8/Puppeteer/releases/latest):

| Hệ điều hành | File | Lần chạy đầu |
|---|---|---|
| macOS (Apple Silicon) | `_aarch64.dmg` | Kéo app vào Applications, rồi chạy một lần `xattr -dr com.apple.quarantine /Applications/Puppeteer.app` |
| macOS (Intel) | `_x64.dmg` | Giống Apple Silicon |
| Windows (x64) | `-setup.exe` hoặc `.msi` | SmartScreen cảnh báo ở lần chạy đầu: chọn **More info → Run anyway** |
| Linux (x64) | `.AppImage` hoặc `.deb` | `chmod +x` file AppImage, hoặc cài `.deb` bằng `sudo apt install ./<file>.deb` |

Các bản build chưa được ký code (code-signed), vì vậy macOS và Windows cảnh báo ở lần chạy đầu. macOS là nền tảng chính; Windows và Linux chạy được nhưng ít được test hơn.

Trước lần chạy đầu, trên cùng máy cần có:

- **Node.js 22 trở lên**;
- một **Claude subscription**: app đã kèm sẵn Claude CLI, bạn đăng nhập trong **Settings → Engines & accounts → Add account** (không bắt buộc cài `claude` CLI riêng);
- **`codex` CLI**, đã đăng nhập bằng ChatGPT (không bắt buộc, chỉ cần cho Session Codex).

App đọc PATH từ login shell. Nếu app báo không tìm thấy `node` (ví dụ Node cài qua nvm hoặc fnm), xem phần lỗi thường gặp trong [run guide](docs/run-guide.md).

Mỗi lần mở, Puppeteer kiểm tra bản mới và cài khi bạn đồng ý (trên macOS cần chạy app từ `Puppeteer.app`; tắt được trong Settings). Thay đổi của từng phiên bản nằm trong [changelog](CHANGELOG.md).

## Video hướng dẫn

Các video quay màn hình ngắn, không có tiếng, phụ đề tiếng Việt (ngôn ngữ app để tiếng Việt). Video quay trên v3.2.0, nên vài chi tiết giao diện có thể khác ở bản mới hơn.

### Bắt đầu

Xem lần lượt bốn video này.

**1. Cài Puppeteer**

https://github.com/user-attachments/assets/a3a47b0b-a601-45e0-9d0e-140bdae3857d

**2. Thêm Project đầu tiên**

https://github.com/user-attachments/assets/b74711ec-df93-4e82-ae68-7be35c0ba150

**3. Session đầu tiên**

https://github.com/user-attachments/assets/752f1530-2c33-4dcc-8c9b-6ffaf3c4ee25

**4. Vẫn gõ tiếp khi agent đang chạy: Queue và Steer**

https://github.com/user-attachments/assets/ce10db46-8153-4dd1-abe2-b6d676e16bd2

### Video khác

Bấm vào tên để mở video ngay tại đây.

<details>
<summary>Bật / tắt tính năng</summary>

https://github.com/user-attachments/assets/97825260-50cf-4dd0-902f-6cf1970317be

</details>

<details>
<summary>Quote, Translate, copy</summary>

https://github.com/user-attachments/assets/0c8bf1af-439f-4583-81ce-e9a94947cf81

</details>

<details>
<summary>Side chat</summary>

https://github.com/user-attachments/assets/58857448-7886-4b13-9d95-531a65d9f64b

</details>

<details>
<summary>Mở file thành tab</summary>

https://github.com/user-attachments/assets/f4a3d31e-d799-4a30-8be2-61bb171139ea

</details>

<details>
<summary>Fork và Rewind</summary>

https://github.com/user-attachments/assets/e9d506bf-b60b-4544-af06-f03c52cd05b0

</details>

<details>
<summary>Hộp công cụ của Session</summary>

https://github.com/user-attachments/assets/c0fdb0b9-38ba-4500-8a08-270c6765e674

</details>

<details>
<summary>Một mục tiêu, nhiều agent: Conductor</summary>

https://github.com/user-attachments/assets/e6c63ec3-8bdd-44cd-9e91-9baa11cb67a9

</details>

<details>
<summary>Xem những gì đang chạy</summary>

https://github.com/user-attachments/assets/403132e4-1738-46e4-b929-76bcb8811400

</details>

<details>
<summary>Theo dõi việc trên Board</summary>

https://github.com/user-attachments/assets/bb327724-04c5-4074-83ed-a81b3499667d

</details>

<details>
<summary>Tìm lại mọi Session</summary>

https://github.com/user-attachments/assets/e7a3f506-fc62-4511-a353-73028528445b

</details>

<details>
<summary>Sắp xếp cửa sổ theo ý bạn</summary>

https://github.com/user-attachments/assets/b22c5679-7447-4f99-811b-559d417ee37e

</details>

<details>
<summary>Đi tới bất cứ đâu với ⌘K</summary>

https://github.com/user-attachments/assets/acc983b2-6362-4dcf-b0a7-b3b69582f5eb

</details>

<details>
<summary>Agent không bao giờ thấy token của bạn</summary>

https://github.com/user-attachments/assets/950e7c86-028d-4e2c-a41b-acbbcaa3a216

</details>

<details>
<summary>Review PR bằng AI</summary>

https://github.com/user-attachments/assets/00166cc1-5abd-469f-a4fd-25fedc07babd

</details>

<details>
<summary>Notes có deadline</summary>

https://github.com/user-attachments/assets/db96b975-1116-415e-af59-84c6e3d9912a

</details>

<details>
<summary>Dùng nhiều account</summary>

https://github.com/user-attachments/assets/e019ced1-9326-40af-9796-20bc486c9342

</details>

## Tính năng

Bật / tắt từng nhóm trong **Settings → Features**. Session, Agent library và file luôn bật. Một số nhóm tắt sẵn khi mới cài, cần tự bật: Calendar, Vault, Google, VPS, AWS / Azure, scheduled prompt, dev server và Remote control (Beta, cần relay bạn tự cài). Màn có nhãn **Beta** là tính năng còn thử nghiệm, chưa được tối ưu và test đầy đủ.

**Session**
- Chạy Session Claude và Codex song song, có plan approval, đổi mode, `/compact` và `/review` trên cả hai engine.
- **Queue** tin nhắn tiếp theo khi một turn đang chạy, hoặc **Steer** turn đang chạy.
- **Rewind** thay đổi file về bất kỳ turn nào trước đó.
- Session bạn mở bằng `claude` hoặc `codex` CLI bên ngoài app cũng hiện trong History. Tìm kiếm trên mọi Session.
- **Board** xếp Session thành các cột theo flag (Backlog, To Do, In Progress, In Review, Done, cùng các flag của bạn). Kéo thẻ để đổi flag.
- **Side chat** (`/btw`): hỏi nhanh bên cạnh mà không làm lệch Session chính.
- **Trash**: Session và mục đã xoá nằm ở đây, khôi phục được trước khi xoá vĩnh viễn.

**Multi-agent**
- **Conductor:** một Session chia mục tiêu thành các worker Session chạy song song, mỗi worker có git worktree riêng nếu bạn muốn.
- Khởi động và theo dõi dev server của Project từ app hoặc từ agent (cần bật).

**Agent library**
- Skills, Rules, agent, slash command và MCP server, áp dụng theo từng Project.
- Puppeteer MCP server có sẵn và code index để agent dùng.

**GitHub và GitLab**
- Mở Session từ issue hoặc PR (GitLab: issue và MR).
- **PR Inbox** để review PR GitHub bằng AI (GitLab chưa hỗ trợ), kèm lịch sử review và màn Mentions (cần bật).

**Notes và lập kế hoạch**
- Note có thể là task: status, priority và deadline, kèm thông báo hệ thống trước deadline.
- Vault mã hoá cho secret note.
- Calendar (Beta, cần bật Google) và scheduled prompt (Beta).

**Công cụ văn bản**
- Bôi đen chữ trong Session để **Quote** vào chat (mỗi quote kèm một ghi chú), **Translate**, copy dạng Markdown hoặc lưu thành Note.

**Cửa sổ**
- File mở thành tab của Session và có thể tách ra cửa sổ riêng luôn nằm trên cùng. Agents panel cũng mở được trong cửa sổ riêng.
- **Open windows** (mặc định `⌘⇧E` / `Ctrl+Shift+E`) liệt kê mọi cửa sổ và đưa chúng về lại cửa sổ chính.
- **Command palette** (`⌘K` / `Ctrl+K`): đi tới bất kỳ màn, Session hay lệnh nào.

**Account và hạ tầng**
- Nhiều account Claude, Codex, GitHub, GitLab, AWS và Azure, gắn theo từng Project. Claude và Codex có thể tự chia tải: account mặc định chuyển sang account còn nhiều quota nhất.
- Google (Gmail, Drive, Calendar) qua MCP Google có sẵn, bật / tắt theo từng Project.
- VPS / SSH server mà agent có thể chạy lệnh trên đó (Beta).
- **Backup**: export / import toàn bộ cấu hình (settings, library, MCP và VPS server, thông tin account, Notes, Project) trong Settings → Backup & restore.

**Usage**
- Thống kê token và chi phí, context meter, budget guardrail, và tab Storage trong Stats để dọn dữ liệu cũ.

## Cách hoạt động

```mermaid
graph LR
    FE["Frontend<br/>Vue 3 + Vite"] -- "Tauri IPC" --> BE["Backend<br/>Rust (Tauri 2)"]
    BE -- "sqlx" --> DB[("SQLite")]
    BE -- "spawn" --> SC["Node sidecars"]
    SC -- "stdio" --> CLI["claude / codex CLI"]
```

Những gì nằm trên máy bạn và nằm ở đâu:

| Cái gì | Ở đâu |
|---|---|
| Dữ liệu app (database, run, file của Project) | `~/.puppeteer` |
| Token và mật khẩu của account (GitHub, GitLab, AWS, Azure, Google, MCP, VPS) | Kho credential của hệ điều hành: Keychain (macOS), Credential Manager (Windows), Secret Service (Linux) |
| Đăng nhập Claude và Codex | Do chính CLI giữ, trong thư mục profile của account: `~/.puppeteer/claude-accounts/`, `~/.puppeteer/codex-accounts/`. Hãy coi thư mục này là riêng tư |
| Secret note | Tiêu đề và nội dung được mã hoá bằng mật khẩu vault và giữ trong kho credential của hệ điều hành, không nằm trong database, nên không agent hay MCP tool nào đọc được |

Bản thân Puppeteer không gửi gì lên server riêng nào. Prompt của bạn chỉ đi tới Anthropic hoặc OpenAI qua `claude` và `codex` CLI, giống như khi bạn dùng trực tiếp các CLI đó.

## Build từ source

Yêu cầu:

- Rust qua rustup (version ghim trong `rust-toolchain.toml`, rustup tự cài đúng bản)
- Node.js 22 trở lên
- pnpm 9.15.9 (ghim trong `package.json`; bật bằng `corepack enable`)
- Trên macOS: Xcode Command Line Tools
- Claude subscription (và `codex` CLI cho Session Codex)

```bash
pnpm install                  # frontend + Tauri CLI
npm --prefix sidecar install  # Claude sidecar (npm only, pnpm is blocked)
pnpm dev                      # Vite on localhost:1420 + the Tauri app window
```

Lần `pnpm dev` đầu tiên biên dịch mọi Rust crate và mất vài phút. Database được tạo và migrate khi khởi động; không cần thiết lập `.env`. Bản dev giữ dữ liệu ở `~/.puppeteer-dev`, tách khỏi app đã cài.

Chi tiết hơn (reset database, lỗi thường gặp) có trong [run guide](docs/run-guide.md).

Toàn bộ tài liệu có mục lục ở [docs/README.md](docs/README.md): user guide cho từng tính năng và ghi chú vì sao một số phần được làm như vậy.

<details>
<summary>Cấu trúc project</summary>

```text
.
├── .github/          CI and release workflows
├── docs/             Run guide, user guides, internals notes, release process, design
├── eslint-rules/     Custom lint rules for the frontend
├── landing/          Landing page (not hosted yet)
├── public/           Static assets for the frontend
├── relay/            Optional WebSocket relay for Remote Control (Beta, off by default: turn it on in Settings → Features; standalone Rust crate)
├── remote-e2e/       End-to-end crypto contract for Remote Control (Beta, off by default: turn it on in Settings → Features; standalone Rust crate)
├── scripts/          Build and i18n helper scripts
├── sidecar/          Claude sidecar (Claude Agent SDK)
├── sidecar-codex/    Codex sidecar, drives codex app-server
├── sidecar-mcp/      Built-in MCP servers (Puppeteer, Google) injected into runs
├── sidecar-proxy/    gh / glab / git / aws / az / ssh / scp / terraform shims that add the project's account to each call
├── src/              Frontend: Vue 3, Vite, Pinia, vue-i18n (English / Vietnamese)
├── src-tauri/        Backend: Rust, Tauri 2
│   └── migrations/   SQLite migrations, applied on start
├── index.html        Main app window
├── controller.html   Remote Control web client (Beta, off by default: turn it on in Settings → Features)
└── package.json      Frontend scripts and dependencies
```

</details>

## Liên hệ

- Email: huanvu201203@gmail.com
