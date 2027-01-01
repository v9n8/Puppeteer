# Changelog

<!-- Generated from src/lib/releases.json by scripts/gen-changelog.mjs. Do not edit by hand. -->

What changed in each Puppeteer release, newest first. Each line is in English, with the Vietnamese below it.

Những gì thay đổi qua từng bản Puppeteer, bản mới nhất ở trên. Mỗi dòng có tiếng Anh, tiếng Việt ở ngay bên dưới.

## 4.0.0 — 2027-01-01

### New · Mới

- Calendar has week and month views (an agenda on narrow windows), a Today panel with the next meeting and its Meet button, and quick create. You can answer invitations, hide declined events, choose which calendars show, and change a repeating event once or for the whole series.
  - Lịch có chế độ xem tuần và tháng (dạng danh sách khi cửa sổ hẹp), bảng Hôm nay với cuộc họp kế tiếp kèm nút Meet, và tạo nhanh sự kiện. Bạn trả lời được lời mời, ẩn sự kiện đã từ chối, chọn lịch nào hiện, và sửa sự kiện lặp lại cho một lần hoặc cả chuỗi.
- Each calendar event keeps its own meeting notes and can start a Session from them. Schedule runs and note Deadlines can show in the Calendar as an extra layer, and Google can be connected from the Calendar with calendar-only access.
  - Mỗi sự kiện lịch có ghi chú cuộc họp riêng và mở được Session từ đó. Lần chạy của Lịch chạy và Deadline của ghi chú có thể hiện trên Lịch như một lớp thêm, và kết nối Google ngay từ Lịch chỉ với quyền lịch.
- Schedules has a Run history tab. A schedule can run several times a day or every few hours from a set time, with a preview of the next runs, pins its account, Model and Effort, and decides what to do with slots missed while the computer was off or asleep. An option keeps the computer awake for upcoming runs.
  - Lịch chạy có tab Lịch sử chạy. Một lịch chạy được nhiều lần trong ngày hoặc vài giờ một lần tính từ một mốc giờ, có xem trước các lần chạy tới, ghim tài khoản, Model và Effort, và chọn cách xử lý lượt bị lỡ khi máy tắt hoặc ngủ. Có tuỳ chọn giữ máy không ngủ cho các lần chạy sắp tới.
- Servers: mark a server as Production so every command on it asks first, even in Bypass. The server detail has tabs for its host key (trust a changed key without a terminal), the Projects that use it (attach and detach them there) and an Activity log of the commands agents ran.
  - Máy chủ: đánh dấu một máy chủ là Production để mọi lệnh trên đó đều hỏi trước, kể cả ở chế độ Bypass. Chi tiết máy chủ có tab host key (tin cậy key mới mà không cần terminal), các Project đang dùng (gắn và gỡ ngay tại đó) và nhật ký Hoạt động ghi các lệnh Agent đã chạy.
- Remote control has its own screen in the sidebar and can be turned on in Settings › Features as a beta. It shows the pairing code, writes its activity log in plain sentences and has a Revoke all action; the relay installs with one Docker command.
  - Điều khiển từ xa có màn hình riêng trên thanh bên và bật được ở Cài đặt › Tính năng dưới dạng beta. Màn hình hiện mã ghép nối, ghi nhật ký hoạt động bằng câu dễ đọc và có thao tác Thu hồi tất cả; Relay cài được bằng một lệnh Docker.
- Side chats can be renamed, and a middle click closes a side chat tab.
  - Side chat đổi tên được, và bấm chuột giữa để đóng tab side chat.

### Improved · Cải thiện

- The config health popup lists every new issue, not only errors, grouped by Project. Later hides them for 4 hours and Ignore dismisses them; the scan runs every 5 minutes.
  - Popup sức khoẻ cấu hình liệt kê mọi vấn đề mới, không chỉ lỗi, nhóm theo Project. Để sau ẩn chúng 4 giờ, Bỏ qua thì tắt hẳn; lần quét chạy mỗi 5 phút.
- Schedules: an agent's schedule proposal is approved in one click, a schedule skipped twice in a row sends a notification, and the list shows each schedule's last result, including why a limit stopped it.
  - Lịch chạy: đề xuất lịch chạy của Agent được duyệt bằng một cú bấm, lịch bị bỏ qua hai lần liền sẽ gửi thông báo, và danh sách hiện kết quả lần chạy gần nhất, kể cả lý do bị giới hạn dừng.
- Server tests work with passphrase-protected keys, explain why a connection failed, show how old the last check is and retest stale servers. A new server is saved and tested in one step, and vps_run approvals name the server, host and risk of the command.
  - Kiểm tra máy chủ chạy được với key có passphrase, giải thích vì sao kết nối lỗi, cho biết lần kiểm tra gần nhất cách đây bao lâu và tự kiểm tra lại máy chủ đã cũ. Máy chủ mới được lưu và kiểm tra trong một bước, và yêu cầu duyệt vps_run nêu rõ máy chủ, host và mức rủi ro của lệnh.
- Calendar shows load errors, sync status and empty states, reminds you of events missed while the computer slept, emails guests only when a change matters, and its compact event editor never loses what you typed.
  - Lịch hiện lỗi tải, trạng thái đồng bộ và trạng thái trống, nhắc lại sự kiện bị lỡ khi máy ngủ, chỉ gửi mail cho khách khi thay đổi đáng báo, và trình sửa sự kiện gọn hơn, không làm mất nội dung đang gõ.
- When a Session's account must sign in again, the notice names that account, Settings › Model and Project › Model still list the Models of your other ready accounts, and a Session with no Model can pick any account that has one.
  - Khi tài khoản của Session cần đăng nhập lại, thông báo nêu đúng tài khoản đó, Cài đặt › Model và Project › Model vẫn liệt kê Model của các tài khoản khác đang sẵn sàng, và Session chưa có Model chọn được bất kỳ tài khoản nào có Model.
- When background agents are still running after a turn, the Queue waits for their results before it sends the next message, and the Send button says it will queue. Running tools and agents count their time every second.
  - Khi Agent chạy nền vẫn chạy sau một lượt, Queue chờ kết quả của chúng rồi mới gửi tin nhắn kế tiếp, và nút Gửi cho biết tin sẽ vào Queue. Tool và Agent đang chạy đếm thời gian từng giây.
- Permission windows open in a free spot, wrap into rows so each stays on its own screen, and show the agent's whole purpose as their title. Always is now a quieter button, labelled Always allow.
  - Cửa sổ xin quyền mở ở chỗ trống, xếp thành hàng để mỗi cửa sổ nằm gọn trên màn hình của nó, và lấy toàn bộ mục đích của Agent làm tiêu đề. Nút Luôn cho phép giờ kém nổi hơn để tránh bấm nhầm.
- Safer imports and logs: the Project trust dialog flags interpreter Rules, launcher chains and risky env names; a settings backup preview lists worktree scripts and MCP launch commands, and the MCP servers it adds start turned off; logs mask more kinds of secrets, including ones passed as command-line flags.
  - Nhập cấu hình và log an toàn hơn: hộp thoại tin cậy Project đánh dấu Rule gọi trình thông dịch, chuỗi lệnh khởi chạy và tên biến môi trường rủi ro; bản xem trước khi nhập sao lưu cài đặt liệt kê script Worktree và lệnh chạy MCP, và MCP server mới thêm vào ở trạng thái tắt; log che được nhiều dạng bí mật hơn, kể cả khi truyền qua cờ dòng lệnh.
- Forms and headings look the same across the app; date and time pickers say what is wrong with typed input, drag handles reorder with the keyboard, and tab lists work with arrow keys and screen readers. Backup has its own Settings section, and a long paste can be undone from its toast.
  - Form và tiêu đề đồng nhất khắp app; bộ chọn ngày giờ báo rõ nội dung gõ vào sai ở đâu, tay kéo sắp xếp được bằng bàn phím, và danh sách tab dùng được với phím mũi tên và trình đọc màn hình. Sao lưu có mục Cài đặt riêng, và một lần dán dài hoàn tác được ngay từ thông báo.

### Changed · Thay đổi

- The Inbox API (the local port the Chrome extension used) is gone, along with its settings section and the grammar check behind it.
  - Đã bỏ Inbox API (cổng cục bộ cho Chrome extension), cùng mục cài đặt và phần soát ngữ pháp đi kèm.
- Threads is gone: the Slack / Telegram / Discord thread reader, its bots, the translation queue and Settings › Channels. Read chats through each source's MCP server instead: Settings › MCP has Slack, a read-only Telegram and a new Discord preset. Rules or Skills that call slack_threads_* tools stop working.
  - Đã bỏ Threads: màn đọc thread Slack / Telegram / Discord, bot, hàng đợi dịch và Cài đặt › Kênh trao đổi. Giờ đọc chat qua MCP server của từng nguồn: Cài đặt › MCP có Slack, Telegram chỉ đọc và preset Discord mới. Rule hoặc Skill nào gọi tool slack_threads_* sẽ không còn chạy.
- vps_list and vps_run only reach the servers linked to the Session's Project; a Session with no Project sees none. Schedules, Calendar and Servers carry a Beta badge while they are being finished.
  - vps_list và vps_run chỉ thấy máy chủ gắn với Project của Session; Session không thuộc Project nào thì không thấy máy chủ nào. Lịch chạy, Lịch và Máy chủ có nhãn Beta trong lúc đang hoàn thiện.
- Side chats can no longer run Bash in the background or wake themselves later, so they stay quick answers beside the main Session.
  - Side chat không còn chạy Bash nền hay tự đánh thức về sau, để luôn là câu trả lời nhanh bên cạnh Session chính.

### Fixed · Đã sửa

- Saving a Model list no longer drops the Models of other accounts or of an account that is signed out.
  - Lưu danh sách Model không còn làm mất Model của tài khoản khác hoặc của tài khoản đang đăng xuất.
- Rewind and Fork work on turns a Fork copied from its source, and a rewind that fails leaves the Session unchanged.
  - Rewind và Fork chạy đúng trên các lượt mà Fork chép từ Session gốc, và Rewind lỗi thì Session giữ nguyên.
