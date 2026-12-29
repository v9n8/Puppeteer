# Quy trình release

Push một tag `vX.Y.Z` lên GitHub là CI tự build bản cài cho macOS, Windows, Linux và đăng thành một GitHub Release. Không cần build ở máy.

Workflow: [`.github/workflows/release.yml`](../.github/workflows/release.yml).

## Cắt một bản release

### 1. Kiểm bản Claude CLI / SDK đi kèm

Bản `claude` CLI trong app đi theo SDK `@anthropic-ai/claude-agent-sdk` (`sidecar/package.json`). Trước khi đổi version, xem có bản mới không:

```bash
cd sidecar && npm outdated @anthropic-ai/claude-agent-sdk
```

Nếu có và muốn nâng, nâng trong `sidecar/` rồi chạy test sidecar (job `sidecar` trong `ci.yml`) trước khi sang bước sau.

### 2. Đổi version (4 chỗ phải khớp tag)

CI (job `validate`) so 4 chỗ này với tag và dừng nếu lệch:

| File | Trường |
|---|---|
| `package.json` | `version` |
| `src-tauri/tauri.conf.json` | `version`: app đọc số này để hiện ở Cài đặt › Giới thiệu và để so với bản mới |
| `src-tauri/Cargo.toml` | `version` của package `puppeteer` |
| `src-tauri/Cargo.lock` | `version` ngay dưới `name = "puppeteer"` |

Viết số không có chữ `v` (ví dụ `0.2.0`). Chỉ tag mới có `v` (`v0.2.0`).

### 3. Ghi "Có gì mới"

Trong [`src/lib/releases.json`](../src/lib/releases.json) (mảng release, mới nhất ở đầu):

- Nếu đầu mảng có entry `"version": ""` (bản sắp phát hành), điền số version và ngày `YYYY-MM-DD` vào đó.
- Nếu không có, thêm một entry mới ở **đầu** mảng.
- Mỗi dòng ghi chú có `kind` (`added` / `improved` / `changed` / `fixed`), câu tiếng Anh `en` và câu tiếng Việt `vi`.
- Phạm vi trong câu ghi chú phải khớp code: liệt kê đúng những màn / luồng đã làm, không viết "across the app" (khắp app) khi còn chỗ chưa làm (bản 3.2.0 ghi "translated across the app" trong khi còn hơn 300 `Err(format!(` chưa dịch).

Entry này là nguồn cho mục "Có gì mới" trong Cài đặt › Giới thiệu, và cho toast hiện một lần khi người dùng mở bản mới. Bản không có entry thì không có toast.

Sau đó chạy `pnpm changelog` để sinh lại [`CHANGELOG.md`](../CHANGELOG.md) (bản đọc trên GitHub, README link tới). Không sửa tay file này: test `whatsNew` fail khi nó lệch với JSON.

### 4. Commit, tag, push

Sửa xong bước 2 và 3 trong **một commit**:

```bash
git switch main && git pull
# ... đổi version + ghi releases.json + pnpm changelog ...
git commit -m "RL-xx: Release v0.2.0"
git push origin main
git tag v0.2.0           # dạng vX.Y.Z, khớp version ở bước 2
git push origin v0.2.0
```

Tag sai dạng (ví dụ `v0.2`, `0.2.0`) không kích hoạt workflow.

### 5. CI build và đăng Release

| Job | Chạy trên | Làm gì |
|---|---|---|
| `validate` | ubuntu | Kiểm tra tag, 4 chỗ version và entry đầu của "Có gì mới", kiểm tra cặp khoá auto-update |
| `build` | macOS × 2 | Build binary `aarch64` và `x86_64` song song |
| `bundle` | macOS × 2 | Mỗi kiến trúc đóng gói một app riêng (`.app` + `.dmg`), chỉ kèm Claude CLI của kiến trúc đó; ký và notarize nếu có secret Apple, hoặc tự ký nếu có `MACOS_CERTIFICATE` |
| `bundle-windows-linux` | Windows, Ubuntu 22.04 | Build và đóng gói bản Windows (`-setup.exe`, `.msi`) và Linux (`.AppImage`, `.deb`) |
| `publish` | ubuntu | Viết `latest.json` (nếu bật auto-update) rồi tạo GitHub Release |