- A side chat waiting on background tasks shows as done and its Send retries instead of failing; a side chat that starts with only a Quote gets a title; a draft typed in another window of the same Session shows in the composer.
  - Side chat đang chờ tác vụ nền hiện là đã xong và nút Gửi tự thử lại thay vì báo lỗi; side chat mở đầu chỉ bằng một Quote cũng có tiêu đề; bản nháp gõ ở cửa sổ khác của cùng Session hiện trong ô soạn tin.
- Editing a Google Calendar event keeps its guests and reminders, and one Esc closes only the topmost layer.
  - Sửa sự kiện Google Calendar giữ nguyên khách mời và nhắc nhở, và một lần Esc chỉ đóng lớp trên cùng.
- English counts read "1 card" instead of "1 cards", Vietnamese uses one spelling for huỷ, xoá, khoá and hoá, and the app tells you when a link or file fails to open.
  - Số đếm tiếng Anh đọc đúng "1 card" thay vì "1 cards", tiếng Việt dùng một cách viết cho huỷ, xoá, khoá và hoá, và app báo khi không mở được link hoặc file.

## 3.2.0 — 2026-12-29

### New · Mới

- Before the first turn, Puppeteer checks that Claude or Codex is signed in. If not, a warning with an Open Accounts button shows before you send, and a failed turn for the same reason points you to Accounts.
  - Trước lượt đầu tiên, Puppeteer kiểm tra Claude hoặc Codex đã đăng nhập chưa. Nếu chưa, một cảnh báo kèm nút Mở Accounts hiện ra trước khi bạn gửi, và lượt lỗi vì lý do này cũng dẫn bạn tới Accounts.
- Exporting an MCP server now leaves secret values out by default and writes a file only you can read. A second menu item exports with the secret values when you need them.
  - Export MCP server giờ mặc định bỏ giá trị bí mật và ghi file chỉ bạn đọc được. Mục menu thứ hai export kèm giá trị bí mật khi bạn cần.
- You can turn on debug logging by writing a level such as debug in a log-level file next to the database; the run guide explains how. Error text sent from the app to the log now has passwords and tokens removed.
  - Bạn bật được log debug bằng cách ghi một mức như debug vào file log-level cạnh cơ sở dữ liệu; hướng dẫn chạy có giải thích. Nội dung lỗi app ghi vào log giờ được bỏ mật khẩu và Token.

### Improved · Cải thiện

- Error messages from the backend are now translated across the app, including Calendar, MCP, servers, Slack, Trash and Settings. A Google Calendar account error now says what happened and offers Reconnect only when reconnecting helps.
  - Thông báo lỗi từ backend giờ được dịch khắp app, gồm Lịch, MCP, server, Slack, Thùng rác và Cài đặt. Lỗi tài khoản Google Calendar giờ nói rõ chuyện gì xảy ra và chỉ gợi ý Kết nối lại khi việc đó giúp được.
- Easier to read and use: secondary text has higher contrast everywhere, form fields in Calendar, MCP, Servers and Schedules have labels for screen readers, and tap targets on the phone controller are larger.
  - Dễ đọc và dễ dùng hơn: chữ phụ có độ tương phản cao hơn ở mọi nơi, ô nhập ở Lịch, MCP, Servers và Lịch chạy có nhãn cho trình đọc màn hình, và vùng chạm trên trang điều khiển điện thoại to hơn.
- The usage badge shows the most limited plan window, so a blocked weekly limit is no longer hidden behind a green 5-hour window, and auto-resume waits for the reset of the window that actually stopped the run.
  - Huy hiệu usage hiện cửa sổ gói đang bị giới hạn nặng nhất, nên giới hạn tuần đã chặn không còn bị che sau cửa sổ 5 giờ màu xanh, và tự chạy tiếp chờ đúng lần reset của cửa sổ đã làm run dừng.
- Hooks: when one of your Hooks blocks a Prompt, the transcript shows its reason, and SessionStart / SessionEnd Hooks, which never run in Puppeteer Sessions, are reported as not run.
  - Hook: khi một Hook của bạn chặn Prompt, transcript hiện lý do, và Hook SessionStart / SessionEnd, vốn không bao giờ chạy trong Session Puppeteer, được báo là không chạy.
- The trust dialog for a Project now shows what the Project's Claude settings allow, and the run log says when a resume ignores Project settings.
  - Hộp thoại tin cậy của Project giờ cho thấy thiết lập Claude của Project cho phép những gì, và run log báo khi một lần resume bỏ qua thiết lập Project.
- Lighter on memory and requests: at most four idle Claude processes stay warm, and side chat turns no longer ask for a suggested next Prompt.
  - Nhẹ hơn về bộ nhớ và request: tối đa bốn process Claude rảnh được giữ ấm, và lượt side chat không còn xin Gợi ý câu hỏi tiếp theo.
- Remote Control replays fewer stale updates and serves the live log, so the phone catches up faster; Keychain prompts no longer stall it.
  - Remote Control phát lại ít cập nhật cũ hơn và đọc log đang chạy, nên điện thoại bắt kịp nhanh hơn; hộp thoại Keychain không còn làm nó đứng.
- Importing a settings backup first saves a safety backup of your current settings. If the data folder cannot be prepared at startup, a dialog explains why instead of the app closing.
  - Nhập bản sao lưu cài đặt giờ lưu trước một bản an toàn của cài đặt hiện tại. Nếu không chuẩn bị được thư mục dữ liệu lúc khởi động, một hộp thoại giải thích lý do thay vì app tự đóng.
- Schedules shows a first action when the list is empty, side chat has a retry button, the routing table shows which Engine still has cells to pick, and narrow panes fold the context number and Notes header.
  - Lịch chạy hiện thao tác đầu tiên khi danh sách trống, side chat có nút thử lại, bảng routing cho biết Engine nào còn ô cần chọn, và khung hẹp thu gọn số Context và tiêu đề Notes.

### Changed · Thay đổi

- /compact and /review sent as a Codex Steer are refused with a warning, since they cannot run inside a turn; before, the model only read the word. Codex multi-select answers are sent as a list.
  - /compact và /review gửi dưới dạng Steer cho Codex giờ bị từ chối kèm cảnh báo, vì chúng không chạy được giữa một lượt; trước đây Model chỉ đọc chữ đó. Câu trả lời chọn nhiều cho Codex được gửi dưới dạng danh sách.

### Fixed · Đã sửa

- A turn is no longer shown as failed when auto mode only skipped checks, and the Claude Context limit stays hidden until the Engine has measured it.
  - Lượt không còn bị hiện là lỗi khi chế độ auto chỉ bỏ qua bước kiểm tra, và giới hạn Context của Claude được ẩn tới khi Engine đo xong.
- On Windows, Sessions started from a terminal now show up even when the folder name is typed in different letter case, and resuming a Session in a deep folder works.
  - Trên Windows, Session mở từ terminal giờ hiện ra kể cả khi tên thư mục gõ khác hoa thường, và resume Session trong thư mục sâu hoạt động được.
- A stored usage block is cleared when /usage shows the quota was reset, a Fork's first turn records its usage, and the Calendar event editor no longer closes on a stray click outside it.
  - Trạng thái bị chặn usage đã lưu được xoá khi /usage cho thấy hạn mức đã reset, lượt đầu của Fork ghi nhận usage, và trình sửa sự kiện Lịch không còn đóng khi lỡ bấm ra ngoài.
- Rare data problems: emptying Trash while an item is being restored no longer deletes the live note, Thread or MCP server, a Session delete that fails is rolled back whole, and a Slack job that crashes no longer stays marked as running.
  - Lỗi dữ liệu hiếm gặp: dọn Thùng rác đúng lúc một mục đang được khôi phục không còn xoá mất ghi chú, Thread hay MCP server đang dùng, xoá Session thất bại được hoàn tác trọn vẹn, và job Slack bị lỗi không còn bị đánh dấu đang chạy mãi.

## 3.1.0 — 2026-12-28

### New · Mới

- Config health: a new page that scans your setup (accounts, MCP servers, Models, response styles) and flags what is broken. A badge in the sidebar shows the count, and many problems have a one-click fix.
  - Sức khoẻ cấu hình: trang mới quét thiết lập của bạn (tài khoản, MCP server, Model, response style) và báo mục nào đang hỏng. Huy hiệu ở thanh bên cho biết số lượng, và nhiều lỗi sửa được bằng một cú bấm.
- Trash now also holds deleted notes, Threads, schedules, MCP servers, VPS servers, response styles, Session flags and removed Project repos. The Trash screen has a tab for each kind, and you can restore from it.
  - Thùng rác giờ còn giữ cả ghi chú, Thread, lịch chạy, MCP server, VPS server, response style, Session flag và repo của Project đã gỡ. Màn hình Thùng rác có một tab cho mỗi loại, và bạn khôi phục được từ đó.
- Before you delete an account, an MCP server or a response style, or save a Model list, a dialog shows what will change (Projects, Sessions, schedules). It warns you if something changed since the preview.
  - Trước khi xoá một tài khoản, MCP server hay response style, hoặc lưu danh sách Model, một hộp thoại cho bạn xem điều gì sẽ đổi (Project, Session, lịch chạy). Hộp thoại cảnh báo nếu có gì đổi kể từ lúc xem trước.
- Settings has a switch, "Block my own hooks in Claude sessions": turn it off to let the command Hooks in your own user settings run in Claude Sessions, as in the plain CLI. The Hooks off chip now opens a popup that explains what is off and links to that setting.
  - Cài đặt có công tắc "Chặn hook của tôi trong session Claude": tắt nó đi để Hook dạng command trong thiết lập người dùng của bạn chạy trong Session Claude như ở CLI thường. Chip Hooks off giờ mở một popup giải thích mục nào đang tắt và dẫn tới thiết lập đó.
- Settings has a switch to turn off the Suggested next prompt, so each turn no longer costs one more small request.
  - Cài đặt có công tắc tắt Gợi ý câu hỏi tiếp theo, để mỗi lượt không tốn thêm một request nhỏ.
- PR Inbox has an All tab, refreshes when you open it, and lets you hide a single PR and bring it back. A Hide bots toggle skips bot PRs, and section counts are named.
  - PR Inbox có thêm tab Tất cả, tự làm mới khi mở, và cho ẩn riêng một PR rồi khôi phục lại. Công tắc Ẩn bot bỏ qua PR của bot, và số đếm của từng mục đã có tên.

### Improved · Cải thiện

- The routing table is split by engine, with a Default and a Minimum Model and Effort for each task kind. The Codex minimum is set per row and shows in history. The page has tabs for configuration, performance and history.
  - Bảng routing được tách theo Engine, mỗi loại tác vụ có Model và Effort Mặc định và Tối thiểu. Mức tối thiểu của Codex đặt riêng cho từng dòng và hiện trong lịch sử. Trang có các tab cấu hình, hiệu năng và lịch sử.
- Side chat: Quote to main session sends an answer to the main Prompt, you can quote inside the Side chat itself, quote cards show on sent messages, and the notes popover opens before you ask.
  - Side chat: Quote vào Session chính đưa câu trả lời sang Prompt chính, bạn có thể Quote ngay trong Side chat, thẻ Quote hiện trên tin đã gửi, và popover ghi chú mở ra trước khi bạn hỏi.
- The Model list now comes from the CLI scan only. A working Model is no longer hidden after a timeout or rate limit.
  - Danh sách Model giờ chỉ lấy từ lần quét của CLI. Model đang dùng được không còn bị ẩn sau khi hết thời gian chờ hoặc bị giới hạn tốc độ.
- When a Session asks for an Effort its Engine or Model does not take, it is lowered to the nearest level and the log says so. Models the CLI dropped are replaced in Sessions and Project defaults.
  - Khi một Session xin Effort mà Engine hoặc Model không hỗ trợ, mức đó được hạ xuống mức gần nhất và log ghi rõ. Model mà CLI đã bỏ được thay trong Session và mặc định của Project.
- Deleting the default account hands the default to a ready account and tells you. An account is marked signed out when a run fails to authenticate, and a Project whose account link is gone follows the default.
  - Xoá tài khoản mặc định giờ chuyển mặc định sang một tài khoản sẵn sàng và báo cho bạn. Tài khoản được đánh dấu đã đăng xuất khi một lượt chạy lỗi xác thực, và Project mất liên kết tài khoản sẽ theo tài khoản mặc định.
- Keyboard and screen readers work better: close workspace tabs from the keyboard, open transcript file links with a key, hover-only buttons show on focus and touch, and secondary text has more contrast. Settings rows, count pills and tool rows have clear labels.
  - Bàn phím và trình đọc màn hình dùng tốt hơn: đóng tab workspace bằng phím, mở link file trong Transcript bằng phím, nút chỉ hiện khi rê chuột giờ cũng hiện khi focus và chạm, và chữ phụ có độ tương phản cao hơn. Các dòng Cài đặt, số đếm và dòng tool có nhãn rõ ràng.
- Error toasts stay until you read them and pause while you hover. Many errors now show in your language, starting with Settings and the file tree.
  - Toast báo lỗi giữ nguyên cho tới khi bạn đọc và dừng khi rê chuột vào. Nhiều lỗi giờ hiện bằng ngôn ngữ của bạn, bắt đầu từ Cài đặt và cây file.
- With no tab open, the Session entry in the sidebar opens the last Project's Session. If the app cannot open its database at startup, it now shows a dialog with the reason and the log folder instead of closing silently.
  - Khi chưa mở tab nào, mục Session ở thanh bên mở Session của Project gần nhất. Nếu app không mở được cơ sở dữ liệu lúc khởi động, giờ có hộp thoại nêu lý do và thư mục log thay vì tự đóng không báo.
- The live transcript scrolls and updates faster, and long Sessions and the Running table use less work. A backup of your data is taken before the app applies a database update.
  - Transcript trực tiếp cuộn và cập nhật mượt hơn, các Session dài và bảng Running tốn ít việc hơn. App sao lưu dữ liệu trước khi áp dụng một bản cập nhật cơ sở dữ liệu.

### Changed · Thay đổi

- A Project's own Claude settings (.claude/settings.json) now run only after you approve them once. If the file changes, you are asked again.
  - Cài đặt Claude riêng của Project (.claude/settings.json) giờ chỉ chạy sau khi bạn duyệt một lần. Nếu file đổi, bạn sẽ được hỏi lại.
- Previewed HTML files now open without scripts. Press Run scripts to allow them for that file.
  - File HTML xem trước giờ mở không có script. Bấm Chạy script để cho phép script cho riêng file đó.
- Runs of a Project in the Trash or with a missing folder are refused with a clear message. A schedule that fails three times in a row switches itself off and shows the reason.
  - Lượt chạy của Project nằm trong Thùng rác hoặc mất thư mục giờ bị từ chối kèm thông báo rõ ràng. Lịch chạy lỗi ba lần liên tiếp tự tắt và hiện lý do.
- With several Git or cloud accounts and no default, a run no longer picks one silently: it uses the default or the only enabled account, or asks you to choose.
  - Khi có nhiều tài khoản Git hoặc cloud mà không có mặc định, lượt chạy không còn tự chọn ngầm: nó dùng tài khoản mặc định hoặc tài khoản duy nhất đang bật, hoặc yêu cầu bạn chọn.

### Fixed · Đã sửa

- A Session whose Engine stops mid-turn without an answer now ends as failed, not done. Codex sub-agent errors show as warnings, Codex /review and permission mode are reported correctly, and Codex overload retries work.
  - Session có Engine dừng giữa lượt mà không có câu trả lời giờ kết thúc ở trạng thái lỗi, không còn là xong. Lỗi sub-agent của Codex hiện như cảnh báo, /review và chế độ quyền của Codex được báo đúng, và việc thử lại khi Codex quá tải hoạt động đúng.
- Usage and quota numbers are more accurate: Forked and Rewound Claude Sessions no longer count history twice, a quota reset is picked up right away, and Codex usage checks no longer run inside Project folders.
  - Số liệu usage và quota chính xác hơn: Session Claude đã Fork hoặc Rewind không còn đếm lịch sử hai lần, việc quota được reset được nhận ngay, và kiểm tra usage của Codex không còn chạy trong thư mục Project.
- Remote and Controller are steadier: replays no longer skip or reorder lines, the phone gets late updates after a reconnect, and the phone inbox separates Always allow from Allow.
  - Remote và Controller ổn định hơn: phần phát lại không còn bỏ sót hay đảo dòng, điện thoại nhận được cập nhật đến muộn sau khi kết nối lại, và hộp thư trên điện thoại tách Luôn cho phép khỏi Cho phép.
- Stopping Sessions and timed-out checks now ends their whole process group, and leftovers from a cut login, a cancelled worker or a quit are cleaned up. A cancelled worker's unsaved work is kept at startup.
  - Dừng Session và các lần kiểm tra quá thời gian giờ kết thúc cả nhóm tiến trình, và phần còn sót từ lần đăng nhập bị ngắt, worker bị huỷ hay lúc thoát app được dọn sạch. Việc chưa lưu của worker bị huỷ được giữ lại khi khởi động.
- Storage cleanup is safer and more honest: it only removes files the app wrote, sizes links correctly, trims old audit rows, and the labels say what is removed.
  - Dọn dẹp Dung lượng an toàn và rõ ràng hơn: chỉ xoá file do app tạo, tính đúng kích thước của link, dọn bớt các dòng audit cũ, và nhãn nói rõ mục nào bị xoá.
- Secrets are hidden in more places: PEM keys, JSON-escaped values, hook warnings, Translate errors and usage errors. The editor refuses to save outside a real Project folder, and dependency advisories are patched.
  - Thông tin bí mật được ẩn ở nhiều chỗ hơn: khoá PEM, giá trị JSON được escape, cảnh báo của Hook, lỗi Translate và lỗi usage. Trình soạn thảo từ chối lưu ra ngoài thư mục Project thật, và các cảnh báo bảo mật của thư viện đã được vá.

## 3.0.0 — 2026-12-25

### New · Mới

- Side chat: ask quick questions beside a Session without touching its conversation. It has its own Model, Effort and account, several tabs or its own window, and you can reference its answers in the main Prompt. /btw goes there too.
  - Side chat: hỏi nhanh bên cạnh một Session mà không đụng tới cuộc trò chuyện chính. Side chat có Model, Effort và tài khoản riêng, mở được nhiều tab hoặc cửa sổ riêng, và câu trả lời có thể được tham chiếu vào Prompt chính. /btw cũng gửi vào đây.
- PR Inbox has a My PRs tab and a GitHub Mentions screen. PRs show size, CI and review decision, get flagged on new commits, and their Session is set to Done once merged.
  - PR Inbox có thêm tab PR của tôi và màn hình GitHub Mentions. PR hiện kích thước, CI và kết quả review, được đánh dấu khi có commit mới, và Session của PR tự chuyển sang Xong khi PR được merge.
- Mention a PR with # or another Session with @ in the Prompt box, or drag Sessions from History into it as context.
  - Nhắc tới PR bằng # hoặc Session khác bằng @ trong ô Prompt, hoặc kéo Session từ Lịch sử vào làm Context.
- The Changed files tab shows git diffs with find, and you can comment on diff lines as Quotes.
  - Tab File đã đổi hiện git diff có tìm kiếm, và bạn có thể bình luận trên từng dòng diff dưới dạng Quote.
- Threads (formerly Slack) also reads Telegram (JSON export or your own bot) and Discord threads, set up in Settings › Channels. Translation is now optional.
  - Threads (trước là Slack) giờ đọc được cả Thread Telegram (file xuất JSON hoặc bot của bạn) và Discord, cài đặt trong Cài đặt › Kênh trao đổi. Dịch giờ là tuỳ chọn.
- The file viewer opens SQLite files read-only, previews Office and iWork files with Quick Look on macOS, pages through large text files with Tail, and detects the text encoding.
  - Trình xem file mở được file SQLite ở chế độ chỉ đọc, xem trước file Office và iWork bằng Quick Look trên macOS, xem file text lớn theo trang có nút Tail, và tự nhận bảng mã.
- Automatic backups go to a folder you choose and keep the newest ones. Before importing, preview each item and untick what you don't want. Backups also carry AWS SSO profiles and move between Windows and macOS / Linux.
  - Sao lưu tự động ghi vào thư mục bạn chọn và giữ các bản mới nhất. Trước khi nhập, bạn xem trước từng mục và bỏ chọn mục không cần. Bản sao lưu cũng mang theo profile AWS SSO và dùng được giữa Windows và macOS / Linux.