- **macOS quyết định release.** Windows hoặc Linux lỗi thì run báo đỏ và thiếu file của OS đó, nhưng bản macOS vẫn được đăng. Một trong hai bản macOS lỗi thì không đăng release.
- Release được **publish ngay**, không qua draft. Khi Release lên, app đã cài thấy bản mới ở lần mở kế tiếp.
- Workflow release không chạy test. Hãy chắc CI (`ci.yml`) trên commit được tag đã xanh (job `ci-ok`). CI chạy khi push **không có leg macOS**: `rust-macos` chỉ chạy theo lịch hằng tuần hoặc `workflow_dispatch`, `continue-on-error`, và không nằm trong `ci-ok`. Vì vậy trước khi tag, chạy test Rust trên macOS bằng tay: `gh workflow run ci.yml` (`workflow_dispatch`, xem leg `rust-macos`) hoặc `cargo test --manifest-path src-tauri/Cargo.toml` ở máy macOS.

File trên Release:

| OS | File |
|---|---|
| macOS Apple Silicon | `_aarch64.dmg` để cài, `Puppeteer_aarch64.app.tar.gz` (+ `.sig`) cho auto-update |
| macOS Intel | `_x64.dmg` để cài, `Puppeteer_x64.app.tar.gz` (+ `.sig`) cho auto-update |
| Windows x64 | `-setup.exe` (NSIS), `.msi` |
| Linux x64 | `.AppImage`, `.deb` |
| Chung | `latest.json`: danh sách bản mới cho auto-update |

### 6. Kiểm tra sau khi CI xong

```bash
gh run list --workflow release --limit 1
gh release view v0.2.0
```

Release phải có `_aarch64.dmg`, `_x64.dmg`, `Puppeteer_aarch64.app.tar.gz`, `Puppeteer_x64.app.tar.gz` (mỗi file có `.sig`) và `latest.json`. Thiếu `latest.json` nghĩa là auto-update chưa bật (xem mục dưới).

## Auto-update

App hỏi `https://github.com/v9n8/Puppeteer/releases/latest/download/latest.json` **mỗi lần mở app**, và khi người dùng bấm "Kiểm tra cập nhật" ở Cài đặt › Giới thiệu. Có bản mới thì hiện toast, người dùng đồng ý mới tải và cài. Bản mới chạy từ lần mở app kế tiếp.

Auto-update cần một cặp khoá ký (không liên quan tới chứng chỉ Apple):

| Phần | Đặt ở đâu |
|---|---|
| Public key | `plugins.updater.pubkey` trong `src-tauri/tauri.conf.json`, được đóng vào app |
| Private key | Secret `TAURI_SIGNING_PRIVATE_KEY` của repo |
| Mật khẩu của private key | Secret `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` |

Tạo khoá (làm một lần, giữ file `.key` cẩn thận, mất là không ký được bản mới cho người đã cài):

```bash
pnpm tauri signer generate -w ~/.tauri/puppeteer.key
gh secret set TAURI_SIGNING_PRIVATE_KEY < ~/.tauri/puppeteer.key
gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD
```

Rồi chép nội dung `~/.tauri/puppeteer.key.pub` vào `plugins.updater.pubkey`.

Lưu ý:

- **Phải có cả hai, hoặc không có cái nào.** Chỉ có một trong hai thì job `validate` dừng.
- App **thiếu pubkey không bao giờ tự cập nhật** (`can_update` trong `src-tauri/src/commands/updates.rs`). Người đã cài bản đó phải tự tải bản mới về cài.
- Đổi cặp khoá sau này cũng vậy: app cũ chỉ tin pubkey cũ.
- Trên macOS, app chỉ tự cập nhật khi chạy từ `Puppeteer.app` (không phải bản `pnpm dev`).

## Ký số (tuỳ chọn)

Không có secret nào thì CI vẫn build, nhưng ra bản **chưa ký**:

- **macOS:** Gatekeeper chặn lần mở đầu. Người dùng chạy:
  ```bash
  xattr -dr com.apple.quarantine /Applications/Puppeteer.app
  ```
- **Windows:** SmartScreen cảnh báo lần chạy đầu ("More info" → "Run anyway").

Muốn ký, đặt **đủ** bộ secret (Settings → Secrets and variables → Actions). Đặt thiếu một phần thì CI dừng, không lặng lẽ ra bản chưa ký.

| OS | Secret |
|---|---|
| macOS (ký + notarize) | `APPLE_CERTIFICATE` (file .p12, base64), `APPLE_CERTIFICATE_PASSWORD`, `APPLE_ID`, `APPLE_PASSWORD` (app-specific password), `APPLE_TEAM_ID` |
| macOS (tự ký, không cần tài khoản Apple) | `MACOS_CERTIFICATE` (file .p12, base64), `MACOS_CERTIFICATE_PASSWORD`. Chỉ dùng khi không có bộ Apple ở trên |
| Windows (Authenticode) | `WINDOWS_CERTIFICATE` (file .pfx, base64), `WINDOWS_CERTIFICATE_PASSWORD` |