- Stats has a Sessions tab: see how much space each Session takes, pick some, and move them to the Trash.
  - Stats có tab Session: xem mỗi Session chiếm bao nhiêu dung lượng, chọn rồi chuyển vào Thùng rác.
- Settings shows the routing table, where you can edit and reset it. Models you turn off are kept out of routing, workers, retries, sub-agents, translation and fallback, and a library Agent that names one gets a warning.
  - Cài đặt hiện bảng routing, sửa và đặt lại được. Model đã tắt không còn được dùng cho routing, Worker, thử lại, sub-agent, dịch và Model dự phòng, và Agent trong thư viện chỉ định Model đã tắt sẽ có cảnh báo.
- Zen mode hides tool calls and thinking so only the answer shows. Screen readers announce run status, and dialogs, menus, lists and the file tree work from the keyboard.
  - Chế độ Zen ẩn tool call và phần suy nghĩ, chỉ để lại câu trả lời. Trình đọc màn hình thông báo trạng thái chạy, và hộp thoại, menu, danh sách, cây thư mục dùng được hoàn toàn bằng bàn phím.
- Cmd/Ctrl+Enter sends and opens the Session that has waited unread the longest. Pin, protect, flag, read state and delete show an Undo toast.
  - Cmd/Ctrl+Enter gửi rồi mở Session chưa đọc lâu nhất. Ghim, bảo vệ, flag, trạng thái đã đọc và xoá đều có thông báo kèm nút Hoàn tác.
- Pause desktop notifications for 1 hour, 3 hours or until tomorrow morning; permission prompts still come through. The phone is only notified while you are away from the computer.
  - Tạm dừng thông báo trên máy 1 giờ, 3 giờ hoặc tới sáng mai; yêu cầu cấp quyền vẫn hiện. Điện thoại chỉ nhận thông báo khi bạn không ngồi ở máy.
- Over the budget, a message can be scheduled with Send at: it waits in the Queue and goes out when the quota resets.
  - Khi vượt ngân sách, tin nhắn có thể hẹn bằng Gửi lúc: nó chờ trong Queue và tự gửi khi quota được đặt lại.
- An HTML block in an answer has a Render button that shows the page right under it, isolated from the app and your files.
  - Khối HTML trong câu trả lời có nút Render để hiện trang ngay bên dưới, tách biệt khỏi app và file của bạn.
- Projects can run Setup and Cleanup commands in Conductor worker Worktrees.
  - Project có thể chạy lệnh Setup và Cleanup trong Worktree của Worker Conductor.
- claude.ai connectors can be set to read-only, so a Session reads Slack, Gmail or Drive without sending, editing or deleting.
  - Connector claude.ai có thể đặt chỉ đọc, để Session đọc Slack, Gmail hay Drive mà không gửi, sửa hay xoá.
- Commits, pushes, PRs and comments made by Sessions no longer carry AI traces such as co-author lines (on by default, can be turned off).
  - Commit, push, PR và bình luận do Session tạo không còn dấu vết AI như dòng co-author (bật mặc định, tắt được).
- A secret note can have a public deadline reminder that fires on time even while the vault is locked. Reminder options now sit on the Notes button.
  - Ghi chú bí mật có thể bật nhắc Deadline công khai, nhắc đúng giờ kể cả khi kho bí mật đang khoá. Tuỳ chọn nhắc giờ nằm ngay trên nút Ghi chú.
- Optionally keep the computer awake while Remote Control is on. Codex questions show as a card you can answer.
  - Có thể giữ máy không ngủ khi Remote Control đang bật. Câu hỏi của Codex hiện thành thẻ để bạn trả lời.

### Improved · Cải thiện

- Every composer shares one Model picker that uses each Model's display name, and you can change the Model while a turn runs.
  - Mọi ô soạn tin dùng chung một bộ chọn Model, hiện tên hiển thị của Model, và bạn đổi được Model khi một lượt đang chạy.
- Deleting a Claude or Codex account signs it out and removes its folder, and an account in use cannot be deleted. Accounts are balanced by spare quota across all windows, and Claude login works without an installed CLI.
  - Xoá tài khoản Claude hoặc Codex giờ đăng xuất và xoá thư mục của nó, và không xoá được tài khoản đang dùng. Tài khoản được cân theo quota còn dư trên mọi cửa sổ, và đăng nhập Claude được cả khi máy chưa cài CLI.
- Failed turns say what went wrong in plain words, and stopped turns show as one quiet line.
  - Lượt lỗi nói rõ lỗi gì bằng lời dễ hiểu, và lượt bị dừng chỉ hiện một dòng nhẹ.
- When something is off in Features, its error, card or search result offers a Turn on button, and Settings search finds every feature switch.
  - Khi một tính năng đang tắt, thông báo lỗi, thẻ hoặc kết quả tìm kiếm có nút Bật trong Tính năng, và ô tìm trong Cài đặt tìm được mọi công tắc tính năng.
- Live output stops following as soon as you scroll up, Sessions open at the latest output, and finished parts of a streaming answer stay in place. The running Prompt has copy, fullscreen and bookmark.
  - Kết quả đang chạy ngừng cuộn theo ngay khi bạn cuộn lên, Session mở ở kết quả mới nhất, và phần đã xong của câu trả lời đang stream đứng yên. Prompt đang chạy có nút sao chép, toàn màn hình và bookmark.
- Quotes in the composer jump to their source, even outside the loaded history. Fullscreen views have find and a steps toggle.
  - Quote trong ô soạn tin có nút nhảy tới nguồn, kể cả khi nguồn nằm ngoài phần lịch sử đã tải. Chế độ toàn màn hình có tìm kiếm và nút ẩn/hiện các bước.
- Session search matches run and Session ids. The Session list and side chat resize by dragging, and the tab-bar tools moved into the Session header.
  - Tìm Session khớp cả id run và id Session. Danh sách Session và Side chat kéo để đổi kích thước được, và các công cụ trên thanh tab chuyển vào đầu Session.
- Context usage is more accurate for Opus and Sonnet 5 and for Sessions synced from the Claude and Codex CLI.
  - Mức dùng Context chính xác hơn cho Opus, Sonnet 5 và cho Session đồng bộ từ CLI Claude và Codex.
- The app opens screens on demand, pauses background checks while hidden, and handles long logs and large diffs faster.
  - App chỉ tải màn hình khi cần, tạm dừng kiểm tra nền khi bị ẩn, và xử lý log dài, diff lớn nhanh hơn.
- macOS ships one app per chip (Apple silicon or Intel), and permissions you grant now survive updates.
  - Trên macOS có bản riêng cho từng loại chip (Apple silicon hoặc Intel), và quyền bạn đã cấp giờ được giữ sau khi cập nhật.

### Changed · Thay đổi

- Remote Desktop and File Transfer have been removed. Remote Control from the phone or the web is unchanged.
  - Remote Desktop và Truyền file đã được bỏ. Remote Control từ điện thoại hoặc web vẫn như cũ.
- A Session keeps the Engine it started on: switching a running Session to the other Engine has been removed.
  - Session giữ Engine lúc bắt đầu: tính năng chuyển Session đang chạy sang Engine khác đã được bỏ.
- Sessions synced from the CLI must be forked before you send to them; Puppeteer offers to fork from the last finished turn. A Session the CLI continues in new files stays one entry in History.
  - Session đồng bộ từ CLI phải Fork trước khi gửi; Puppeteer đề nghị Fork từ lượt đã xong gần nhất. Session mà CLI viết tiếp sang file mới vẫn là một mục trong Lịch sử.
- The Session menu no longer re-fetches PR or issue content. A Quote now needs a note, and saving one without asks first.
  - Menu Session không còn mục lấy lại nội dung PR hay Issue. Quote giờ cần có ghi chú, và lưu Quote không có ghi chú sẽ được hỏi lại.
- Fonts: Arial and Times New Roman replace the custom font name, and IBM Plex Sans is gone. Stats charts and the Skill editor follow your font.
  - Phông chữ: Arial và Times New Roman thay cho ô nhập tên phông tuỳ chỉnh, và bỏ IBM Plex Sans. Biểu đồ Stats và trình sửa Skill theo phông bạn chọn.
- Terminal-only Claude commands are hidden from the / list, and /model and /effort open Run options instead of being sent to the CLI.
  - Các lệnh Claude chỉ dùng trong terminal được ẩn khỏi danh sách /, và /model, /effort mở Tuỳ chọn chạy thay vì gửi cho CLI.
- Searches apply one second after you stop typing, or at once on Enter. Web links always open in your default browser.
  - Ô tìm kiếm áp dụng một giây sau khi bạn ngừng gõ, hoặc ngay khi nhấn Enter. Link web luôn mở bằng trình duyệt mặc định.

### Fixed · Đã sửa

- A stalled GitHub request no longer hangs the PR Inbox, a review that never started counts as not reviewed, and Stop works while a run is still launching.
  - Request GitHub bị treo không còn làm treo PR Inbox, review chưa từng chạy được tính là chưa review, và nút Dừng hoạt động cả khi run đang khởi động.
- The Controller reopens the on-screen run after reconnecting and keeps live events that arrive while history loads.
  - Controller mở lại run đang xem sau khi kết nối lại, và giữ các sự kiện mới đến trong lúc đang tải lịch sử.
- Drafts in different windows no longer overwrite each other, Copy all works on local command output, and debug lines no longer show in the chat.
  - Bản nháp ở các cửa sổ khác nhau không còn ghi đè nhau, Sao chép tất cả hoạt động với kết quả lệnh cục bộ, và dòng debug không còn hiện trong khung chat.

## 2.7.0 — 2026-12-21

### New · Mới

- Each prompt in the chat now shows when it was sent and how long the answer took, both live and in History. Hover to see the full date and time.
  - Mỗi Prompt trong khung chat giờ hiện giờ gửi và thời gian trả lời, cả khi đang chạy lẫn trong Lịch sử. Rê chuột để xem đầy đủ ngày giờ.
- Sessions synced from the Claude / Codex CLI or app now have a mark before their title in History.
  - Session đồng bộ từ CLI hoặc app Claude / Codex giờ có biểu tượng trước tên trong Lịch sử.

### Improved · Cải thiện

- Messages in a Session's Queue are now sent as soon as the turn ends, even when that Session isn't open on screen.
  - Tin nhắn trong Queue của một Session giờ được gửi ngay khi lượt kết thúc, kể cả khi Session đó không mở trên màn hình.
- Translating a selection inside a Session now uses that Session's engine and account.
  - Dịch đoạn chọn trong một Session giờ dùng đúng Engine và tài khoản của Session đó.

### Fixed · Đã sửa

- A translation no longer shows the engine's quota-limit message as its result; it retries on the other engine instead.
  - Bản dịch không còn hiện thông báo hết quota của Engine như kết quả dịch; nó tự thử lại bằng Engine còn lại.
- Skills, agents and rules deleted from the shared Codex folder no longer linger in each Codex account.
  - Skill, Agent và Rule đã xoá khỏi thư mục Codex chung không còn sót lại trong từng tài khoản Codex.

## 2.6.1 — 2026-12-20

### Improved · Cải thiện

- History and Archived Sessions are now two tabs, with the flag filter fixed at the right. The filter applies to both tabs, and each tab counts only the Sessions it lists.
  - Lịch sử và Session đã lưu trữ giờ là hai tab, bộ lọc flag nằm cố định ở bên phải. Bộ lọc áp dụng cho cả hai tab, và mỗi tab chỉ đếm những Session nó đang hiện.
- The Vietnamese interface no longer shows English words left untranslated across many screens.
  - Giao diện tiếng Việt đã dịch nốt các từ tiếng Anh còn sót ở nhiều màn hình.

### Changed · Thay đổi

- The Unread filter and "Mark all as read" are gone; unread Sessions are tinted in the list instead. The re-sort button is gone too: Sync now also re-sorts History by last activity.
  - Bộ lọc Chưa đọc và nút "Đánh dấu tất cả đã đọc" đã được bỏ; Session chưa đọc giờ được tô màu ngay trong danh sách. Nút sắp xếp lại cũng bỏ: nút Đồng bộ giờ sắp xếp lại luôn Lịch sử theo hoạt động gần nhất.

## 2.6.0 — 2026-12-19

### Improved · Cải thiện

- A Conductor is no longer woken each time an idle worker ends its turn: the worker's card shows right away and the report waits for the Conductor's next turn.
  - Conductor không còn bị đánh thức mỗi lần một worker đang rảnh kết thúc lượt: thẻ của worker hiện ngay, còn phần báo cáo chờ lượt kế tiếp của Conductor.
- A Conductor can refer to a worker by the first 8 characters of its id, and gets a hint when the id is wrong instead of a plain refusal.
  - Conductor có thể gọi một worker bằng 8 ký tự đầu của id, và nhận gợi ý khi gõ sai id thay vì chỉ bị từ chối.

### Changed · Thay đổi

- Rewind now only takes the conversation back and never changes files in your folder. Turns no longer copy changed files in the background, and the old snapshot folder is removed once to free disk space.
  - Rewind giờ chỉ đưa cuộc trò chuyện quay về, không bao giờ sửa file trong thư mục của bạn. Mỗi lượt không còn ngầm sao chép các file đã đổi, và thư mục snapshot cũ được xoá một lần để giải phóng ổ đĩa.

### Fixed · Đã sửa

- A Conductor's result cards stay in the Session after its log is re-synced, instead of disappearing for good.
  - Thẻ kết quả của Conductor vẫn còn trong Session sau khi log được đồng bộ lại, không còn biến mất vĩnh viễn.
- A worker whose start was refused is no longer reported again with an empty card on every later wake.
  - Worker bị từ chối khởi động không còn bị báo lại kèm thẻ rỗng ở mỗi lần Conductor thức dậy sau đó.

## 2.5.1 — 2026-12-18

### Improved · Cải thiện

- While an update downloads, the dialog title stays still and the percent shows above the progress bar.
  - Khi đang tải bản cập nhật, tiêu đề hộp thoại không còn nhảy số liên tục; phần trăm hiện ngay trên thanh tiến trình.

### Fixed · Đã sửa

- The chips under the composer stay fully shown whenever the toolbar row has room, instead of folding on narrow panes while a Session runs and staying folded afterwards.
  - Các chip dưới ô soạn luôn hiện đầy đủ khi thanh công cụ còn chỗ, không còn bị thu gọn trên khung hẹp lúc Session đang chạy rồi kẹt ở trạng thái thu gọn.

## 2.5.0 — 2026-12-18

### New · Mới

- A Session that starts with a slash Command now gets a short name written by AI after its first turn, instead of keeping the command as its title. It runs on the Session's own Model and account, and a name you set yourself always wins.
  - Session mở đầu bằng slash Command giờ được AI đặt một cái tên ngắn sau lượt đầu, thay vì giữ nguyên câu lệnh làm tiêu đề. Việc đặt tên chạy trên chính Model và tài khoản của Session, và tên bạn tự đặt luôn được giữ.

### Fixed · Đã sửa

- The Context meter of a Claude Session shows the real window size as soon as a turn ends, without reloading.
  - Thanh Context của Session Claude hiện đúng kích thước cửa sổ ngay khi lượt kết thúc, không cần tải lại.
- On macOS, the app reopened after an update comes to the front instead of opening behind other windows.
  - Trên macOS, app mở lại sau khi cập nhật hiện lên trên cùng, không còn nằm khuất sau cửa sổ khác.

## 2.4.1 — 2026-12-17

### Fixed · Đã sửa

- In a new Session, typing `/` lists the Skills and Commands on disk right away, including ones added since the last Session started.
  - Ở Session mới, gõ `/` là thấy ngay Skill và Command có trên máy, kể cả những cái mới thêm từ lần Session trước khởi động.

## 2.4.0 — 2026-12-16

### New · Mới

- When a new version is ready, one dialog offers Update now, Remind me later or Skip this version, with the notes of that version. On Windows the update waits until you choose Install and reopen; on macOS and Linux you choose when to restart.
  - Khi có phiên bản mới, một hộp thoại cho bạn chọn Cập nhật luôn, Nhắc lại sau hoặc Bỏ qua phiên bản này, kèm ghi chú của phiên bản đó. Trên Windows, bản cập nhật chờ đến khi bạn chọn Cài đặt và mở lại; trên macOS và Linux, bạn chọn lúc khởi động lại.
- Settings › Routing shows the cost per accepted result for each kind of work and tier, including rework rounds, so you can see which Model is really cheaper.
  - Cài đặt › Định tuyến model hiện chi phí trên mỗi kết quả được chấp nhận theo loại việc và tầng, tính cả các vòng làm lại, để bạn thấy Model nào thực sự rẻ hơn.
- Rate a sub-agent or worker result with thumbs up or down. Routing trusts your rating above every other signal.
  - Bạn có thể đánh giá kết quả của sub-agent hoặc worker bằng nút thích / không thích. Định tuyến model coi đánh giá của bạn là tín hiệu quan trọng nhất.
- Routing also learns from Codex workers and sub-agents and keeps its own Codex tiers.
  - Định tuyến model cũng học từ worker và sub-agent chạy Codex, với các tầng riêng cho Codex.
- Codex Sessions can use GitHub through Puppeteer's credentials even when the Codex sandbox blocks network access.
  - Session Codex có thể dùng GitHub qua thông tin đăng nhập của Puppeteer, kể cả khi sandbox của Codex chặn mạng.

### Improved · Cải thiện

- The Context meter shows how full the window really is: Codex no longer jumps to 100% on long turns, and Claude uses the window size it reports, also after compaction.
  - Thanh Context hiện đúng mức đã dùng: Codex không còn nhảy lên 100% ở lượt dài, còn Claude dùng kích thước cửa sổ do chính nó báo, kể cả sau khi nén.
- The account menu lists every account of the Session's Engine and explains why an account cannot run the chosen Model. Each Engine group in the Model menu stars its own default.
  - Menu tài khoản liệt kê mọi tài khoản của Engine trong Session và giải thích vì sao một tài khoản không chạy được Model đã chọn. Mỗi nhóm Engine trong menu Model đánh dấu sao Model mặc định của riêng nhóm đó.
- Adding a Google account is clearer: a duplicate label is refused before the browser opens, Google's reason is shown when sign-in or Validate fails, errors appear on the account row, and the new account opens in Connections.
  - Thêm tài khoản Google rõ ràng hơn: nhãn trùng bị từ chối trước khi mở trình duyệt, lý do của Google được hiện khi đăng nhập hoặc Validate lỗi, lỗi hiện ngay trên dòng tài khoản, và tài khoản mới được mở trong Kết nối.
- Codex Sessions take their title from the name Codex gives the thread.
  - Session Codex lấy tiêu đề theo tên mà Codex đặt cho thread.

### Changed · Thay đổi

- Closing the main window now hides it instead of quitting, so running work keeps going. Quit from the app or tray menu. On Windows and Linux, the title-bar close and Alt+F4 quit the app, and Ctrl+W closes the focused window.
  - Đóng cửa sổ chính giờ chỉ ẩn cửa sổ, không thoát app, nên việc đang chạy vẫn tiếp tục. Muốn thoát, dùng menu của app hoặc khay hệ thống. Trên Windows và Linux, nút đóng trên thanh tiêu đề và Alt+F4 thoát app, còn Ctrl+W đóng cửa sổ đang chọn.
- Routing keeps writing, review and planning work at Opus medium or above, and moves a Claude tier down only on checked, reworked or rated results that also show a lower cost.
  - Định tuyến model giữ việc viết code, review và lập kế hoạch ở mức Opus medium trở lên, và chỉ hạ tầng Claude khi có kết quả đã được kiểm tra, làm lại hoặc đánh giá, đồng thời cho thấy chi phí thấp hơn.

### Fixed · Đã sửa

- Unsaved edits in Settings and Secret notes are asked about before a window closes or the app quits.
  - Thay đổi chưa lưu trong Cài đặt và Secret notes được hỏi trước khi đóng cửa sổ hoặc thoát app.
- A Steer keeps the source links of its Quotes.
  - Steer giữ liên kết tới nguồn của các Quote.