### macOS tự ký

Bản chưa ký bị macOS nhận diện bằng mã băm của file chạy. Mỗi bản cập nhật có mã băm mới, nên macOS coi đó là app khác và **mất các quyền người dùng đã cấp** (Full Disk Access, ổ mạng…). Ký bằng một chứng chỉ tự tạo thì macOS nhận diện app theo chứng chỉ, nên quyền giữ được qua các lần cập nhật. Bản này không notarize, nên Gatekeeper vẫn chặn lần mở đầu như bản chưa ký.

Tạo chứng chỉ (làm một lần, trên máy Mac):

```bash
./scripts/macos-signing-cert.sh ~/.puppeteer-signing
gh secret set MACOS_CERTIFICATE < ~/.puppeteer-signing/puppeteer-signing.p12.base64
gh secret set MACOS_CERTIFICATE_PASSWORD < ~/.puppeteer-signing/puppeteer-signing.password
```

- Giữ thư mục đó cẩn thận. Đổi chứng chỉ thì macOS lại coi là app mới, và người dùng phải cấp lại quyền một lần.
- Tên chứng chỉ `Puppeteer Self-Signed` được ghi cứng ở cả script lẫn bước `Bundle and self-sign app` của `release.yml`. Đổi tên thì phải sửa cả hai.
- Bản tự ký đầu tiên vẫn là app mới với macOS: sau khi cập nhật lên bản đó, cấp lại quyền một lần (xoá các dòng Puppeteer cũ trong Full Disk Access rồi thêm lại). Từ bản sau quyền được giữ.
- Bước `Verify self-signature` làm release thất bại nếu app không mang chứng chỉ này.

## Khi release lỗi

| Hiện tượng | Nguyên nhân thường gặp | Cách xử lý |
|---|---|---|
| `validate` báo `... has version X, tag is Y` | Quên đổi một trong 4 chỗ version | Xoá tag (`git tag -d vX.Y.Z && git push origin :vX.Y.Z`), sửa, commit, tag lại |
| `validate` báo `The first entry of src/lib/releases.json has no version` hoặc `... has version X, tag is Y` | Entry đầu của `src/lib/releases.json` còn `"version": ""`, hoặc chưa thêm entry cho bản này | Xoá tag (`git tag -d vX.Y.Z && git push origin :vX.Y.Z`), điền hoặc thêm entry (bước 3), commit, tag lại |
| `validate` báo lỗi updater key | Có pubkey mà thiếu secret, hoặc ngược lại | Thiếu secret: đặt secret rồi chạy lại run. Thiếu pubkey: xoá tag, thêm pubkey, commit, tag lại |
| Linux báo `failed to run linuxdeploy` | linuxdeploy chạy `ldd` và patchelf trên mọi file ELF (file chạy trên Linux) trong `resources`. Nó lỗi khi không tìm được thư viện đi kèm (ví dụ Claude CLI bản musl cần `libc.musl-x86_64.so.1`), hoặc khi patchelf làm hỏng file (Claude CLI bản glibc là binary Bun) | Bản musl: xoá trước khi bundle. Claude CLI glibc: bước `Bundle AppImage` đóng AppImage với file rỗng thế chỗ, rồi đặt lại file gốc và đóng lại. Muốn thấy file nào lỗi: chạy linuxdeploy trong container `ubuntu:22.04` với `--verbosity 1` |
| Chỉ Windows hoặc Linux đỏ | Lỗi riêng OS đó | Bản macOS vẫn ra. Sửa rồi ra bản vá `vX.Y.Z+1` |
| Release đã đăng nhưng bản lỗi | — | Không sửa tag đã đăng. Ra ngay bản vá với số lớn hơn: app đã cài sẽ nhận bản vá ở lần mở kế tiếp |

Cache Rust: tag chỉ đọc được cache của nhánh `main`, nên job `release-cache` trong `ci.yml` giữ cache cho build release. Release đầu tiên sau khi đổi `Cargo.lock` sẽ chậm hơn nếu CI trên `main` chưa chạy xong. Hai bản macOS (`aarch64`, `x86_64`) được giữ cache bởi job riêng `release-cache-macos`, chỉ chạy khi biến repo `HAS_MACOS_RUNNER` là `true` (Settings → Secrets and variables → Actions → Variables). Chưa đặt biến thì job bị bỏ qua, và bản build macOS trong release chạy không có cache ấm (chậm hơn).