- A slash command waits for a new Model pick when the saved Model is no longer offered, instead of failing later.
  - Command dạng `/` chờ bạn chọn Model mới khi Model đã lưu không còn được cung cấp, thay vì lỗi giữa chừng.
- Azure account labels that differ only in letter case are refused, also when importing a backup. The Claude window keeps its Model after a Remote Control reconnect.
  - Nhãn tài khoản Azure chỉ khác chữ hoa / chữ thường bị từ chối, kể cả khi nhập bản sao lưu. Cửa sổ Claude giữ Model sau khi Remote Control kết nối lại.

## 2.3.0 — 2026-12-13

### New · Mới

- Library now has separate Claude and Codex views in both Global and Project. In the Codex view you can edit Skills, Prompts and Agents, and see which Hooks and plugins are configured.
  - Library có màn hình riêng cho Claude và Codex ở cả Global và Project. Trong màn hình Codex, bạn có thể sửa Skill, Prompt và Agent, đồng thời xem Hook và plugin đã cấu hình.
- Import compatible Claude Skills, Agents, Commands and Hooks into Codex from Library. Imported Commands run as `/name`, and the import skips existing names by default.
  - Nhập Skill, Agent, Command và Hook tương thích từ Claude sang Codex trong Library. Bạn có thể chạy Command đã nhập bằng `/name`. Mặc định, Library bỏ qua mục trùng tên.

### Improved · Cải thiện

- Codex accounts added in Puppeteer can share global Skills, Prompts and settings while keeping their own entries.
  - Các tài khoản Codex thêm trong Puppeteer có thể dùng chung Skill, Prompt và cài đặt Global, đồng thời giữ các mục riêng của từng tài khoản.
- Model pickers show the verified list for the selected account, even when a sign-in check is temporarily unavailable. Settings also groups Engine and Model defaults separately from other Session defaults.
  - Bộ chọn Model hiện danh sách đã xác nhận cho tài khoản đang chọn, kể cả khi tạm thời chưa kiểm tra được đăng nhập. Cài đặt cũng tách nhóm Engine và Model mặc định khỏi các mặc định khác của Session.
- If Claude Code or Codex CLI is missing or installed incorrectly, Puppeteer explains what to fix. You can retry without restarting the app.
  - Khi Claude Code hoặc Codex CLI chưa được cài hoặc có lỗi cài đặt, Puppeteer chỉ rõ cách xử lý. Bạn có thể thử lại ngay trong app.

### Changed · Thay đổi

- The Codex picker lists accounts added in Puppeteer. The first account you add becomes the default. If you remove it, the oldest remaining account takes its place.
  - Bộ chọn Codex liệt kê các tài khoản đã thêm trong Puppeteer. Tài khoản đầu tiên bạn thêm sẽ là mặc định. Nếu bạn xóa tài khoản mặc định, tài khoản được thêm sớm nhất trong số còn lại sẽ thay thế.
- You can change Engine until a Session starts successfully. After that, the Session keeps its Engine.
  - Bạn có thể đổi Engine cho đến khi Session khởi động thành công. Sau đó, Session giữ Engine đã dùng.

### Fixed · Đã sửa

- New Sessions start with their Project defaults and keep any Model or account you pick before sending the first message.
  - Session mới dùng mặc định của Project và giữ Model hoặc tài khoản bạn chọn trước khi gửi tin nhắn đầu tiên.
- Sessions imported from recent Codex CLI versions show prompts, replies, reasoning summaries and commands again. File patches appear as Edit cards.
  - Session nhập từ các bản Codex CLI gần đây hiển thị lại Prompt, câu trả lời, phần tóm tắt suy luận và lệnh đã chạy. Thay đổi file hiện trong thẻ Edit.
- A Codex CLI Session can appear in Puppeteer while an unrelated Claude Session is still running in the same Project.
  - Session Codex CLI có thể xuất hiện trong Puppeteer ngay khi một Session Claude khác vẫn đang chạy trong cùng Project.

## 2.2.0 — 2026-12-11

### New · Mới

- Claude model pickers list the models your Claude CLI offers. Settings › Model reads that list without spending a request, and the phone's remote controller gets it too.
  - Chỗ chọn model Claude liệt kê đúng các model mà Claude CLI đưa ra. Settings › Model đọc danh sách này mà không tốn lượt hỏi, và controller từ xa trên điện thoại cũng nhận được.

### Improved · Cải thiện

- Checking whether an account can use a model is now its own action, per model or for every model that is on, and Settings › Model shows Turned off apart from Not usable.
  - Kiểm tra tài khoản có dùng được model hay không giờ là thao tác riêng, cho từng model hoặc mọi model đang bật, và Settings › Model tách Đang tắt khỏi Không dùng được.
- Codex commands show their output live in their card while they run.
  - Lệnh của Codex hiện output trực tiếp trong thẻ trong lúc chạy.
- Claude Sessions keep their process ready between messages more often, so the next message starts faster.
  - Session Claude giữ tiến trình sẵn sàng giữa các tin nhắn thường xuyên hơn, nên tin nhắn kế tiếp bắt đầu nhanh hơn.

### Changed · Thay đổi

- Agents must ask before AWS reads that print a secret, such as passwords, client secrets, environment variables or instance user data.
  - Agent phải hỏi trước khi đọc AWS có in ra secret, như mật khẩu, client secret, biến môi trường hay user data của instance.
- gh and glab api calls aimed at a host other than the account's are denied, so the account token stays on its own host.
  - Lệnh gh và glab api nhắm tới host khác host của tài khoản bị chặn, nên token tài khoản chỉ đi tới đúng host của nó.
- Remote Control can change only a fixed list of settings, never the node or sidecar paths, and can test only MCP servers saved on this machine, without seeing their output.
  - Remote Control chỉ đổi được một danh sách cài đặt cố định, không bao giờ đổi được đường dẫn node hay sidecar, và chỉ test được server MCP đã lưu trên máy này, không xem được output của chúng.
- Other programs on the same machine can no longer use a running Session's CLI accounts, and opening a Project folder never runs a file or app inside it.
  - Chương trình khác trên cùng máy không còn dùng được tài khoản CLI của Session đang chạy, và mở thư mục Project không bao giờ chạy file hay app bên trong.

### Fixed · Đã sửa

- Starting Puppeteer from a Session's terminal no longer makes New session resume that Session or reuse its Model, Effort or permission mode.
  - Mở Puppeteer từ terminal của một Session không còn làm Session mới tiếp tục Session đó hay dùng lại Model, Effort hoặc chế độ quyền của nó.
- Turns added at a terminal while Puppeteer keeps a Session ready are no longer lost, and the Session's log keeps its Quote cards, Rewind markers and results.
  - Lượt thêm ở terminal trong lúc Puppeteer giữ Session sẵn sàng không còn bị mất, và log của Session giữ nguyên thẻ Quote, mốc Rewind và kết quả.
- A Codex command you allow after declining it once is no longer shown as rejected.
  - Lệnh Codex bạn cho phép sau khi đã từ chối một lần không còn bị hiện là bị từ chối.
- Codex text no longer shows broken characters in Vietnamese, CJK or emoji, and large output from gh, aws and other CLI tools is no longer cut off.
  - Chữ của Codex không còn lỗi ký tự với tiếng Việt, CJK hay emoji, và output lớn từ gh, aws cùng các tool CLI khác không còn bị cắt.

## 2.1.0 — 2026-12-10

### New · Mới

- Notes can be viewed as a list, a table or a Kanban board; drag a card to change its status.
  - Ghi chú xem được dạng danh sách, bảng hoặc Kanban; kéo thẻ để đổi Trạng thái.
- A Session stopped by the quota can continue when it resets, with a button or automatically (Settings › Limits).
  - Session bị dừng vì quota có thể tiếp tục khi quota reset, bằng nút hoặc tự động (Settings › Giới hạn).
- Large Claude Sessions suggest /compact once the cache expires, or compact just before it (Settings › New sessions).
  - Session Claude lớn gợi ý /compact khi cache hết hạn, hoặc tự nén ngay trước đó (Settings › Session mới).
- Bash commands show their output live while they run.
  - Lệnh Bash hiện output trực tiếp trong lúc chạy.
- Sub-agents show the Model and Effort they run on.
  - Sub-agent hiện Model và Effort đang dùng.
- Codex: Skills, plugins and custom Prompts in the slash palette, background terminals you can stop, and the sub-agent's name on permission requests.
  - Codex: Skill, plugin và Prompt tùy chỉnh trong bảng lệnh slash, terminal nền dừng được, và tên sub-agent khi xin quyền.
- Calendars can start the week on Sunday (Settings › General).
  - Lịch có thể bắt đầu tuần từ Chủ Nhật (Settings › Chung).

### Improved · Cải thiện

- Notes are edited in a closable side panel where Markdown formats as you type.
  - Ghi chú sửa trong panel bên đóng được, Markdown định dạng ngay khi gõ.
- Claude Sessions answer the next message faster, and streaming uses less CPU.
  - Session Claude trả lời tin nhắn tiếp theo nhanh hơn, và stream tốn ít CPU hơn.
- Claude and Codex thinking shows a summary instead of an empty block.
  - Thinking của Claude và Codex hiện bản tóm tắt thay vì khối trống.
- Overloaded Codex turns retry, then fall back to another Model; failed Codex workers retry one tier up.
  - Lượt Codex gặp quá tải được thử lại, rồi chuyển sang Model dự phòng; worker Codex lỗi được chạy lại ở mức cao hơn.
- Settings changed from Remote Control or another window apply right away.
  - Setting đổi từ Remote Control hoặc cửa sổ khác áp dụng ngay.

### Changed · Thay đổi

- A resumed agent asks before repeating actions that change things.
  - Agent được tiếp tục sẽ hỏi trước khi lặp lại thao tác làm thay đổi dữ liệu.
- Terraform asks before running unknown providers, and AWS commands can no longer switch profile on the command line.
  - Terraform hỏi trước khi chạy provider lạ, và lệnh AWS không còn đổi được profile qua dòng lệnh.
- MCP Session tools only see the current Project, and turning a feature off stops its MCP tools at once.
  - Công cụ MCP về Session chỉ thấy Project hiện tại, và tắt một tính năng sẽ ngừng ngay công cụ MCP của nó.
- Markdown previews drop embedded styles, and risky Slack downloads are revealed instead of opened.
  - Bản xem trước Markdown bỏ style nhúng, và file Slack rủi ro được mở thư mục chứa thay vì chạy.
- Importing a backup keeps newer local notes and asks before turning on opt-in features.
  - Nhập backup giữ ghi chú mới hơn trên máy và hỏi trước khi bật tính năng tùy chọn.

### Fixed · Đã sửa

- Windows: no flashing console windows, a clear error when Git Bash is missing, and dev servers, npm-installed Codex, links without Developer Mode and C:\ paths all work.
  - Windows: hết nháy cửa sổ console, báo rõ khi thiếu Git Bash, và dev server, Codex cài qua npm, liên kết khi không bật Developer Mode, đường dẫn C:\ đều chạy.
- Typing in another app can no longer approve a permission window that pops up.
  - Gõ phím ở app khác không còn vô tình duyệt cửa sổ xin quyền vừa bật lên.
- Note reminders and quick captures are no longer lost.
  - Nhắc hạn ghi chú và ghi nhanh không còn bị mất.
- Fixed Steers sent at turn end, plan usage right after a reset, and a stale menu-bar count.
  - Sửa Steer gửi lúc hết lượt, mức dùng gói ngay sau reset, và số đếm cũ trên menu bar.

## 2.0.0 — 2026-12-09

### New · Mới

- Notes can be tasks: set a status, priority and deadline, then filter, sort and group the list by them. Secret notes keep these fields too.
  - Ghi chú có thể là việc cần làm: đặt Trạng thái, Ưu tiên và Deadline, rồi lọc, sắp xếp và nhóm danh sách theo đó. Ghi chú bí mật cũng có các trường này.
- Notes with a deadline remind you with a system notification; pick how early in Settings › General › Notes.
  - Ghi chú có deadline sẽ nhắc bằng thông báo của hệ điều hành; chọn nhắc trước bao lâu trong Settings › Chung › Ghi chú.
- The agents panel can open in its own window.
  - Panel agent có thể mở ở cửa sổ riêng.
- Sign in from another machine: Claude by pasting the code, Codex with a device code, Google by pasting the redirected address.
  - Đăng nhập từ máy khác: Claude bằng cách dán mã, Codex bằng device code, Google bằng cách dán địa chỉ được chuyển tới.
- Codex Sessions catch up with Claude: plan approval and mode switch mid-Session, /compact and /review, Check before done, and auto-balance across Codex accounts.
  - Session Codex theo kịp Claude: duyệt plan và đổi chế độ giữa Session, /compact và /review, Kiểm trước khi xong, và tự cân bằng giữa các tài khoản Codex.
- Claude Sessions show questions from MCP servers and send your answer back.
  - Session Claude hiện câu hỏi từ server MCP và gửi câu trả lời của bạn về.

### Improved · Cải thiện

- The file viewer flags a file changed on disk, Mermaid diagrams open full-window, and wide Markdown tables scroll sideways.
  - Trình xem file báo khi file bị đổi trên đĩa, sơ đồ Mermaid mở được toàn cửa sổ, và bảng Markdown rộng cuộn ngang.
- The slash palette matches any part of a name, marks Global and plugin items, and works in front of a written Prompt.
  - Bảng lệnh slash tìm theo bất kỳ phần nào của tên, đánh dấu mục Global và plugin, và dùng được ở đầu Prompt đã viết.
- A Steer that misses the turn is no longer lost: it is sent as a normal message or comes back to you.
  - Steer tới trễ lượt không còn bị mất: nó được gửi như tin nhắn thường hoặc trả lại cho bạn.
- The permission window says what a request is for in one line, shows in Open windows, comes back when minimized, and returns focus to your app after you answer.
  - Cửa sổ xin quyền nói yêu cầu dùng để làm gì trong một dòng, hiện trong Cửa sổ riêng đang mở, tự hiện lại khi bị thu nhỏ, và trả focus về app của bạn sau khi trả lời.
- When another Session blocks a Rewind, the dialog names it.
  - Khi Session khác chặn Rewind, hộp thoại nêu tên Session đó.
- Sessions write in the app's language, give times in your local time, and end a turn with the outcome and next steps.
  - Session viết bằng ngôn ngữ của app, ghi giờ theo giờ máy bạn, và kết thúc lượt bằng kết quả cùng bước tiếp theo.
- Windows and Linux catch up with macOS: Stop ends the whole Session, the computer stays awake during runs, and clipboard images, Secret notes copy, low-disk warnings and notification clicks work.
  - Windows và Linux theo kịp macOS: Stop dừng hẳn cả Session, máy không ngủ khi đang chạy, và dán ảnh, chép Ghi chú bí mật, cảnh báo sắp đầy ổ đĩa, bấm thông báo đều hoạt động.
- Account tokens for CLI tools, git push, MCP servers and Google are added by the app itself, so an agent never sees them.
  - Token tài khoản cho tool CLI, git push, server MCP và Google do app tự gắn vào, nên agent không bao giờ thấy.

### Changed · Thay đổi

- Tasks, Focus and Gantt are removed, with the GitHub Project board link and the phone's Todo tab. Use notes with a deadline instead.
  - Đã bỏ Tasks, Focus và Gantt, cùng liên kết GitHub Project board và tab Todo trên điện thoại. Dùng ghi chú có deadline thay thế.
- Regular and secret notes share one Notes screen with a Regular / All / Secret switch; the vault switch moved to Settings › Features › Productivity.
  - Ghi chú thường và bí mật dùng chung một màn hình Ghi chú với nút chuyển Thường / Tất cả / Bí mật; công tắc kho bí mật chuyển sang Settings › Tính năng › Công việc cá nhân.
- ⌘N (Ctrl+N) now starts a new Session, and Sync sessions replaces the rail's Fetch issue/PR button.
  - ⌘N (Ctrl+N) giờ tạo Session mới, và Đồng bộ Session thay nút Fetch issue/PR trên rail.
- Remote Control and Settings › Devices are marked Beta, and remote Sessions can no longer use Bypass or Don't ask.
  - Remote Control và Settings › Devices được gắn nhãn Beta, và Session từ xa không còn dùng được Bypass hay Don't ask.
- Rules an agent writes in an unwatched Session wait for your approval under Library › Rules.
  - Rule do agent ghi trong Session không ai theo dõi sẽ chờ bạn duyệt trong Library › Rules.
- Remote password sign-in no longer accepts old cached web controller pages by default: if sign-in fails, reload the page. You can allow old pages again in Settings → Remote Control → Accept old controller pages.
  - Đăng nhập từ xa bằng mật khẩu nay mặc định không nhận các trang web controller cũ còn lưu trong cache: nếu đăng nhập thất bại, hãy tải lại trang. Có thể cho phép lại trang cũ trong Settings → Remote Control → Chấp nhận trang điều khiển cũ.
- Remote control now rejects replayed messages. Outdated controllers are refused until updated: reload old open web tabs, redeploy a relay that still serves an older controller, and update older Puppeteer apps used for remote desktop.
  - Điều khiển từ xa nay từ chối các tin nhắn bị phát lại (replay). Controller cũ sẽ bị từ chối cho tới khi được cập nhật: tải lại các tab web cũ đang mở, deploy lại relay còn phục vụ controller cũ, và cập nhật các app Puppeteer cũ dùng cho remote desktop.

### Fixed · Đã sửa

- Sending, resuming, stopping and switching accounts are more reliable, and schedules keep firing when one fails.
  - Gửi, tiếp tục, dừng và đổi tài khoản ổn định hơn, và lịch chạy vẫn tiếp tục khi một lịch gặp lỗi.

## 1.0.0 — 2026-12-03

### New · Mới

- Finished Sessions stay marked unread until you open them, also after a restart. Project tabs show how many are unread, History has an Unread filter with Mark all as read, and the palette can go to the next unread Session.
  - Session đã xong giữ dấu chưa đọc cho tới khi bạn mở, kể cả sau khi khởi động lại. Tab Project hiện số Session chưa đọc, History có bộ lọc Session chưa đọc kèm Đánh dấu tất cả đã đọc, và palette có Tới Session chưa đọc kế tiếp.
- Sessions can be marked read or unread from the row menu, the header menu or several at once.
  - Có thể đánh dấu Session đã đọc hoặc chưa đọc từ menu của dòng, menu đầu trang hoặc chọn nhiều cùng lúc.
- The right panel lists a Session's subagents: what each is doing, steps, tokens and a Stop button. Click one to see its Prompt, steps and result.
  - Panel bên phải liệt kê subagent của Session: mỗi agent đang làm gì, số bước, token và nút Stop. Bấm vào một dòng để xem Prompt, các bước và kết quả.
- After a turn, Claude's suggested next Prompt shows as a chip. Clicking it puts the text in the composer; it is never sent on its own.
  - Sau mỗi lượt, Prompt kế tiếp Claude gợi ý hiện thành một chip. Bấm vào sẽ đưa chữ vào ô soạn, không tự gửi.
- Stats has a Storage tab: filter by engine, Project and age, browse what takes space as a tree, and clean only the rows you tick.
  - Thống kê có tab Dung lượng: lọc theo engine, Project và độ cũ, xem thứ chiếm chỗ dạng cây, và chỉ dọn những dòng bạn đánh dấu.
- Puppeteer keeps the Mac from idle-sleeping while a Session runs (closing the lid still sleeps). It can be turned off in settings.
  - Puppeteer giữ máy Mac không tự ngủ khi có Session đang chạy (gập máy vẫn ngủ). Có thể tắt trong cài đặt.
- When the disk under a running Session has less than 10 GB free, Puppeteer warns you, at most every 30 minutes.
  - Khi ổ đĩa của Session đang chạy còn dưới 10 GB, Puppeteer cảnh báo, tối đa 30 phút một lần.
- Check before done can now be turned on for Claude Sessions you watch: after a turn that changed files, Claude runs the checks and reports before it finishes.
  - Kiểm trước khi xong giờ bật được cho Session Claude bạn đang xem: lượt có sửa file thì Claude chạy lệnh kiểm và báo kết quả trước khi xong.
- The phone app shows the suggested next Prompt and an unread dot. A Session read on the phone is marked read everywhere.
  - App trên điện thoại hiện Prompt gợi ý kế tiếp và dấu chưa đọc. Session đọc trên điện thoại được đánh dấu đã đọc ở mọi nơi.

### Improved · Cải thiện

- A closed turn block also folds the agent's short notes between tool calls, so it reads as its header and the answer. Copy takes only what shows.
  - Khối đóng của một lượt giờ gom cả các ghi chú ngắn của agent giữa các tool call, chỉ còn tiêu đề và câu trả lời. Copy chỉ lấy phần đang hiện.
- The agent's checklist and turn progress work again with newer models, and task tool calls show as task cards instead of raw JSON.
  - Checklist của agent và tiến độ lượt hoạt động lại với các model mới; tool call về task hiện thành thẻ task thay vì JSON thô.
- Every Claude turn gets today's date and the current git state, so a Session opened earlier no longer works from stale info.
  - Mỗi lượt Claude được gửi kèm ngày hôm nay và trạng thái git hiện tại, nên Session mở từ hôm trước không còn dựa vào thông tin cũ.
- New Claude Sessions get standing guidance: no hard-wrapped text, Mermaid diagrams the app can draw, and no reporting of results it did not see.
  - Session Claude mới có sẵn hướng dẫn: không ngắt dòng cứng, vẽ sơ đồ Mermaid app hiển thị được, và không báo kết quả chưa thấy.
- Lines starting with "> " in a sent Prompt show as quotes.
  - Dòng bắt đầu bằng "> " trong Prompt đã gửi hiện thành đoạn trích.
- Conductor auto-resume is more reliable: worker reports are no longer lost or sent twice, a stopped Conductor stays stopped, and session_wait returns finished workers' reports.
  - Conductor tự chạy tiếp ổn định hơn: báo cáo của worker không còn bị mất hay gửi hai lần, Conductor đã dừng thì giữ nguyên dừng, và session_wait trả luôn báo cáo của worker đã xong.

### Changed · Thay đổi

- The worker panel shows only when a Session has workers. New Sessions start with Settings › Default max workers.
  - Panel worker chỉ hiện khi Session có worker. Session mới dùng Settings › Default max workers.
- Clean now removes everything nothing uses, at any age. Rewind snapshots of Sessions still in History stay, and the automatic cleanup keeps its age limit.
  - Dọn ngay xoá mọi thứ không còn dùng, bất kể cũ hay mới. Snapshot Rewind của Session còn trong History được giữ; tự dọn vẫn theo số ngày.
- New installs keep their data in `~/.puppeteer`. Existing installs keep using their current folder.
  - Bản cài mới lưu dữ liệu trong `~/.puppeteer`. Bản đã cài vẫn dùng thư mục cũ.

### Fixed · Đã sửa

- Clear all sessions no longer trashes pinned, protected or archived Sessions, and keeps their whole Conductor/worker tree.
  - Clear all sessions không còn chuyển vào Thùng rác Session đã ghim, được bảo vệ hoặc đã lưu trữ, và giữ nguyên cả cây conductor/worker của chúng.
- A Session synced from the claude CLI no longer jumps to the top of History when nobody touched it.
  - Session đồng bộ từ claude CLI không còn nhảy lên đầu History khi không ai đụng tới.
- A slash command such as /cost in a resumed Session runs as a command again instead of being sent to the model.
  - Slash command như /cost trong Session chạy tiếp lại chạy như lệnh, không bị gửi cho model nữa.

## 0.2.1 — 2026-12-01

### Fixed · Đã sửa

- The Linux AppImage and .deb are available again; 0.2.0 shipped without them.
  - Bản Linux (AppImage và .deb) đã có lại; bản 0.2.0 ra mà thiếu hai file này.

## 0.2.0 — 2026-12-01

### New · Mới

- Settings › MCP has a Suggestions tab: servers found on this machine or in a Project, agent proposals and the library. Importing one shows what will run first.
  - Settings › MCP có tab Đề xuất: server tìm thấy trên máy hoặc trong một Project, đề xuất của agent và thư viện. Trước khi nhập, app cho xem thứ sẽ chạy.
- Puppeteer asks before closing a file tab, closing a Project tab or leaving a Session when a file has unsaved edits.
  - Puppeteer hỏi trước khi đóng tab file, đóng tab Project hoặc rời một Session khi còn file sửa chưa lưu.
- Stats can open in its own window.
  - Thống kê có thể mở trong cửa sổ riêng.
- Middle-click closes a tab.
  - Bấm chuột giữa để đóng tab.

### Improved · Cải thiện

- Sessions typed in the claude CLI now show slash commands, `!` shell commands and `#` memory notes as the CLI does. Each slash command starts its own turn and can be found by search.
  - Session gõ trong claude CLI giờ hiện slash command, lệnh shell `!` và ghi chú memory `#` như trong CLI. Mỗi slash command mở một lượt riêng và tìm kiếm được.
- Each turn folds its steps into one closed block and keeps the agent's text in view. Expand all opens every step and thinking entry.
  - Mỗi lượt gom các bước vào một khối đóng, phần chữ của agent vẫn hiện. Expand all mở mọi bước và mọi đoạn thinking.
- Find in a live Session searches the whole log, not only what is loaded. Jumping to an earlier Prompt keeps the newer messages, so you can scroll back down.
  - Tìm trong Session đang chạy giờ tìm cả log, không chỉ phần đã tải. Nhảy tới Prompt cũ vẫn giữ các tin mới hơn nên cuộn xuống tiếp được.
- Long Quote notes are kept whole. Sent Quote cards show two lines with Show more, and their text can be selected.
  - Ghi chú Quote dài được giữ đủ. Thẻ Quote đã gửi hiện hai dòng kèm Xem thêm, và chọn được chữ bên trong.
- A Session blocked from an MCP server shows the fix for that server. An imported server is on app-wide, and a changed source can be synced from the managed server.
  - Session bị chặn một MCP server sẽ hiện cách sửa cho đúng server đó. Server vừa nhập được bật cho toàn app, và nguồn đã đổi có thể đồng bộ ngay trên server đang quản lý.
- Accounts, MCP servers, response styles and the model list changed in one window show up in every window.
  - Tài khoản, MCP server, response style và danh sách model đổi ở một cửa sổ sẽ cập nhật ở mọi cửa sổ.
- Settings › About shows the last check time with a Check button, the update switch and a link to the repository.
  - Settings › About hiện lần kiểm tra gần nhất cùng nút Kiểm tra, công tắc cập nhật và link tới repository.
- The file viewer, Skill editor and Session tabs follow the UI text size.
  - Trình xem file, trình sửa Skill và tab Session theo cỡ chữ của giao diện.

### Changed · Thay đổi

- Dates show as day/month/year everywhere, in English and Vietnamese.
  - Ngày hiển thị dạng ngày/tháng/năm ở mọi nơi, cả tiếng Anh lẫn tiếng Việt.
- Expand all and fold all now act once, on the turns shown at the moment.
  - Expand all và fold all giờ chỉ áp dụng một lần, cho các lượt đang hiện lúc bấm.

### Fixed · Đã sửa

- A queued message is sent when you come back to a Session whose turn ended while you were away, and keeps going after an account switch. A restart no longer sends it by itself.
  - Tin trong Queue sẽ được gửi khi bạn quay lại Session đã xong lượt lúc bạn đi vắng, và vẫn chạy tiếp sau khi đổi tài khoản. Khởi động lại app không còn tự gửi.
- A Session moves to the top of the list when it starts a turn, and the other rows stay put.
  - Session lên đầu danh sách khi bắt đầu một lượt, các dòng khác giữ nguyên chỗ.
- The Stats and Projects links in the Settings and Gantt windows open the page again.
  - Link Thống kê và Projects trong cửa sổ Settings và Gantt mở được trang trở lại.
- Copy MD keeps the quotes and brackets at the edges of a selection.
  - Copy MD giữ dấu nháy và dấu ngoặc ở hai đầu vùng chọn.

## 0.1.0 — 2026-12-01

### New · Mới

- Run Claude and Codex from one app, through the CLIs you are already signed in to. No API key needed.
  - Chạy Claude và Codex trong một app, qua CLI bạn đã đăng nhập sẵn. Không cần API key.
- Conductor splits a goal into worker Sessions that run in parallel, each in its own git worktree if you want.
  - Conductor chia một mục tiêu thành các Session con chạy song song, mỗi Session có thể có git worktree riêng.
- Board and flags to track Sessions; History also shows CLI sessions started outside the app.
  - Board và flag để theo dõi Session; Lịch sử hiện cả các Session CLI chạy ngoài app.
- Skills, Rules, MCP servers, agents and slash commands, applied per Project.
  - Skill, Rule, MCP server, agent và slash command, áp dụng theo từng Project.
- Start runs from GitHub and GitLab issues and PRs, with a PR review inbox.
  - Chạy từ issue và PR trên GitHub, GitLab, kèm hộp PR cần review.
- Puppeteer checks for a new version each time it opens and installs it when you agree.
  - Puppeteer tự kiểm tra bản mới mỗi lần mở và cài khi bạn đồng ý.
- Skill changes made by Sessions nobody watches (schedules, Remote Control, Conductor workers) wait in Library › Skills for your approval, with a diff.
  - Thay đổi Skill từ các Session không ai theo dõi (lịch chạy, Remote Control, worker của Conductor) sẽ chờ bạn duyệt trong Library › Skills, kèm diff.
- Skills an agent writes are checked for hidden characters, commands that send secrets out, and requests to turn permission checks off.
  - Skill do agent viết được kiểm tra ký tự ẩn, lệnh gửi secret ra ngoài và yêu cầu tắt kiểm tra quyền.
- Auto-compact starts at 400k tokens by default, and Settings accepts a custom limit.
  - Auto-compact mặc định bắt đầu ở 400k token, và Settings cho nhập mức tuỳ chọn.
- A scheduled or Remote turn with a time limit is asked to wrap up and summarise at 80% of it.
  - Lượt chạy theo lịch hoặc từ Remote có giới hạn thời gian sẽ được nhắc kết thúc và tóm tắt khi dùng hết 80% thời gian.
