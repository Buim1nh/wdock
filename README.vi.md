# wdock

[English](README.md) · **Tiếng Việt**

wdock là bộ top bar, dock và Dynamic Island kiểu macOS cho Windows 11, viết bằng Rust.

- Mục tiêu tài nguyên: RAM dưới 25 MB, CPU gần 0% khi rảnh, 0% khi đang chơi game.
- Không inject code vào tiến trình khác, không dùng keyboard hook, không tự gọi mạng (bridge lời bài hát tùy chọn chỉ lắng nghe trên `127.0.0.1`), nên an toàn khi chạy cùng anti-cheat.
- Chạy song song với explorer chứ không thay thế nó. Các tính năng của Windows vẫn hoạt động, và thoát wdock thì taskbar bình thường quay lại.

[![Video demo wdock](docs/media/demo.gif)](docs/media/demo.mp4)

*Video demo gồm dock phóng to, launcher, icon khay, lịch và Quick Settings. Bấm vào để xem bản MP4 1080p.*

[![Demo Bookmark và clipboard text](docs/media/bookmarks-clipboard.gif)](docs/media/bookmarks-clipboard.mp4)

*Bookmark, nhóm file, tìm kiếm và clipboard text chỉ lưu trong RAM của wdock 0.6.0. Quay trực tiếp từ ứng dụng với dữ liệu mẫu; bấm để xem video 1080p.*

## Mục lục

- [Ảnh chụp màn hình](#ảnh-chụp-màn-hình)
- [Tính năng](#tính-năng)
- [Cách hoạt động](#cách-hoạt-động)
- [Cài đặt](#cài-đặt)
- [Phím tắt](#phím-tắt)
- [Cấu hình](#cấu-hình)
- [Xử lý sự cố](#xử-lý-sự-cố)
- [Gỡ cài đặt](#gỡ-cài-đặt)
- [Phát triển](#phát-triển)
- [Kết quả đo](#kết-quả-đo)

## Ảnh chụp màn hình

Tất cả ảnh có độ phân giải 1920×1080.

| | |
|---|---|
| ![Desktop với top bar và dock](docs/media/desktop.png) | ![Dock phóng to](docs/media/dock.png) |
| Top bar và dock | Dock phóng to kèm nhãn tên |
| ![Launcher](docs/media/launcher.png) | |
| Launcher (Win+Alt+Space) | |
| ![Lịch](docs/media/calendar.png) | ![Quick Settings](docs/media/quick-settings.png) |
| Lịch | Quick Settings đang mở danh sách Wi-Fi và thiết bị âm thanh |
| ![Dynamic Island mở rộng, tab Files](docs/media/island.png) | |
| Dynamic Island mở rộng, tab Files | |
| ![Bookmark với file ghim và nhóm](docs/media/bookmarks.png) | ![Lịch sử clipboard text với mục ghim](docs/media/clipboard.png) |
| Bookmark: tham chiếu, nhóm, tìm kiếm và ghim | Clipboard text: copy, ghim, tạm dừng và xóa |

## Tính năng

### Top bar

- Nút launcher và nút Overview.
- Các nút desktop ảo Windows đồng bộ trên mọi màn hình (Windows 11 24H2 từ build 26100.2605 hoặc 25H2 build 26200). Với build khác, nút được ẩn vì giao diện shell này không được Microsoft công bố.
- Tiêu đề cửa sổ đang mở.
- Khay hệ thống do wdock tự giữ: icon, thông báo balloon và phần tràn (overflow) hoạt động như trên taskbar.
- Biểu tượng âm lượng, mạng, pin; bấm vào để mở Quick Settings.
- Đồng hồ; bấm vào để mở lịch.

### Quick Settings

- **Mạng:** dòng kết nối mở rộng ra thành danh sách các mạng Wi-Fi đang thấy.
  - Mỗi mạng có tên, vạch sóng, ổ khóa nếu có mật khẩu, và chữ "Connected" ở mạng đang dùng. Danh sách sắp theo độ mạnh sóng, có nút quét lại.
  - Bấm vào mạng đã có profile lưu sẵn thì kết nối luôn. Với mạng mới, wdock không tự hỏi mật khẩu mà mở flyout Wi-Fi của Windows để bạn chọn mạng và nhập mật khẩu ở đó.
  - Khi Windows báo captive portal (mạng cần đăng nhập qua web), wdock mở trang đăng nhập bằng trình duyệt mặc định, mỗi kết nối một lần và không mở đè lên app toàn màn hình. Nút **Open sign-in page** trong danh sách dùng cho các portal mà Windows chỉ báo là local access.
  - Có công tắc bật/tắt Wi-Fi và nút ngắt kết nối. Máy không có Wi-Fi sẽ báo danh sách không khả dụng.
  - Chỉ quét mạng khi danh sách đang mở.
- **Bluetooth:** dòng bên dưới Mạng mở danh sách thiết bị đã ghép đôi, ưu tiên thiết bị đang kết nối và hiện phần trăm pin khi Windows cung cấp. Máy không có radio Bluetooth sẽ ẩn dòng này.
  - Bật/tắt radio và kết nối hoặc ngắt thiết bị âm thanh đã ghép đôi. Thiết bị không được hỗ trợ, quyền truy cập bị từ chối hoặc lỗi driver sẽ mở cài đặt Bluetooth của Windows. Việc ghép đôi vẫn thực hiện trong Windows Settings; wdock không hỏi mã PIN.
  - Wi-Fi và Bluetooth chỉ mở một panel tại một thời điểm. Việc dò Bluetooth và đăng ký sự kiện chỉ tồn tại khi panel đang mở; mỗi lần mở Quick Settings còn đọc một lần ở luồng nền để hiển thị dòng Bluetooth. Không dò định kỳ.
- **Âm thanh:** thanh âm lượng và danh sách thiết bị phát đang hoạt động (loa, tai nghe, HDMI, Bluetooth).
  - Bấm vào một thiết bị để đặt nó làm mặc định cho mọi vai trò; thanh âm lượng chuyển theo thiết bị mới.
  - Tính năng dùng interface chưa công bố `IPolicyConfig` như các công cụ đổi thiết bị khác. Nếu Windows từ chối, trang Sound settings sẽ mở ra thay thế.
  - **App volume** mở ra danh sách các app đang mở âm thanh trên thiết bị phát mặc định, kèm mục System sounds (âm thanh hệ thống); mỗi dòng có thanh âm lượng và nút tắt tiếng. Các phiên của cùng một app gộp thành một dòng, quá năm dòng thì cuộn.
  - Danh sách tự cập nhật khi app mở hoặc tắt, khi âm lượng đổi từ nơi khác (volume mixer của Windows, chính app đó) và khi đổi thiết bị phát mặc định. wdock chỉ nghe các sự kiện này khi danh sách đang mở, không polling.
- **Micro và camera:** chỉnh mức thu, tắt/bật và chọn micro mặc định trong Quick Settings. Cửa sổ xem thử camera dùng cùng màu nền, phông chữ và nút bo góc của wdock; hỗ trợ bàn phím, báo lỗi ngay trong cửa sổ, chuyển camera và mở cài đặt camera Windows. Đóng cửa sổ để giải phóng camera; không thu hình nền.
- **Nút nhanh:** Project (chỉ màn hình PC, nhân bản, mở rộng, chỉ màn hình thứ hai), Night light, Energy saver và chế độ máy bay. Mỗi thao tác chạy trên luồng phụ rồi báo lại; panel mở cũng không polling.
- **Màn hình:** mỗi màn hình điều khiển được có một thanh độ sáng, ghi tên màn hình: màn hình laptop qua WMI, màn hình ngoài qua DDC/CI. Màn hình không hỗ trợ DDC/CI thì không hiện. Việc dò màn hình chạy ở luồng riêng khi khởi động, khi đổi màn hình và sau khi thức dậy (không bao giờ dò định kỳ); khi kéo thanh chỉ ghi tối đa một lần mỗi 100 ms, cộng giá trị cuối khi thả.
- **Pin** và các nút khóa máy, ngủ, đăng xuất, khởi động lại, tắt máy, mở Settings. Các thao tác nguồn đều hỏi lại trước khi thực hiện.

### Dock

- App ghim và app đang chạy, có chấm dưới app đang chạy.
- Phóng to kiểu macOS, có nhãn tên.
- Xem trước cửa sổ trực tiếp khi rê chuột.
- Kéo thả để sắp xếp hoặc ghim, có menu chuột phải. **Force quit** tắt app cùng mọi tiến trình nó tạo ra, dùng cho app vẫn chạy ngầm dưới khay sau khi đóng cửa sổ.
- Bấm chuột giữa vào icon để mở cửa sổ mới; cuộn chuột trên icon để lần lượt chuyển qua các cửa sổ của app đó.
- **Badge chưa đọc:** số đỏ trên icon khi app ghi số đó ở đầu tiêu đề cửa sổ, như trình duyệt, mail, app chat ("(3) Inbox"). Windows không có API để đọc badge của taskbar.
- App mở từ dock sẽ nảy cho tới khi cửa sổ của nó hiện ra.
- **Mỗi màn hình một dock:** mặc định màn hình nào cũng có dock, gồm app ghim và chỉ các cửa sổ đang nằm trên màn hình đó. Kéo cửa sổ sang màn khác thì icon của nó chuyển sang dock của màn đó. App mở từ dock nào sẽ mở trên màn hình của dock đó (app chạy quyền admin vẫn nằm chỗ Windows đặt).
- Tự ẩn thông minh: dock trượt xuống khi có cửa sổ đè lên và hiện lại khi đưa chuột xuống đáy màn hình.

### Dynamic Island

Viên thuốc ở giữa đỉnh mỗi màn hình, rê chuột vào thì mở rộng.

- **Widget:** Island mở rộng có các tab Media và Files. Trong **wdock settings**, bật/tắt **Island file shelf** và đổi **Order (M/F)** để sắp xếp Media/Files. Pomodoro nằm trong Media.
- **Kiểu và thao tác:** trong wdock settings, chọn **Island style** để chuyển giữa Island và Notch; dùng **Notch width** để chỉnh độ rộng khi thu gọn. Cuộn ngang trên bảng mở rộng để đổi tab. Cuộn lên trên hàng tab để thu gọn, cuộn xuống trên notch hoặc island thu gọn để mở lại. Cuộn dọc trong Files vẫn dùng để xem danh sách tệp.
- **Files:** kéo file hoặc thư mục từ Explorer vào Island; kéo một mục ra ứng dụng tương thích, bấm để mở, hoặc bấm × để bỏ tham chiếu. Cuộn chuột để xem thêm. Khay lưu tối đa 32 đường dẫn, không sao chép nội dung; nếu file gốc bị xóa hoặc chuyển đi thì tham chiếu có thể không còn dùng được.

- **Bookmark:** chọn **Manage bookmarks** trong Files, hoặc tìm **Bookmarks** bằng launcher (Win+Alt+Space). Thêm đường dẫn file/thư mục, tìm kiếm, ghim, chia nhóm, mở vị trí trong Explorer hoặc copy đường dẫn. Xóa bookmark chỉ bỏ tham chiếu; xóa nhóm đưa các mục về danh sách chưa phân nhóm. Các mục của khay Files cũ được nhập tự động.

- **Clipboard text:** bật **Clipboard history (RAM)** trong wdock settings, rồi mở **Clipboard** từ Files hoặc tìm **Clipboard history** bằng launcher. Có tìm kiếm, copy, ghim, xóa, tạm dừng/tiếp tục thu thập và xóa các mục chưa ghim. Tính năng mặc định tắt; toàn bộ lịch sử, kể cả mục ghim, chỉ nằm trong RAM và mất khi thoát wdock hoặc tắt tính năng. Giới hạn 100 mục, mỗi mục tối đa 32 KiB text UTF-8 và tổng cộng 1 MiB. Không thu thập ảnh/file hay tự động paste. Việc thu thập dừng khi có app toàn màn hình ở phía trước; các thay đổi trong thời gian đó được bỏ qua. wdock tôn trọng format yêu cầu loại trừ khỏi lịch sử nếu ứng dụng nguồn cung cấp; cơ chế này không phát hiện được mọi nội dung bí mật.
- **Đang phát:** dùng được với mọi app có điều khiển media của Windows (Spotify, trình duyệt, trình phát nhạc).
- **Lyrics:** lời bài hát đồng bộ cho Spotify. Cần companion Spicetify và đang mở Spicy Lyrics hoặc Lyrics Plus; bridge gửi lời đang hiển thị cho wdock qua loopback (`127.0.0.1:43179`, chỉ nhận từ client Spotify). Cài bằng:

  ```bash
  powershell -ExecutionPolicy Bypass -File extensions\spicetify\install.ps1
  ```

  Script cần Spicetify ở `%LOCALAPPDATA%\spicetify` và không ghi đè file lạ. Tắt nền chuyển động của lời bài hát bằng **Lyrics background motion** trong cài đặt wdock.
  - Tên bài, ca sĩ, play/pause, bài trước/sau và thanh tiến độ kéo tua được.
  - Hiện ảnh bìa nếu app cung cấp. Nhiều trang web không có ảnh bìa (trình duyệt chỉ chuyển tiếp những gì trang khai báo), khi đó island hiện biểu tượng app đang phát, và khi mở rộng thì hiện khung hình trực tiếp của cửa sổ đang phát.
  - Equalizer chuyển động khi đang phát. Bộ dựng hình của Windows (DWM) tự chạy hoạt ảnh này, nên wdock không tốn công cho từng khung hình.
- **Pomodoro:** start, pause, reset ngay trên island mở rộng. Khi đang rảnh, bấm nhãn Focus / Break để chọn thời lượng cần sửa rồi dùng − / + (Focus 5-90 phút, bước 5; Break 1-30 phút, bước 1). Lựa chọn được nhớ trong `%LOCALAPPDATA%\wdock\pomodoro.txt`; `pomodoro_work` / `pomodoro_break` vẫn là giá trị mặc định. Viên thuốc thu gọn hiện số phút còn lại; hết mỗi phiên Focus hoặc Break có tiếng chuông và thông báo.
- **Chấm riêng tư:** chấm cam khi có app dùng micro, chấm xanh khi dùng camera, kèm thông báo ngắn lúc bắt đầu. wdock theo dõi kho consent của Windows bằng thông báo thay đổi registry, không polling.
- **Thông báo:** island giãn ra trong chốc lát khi đổi độ sáng, cắm/rút sạc, pin yếu, đổi mạng hoặc đổi thiết bị âm thanh. Thay đổi bằng thanh trượt của chính wdock thì island không giãn ra. Các pop-up gốc của Windows, bao gồm âm lượng, vẫn giữ nguyên.

### Launcher và cửa sổ

- **Launcher:** tìm gần đúng (fuzzy) trong các app đã cài (Win32 và Store) và các trang Settings. Ngoài ra:
  - **Tính toán:** `2^10`, `sqrt(2)*3`, `15% of 80`, `120 + 10%`, `5!`, `0xff`. Enter để copy kết quả.
  - **Đổi đơn vị và hệ số:** `5 km to mi`, `72 f in c`, `1.5 gb to mb`, `100 km/h to mph`, `255 to hex`. Độ dài, khối lượng, thời gian, dữ liệu, thể tích, tốc độ, diện tích và nhiệt độ.
  - **Hẹn giờ:** `timer 10m`, `timer 1h30`, `timer 90s`, `timer 25m trà` hoặc `timer 15:30` (đã qua giờ đó thì là ngày mai), tối đa 7 ngày. Kết quả đầu tiên cho biết thời lượng và giờ kêu; Enter để bắt đầu. Gõ `timer` không kèm gì thì hiện các hẹn giờ đang chạy, sắp kêu nhất ở trên; Enter trên một mục để hủy. Hết giờ, âm báo của Windows vang lên và Dynamic Island hiện thông báo kèm nhãn; nếu tắt Island, tắt thông báo của Island hoặc đang mở Island dưới con trỏ thì một thẻ thông báo hiện dưới top bar. Hẹn giờ hết hạn lúc máy ngủ sẽ báo ngay khi máy thức; hết hạn khi có app toàn màn hình thì đợi tới lúc bạn thoát app đó; hết hạn ở màn hình khóa thì kêu ngay và hiện lại sau khi mở khóa. Các hẹn giờ được lưu trong `%LOCALAPPDATA%\wdock\timers.txt`: wdock phải đang chạy mới báo được, hẹn giờ hết hạn lúc wdock đã tắt sẽ báo ở lần mở kế tiếp.
  - **Chuyển tới cửa sổ đang mở** khớp theo tiêu đề hoặc tên app.
  - **Tìm file và thư mục** theo tên trong mục gần đây (Recent) và các thư mục Desktop, Downloads, Documents, Pictures, Videos, Music (sâu ba cấp). Danh sách được lập khi mở launcher và giải phóng khi đóng; không có gì chạy nền để lập chỉ mục.
  - **Mở thẳng thứ bạn gõ:** URL (`github.com`, `localhost:3000`) hoặc đường dẫn (`C:\Windows`, `~/Downloads`, `%APPDATA%`).
  - **Chạy lệnh** như Win+R: `> ping 1.1.1.1 -t`.
  - Dòng cuối là **tìm trên web** cho nội dung đã gõ. Chỉ trình duyệt của bạn ra mạng; bản thân wdock không gọi mạng.
  - Ctrl+A chọn hết chữ đã gõ, Ctrl+C copy, Ctrl+V dán. Tìm được khoảng 80 trang Settings theo tên (Volume mixer, Startup apps, HDR, Printers, Proxy...).
- **Overview** các cửa sổ của desktop Windows hiện tại. Bấm số desktop để chuyển; kéo cửa sổ trong Overview vào desktop để di chuyển cửa sổ.

### Icon khay

- Kéo icon vào mũi tên để ẩn, hoặc kéo icon từ hộp ra top bar để hiện. Menu chuột phải cũng có **Hide from top bar** và **Show on top bar**.
- wdock đọc cài đặt icon khay của Windows khi nhận diện được icon; thay đổi trong Windows được cập nhật, trừ khi bạn đã chọn riêng vị trí đó trong wdock.
- Lựa chọn được lưu theo từng app trong `%LOCALAPPDATA%\wdock	ray-hidden.txt`, khớp theo tên file thực thi (và theo GUID của icon khi app có GUID).
- Cùng menu đó có **Open the app's menu** để chuyển cú nhấp chuột cho app.

### Game mode

Khi có app toàn màn hình ở phía trước (game, video toàn màn hình, F11 trên trình duyệt), top bar, dock và island trên màn hình đó bị ẩn, ngừng vẽ và ngừng chạy timer. wdock cũng ngừng theo dõi việc di chuyển bên trong game, nên CPU là 0%.

Game chạy exclusive fullscreen ở độ phân giải khác (ví dụ CS2/CS:GO kéo giãn 4:3 1440×960) sẽ đổi chế độ màn hình khi vào game. wdock nhận ra chúng qua trạng thái Direct3D full screen của Windows, và hoãn việc dựng lại thanh (vốn chạy mỗi khi màn hình đổi) cho tới khi game thoát, nên không có cửa sổ nào hiện đè lên game làm nó văng ra desktop.

Muốn tự quyết cho từng app, ghi tên file chạy của nó vào `config.toml`:

```toml
[game_mode]
always = ["cs2.exe"]   # luôn ẩn thanh khi app này ở phía trước, kể cả chạy cửa sổ hoặc borderless
never = ["vlc.exe"]    # luôn giữ thanh, kể cả khi toàn màn hình
```

## Cách hoạt động

Explorer vẫn là shell của Windows ("chế độ lai"), wdock chạy song song với nó:

- **Taskbar của explorer** bị ẩn bằng auto-hide cộng SW_HIDE. Trạng thái gốc được lưu vào `%LOCALAPPDATA%\wdock\taskbar.txt` và được trả lại khi wdock thoát, khi wdock crash quá nhiều lần, hoặc khi kết thúc phiên đăng nhập.
- **Top bar** đăng ký làm AppBar, nên explorer giữ cửa sổ maximize nằm dưới nó.
  - Sau khi dựng thanh và sau khi thoát app toàn màn hình, wdock kiểm tra xem chỗ dành cho thanh đã thật sự được giữ chưa.
  - Nếu explorer không giữ chỗ, wdock đăng ký lại. Nếu vẫn không được, wdock tự đặt work area cho màn hình đó và trả lại khi thoát.
- **Dock** ở chế độ smart không giữ chỗ. Với `auto_hide = "off"`, dock đăng ký thêm một AppBar ở đáy.
- **Khay hệ thống:** wdock giữ cửa sổ mà các app gửi icon khay tới, và chuyển tiếp cho taskbar của explorer những thông điệp nó không xử lý.
- **Phím tắt:** wdock đăng ký phím tắt bằng `RegisterHotKey` (không dùng hook bàn phím), chỉ trên các tổ hợp Windows không dùng, nên phím tắt của Windows (Alt+Tab, Win+Tab, Win+Shift+S, ...) vẫn hoạt động.
- **Vẽ giao diện:** mặc định dùng Direct2D trên CPU (WARP), ghép hình bằng DirectComposition và hiệu ứng acrylic của DWM. Mọi thứ chạy theo sự kiện; khi không có gì thay đổi thì không timer nào chạy.

## Cài đặt

### Từ bản phát hành (khuyên dùng)

1. Tải `wdock-setup-<version>.exe` ở [bản phát hành mới nhất](https://github.com/Buim1nh/wdock/releases/latest).
2. Chạy file đó, chọn các tùy chọn rồi bấm **Install**. Bộ cài cài wdock cho tài khoản của bạn (không cần admin), khởi động wdock và thêm nó vào **Settings > Apps**.
3. Windows SmartScreen có thể cảnh báo vì file chưa được ký số: chọn **More info > Run anyway**.

![Cửa sổ cài đặt](docs/media/setup.png)

Cửa sổ cài đặt có các tùy chọn:

| Tùy chọn | Mặc định |
|---|---|
| Tự chạy wdock khi đăng nhập | bật |
| Chạy wdock ngay khi cài xong | bật |
| Thêm vào Start menu | bật |
| Cài thêm agent-usage-bar (mức sử dụng AI agent trên khay) | tắt (bật sẵn nếu máy đã cài) |
| Theme: theo Windows, tối, sáng | theo Windows |
| Nền: trong mờ (acrylic) hoặc đặc | trong mờ |
| Top bar: trên mọi màn hình hoặc chỉ màn hình chính | mọi màn hình |
| Dock: trên mọi màn hình (mỗi dock chỉ hiện cửa sổ của màn đó), chỉ màn hình chính, hoặc một dock đi theo chuột | mọi màn hình |
| Ẩn dock: khi có cửa sổ che, luôn tự ẩn, luôn hiện | ẩn khi bị che |
| Dynamic Island và equalizer chuyển động | bật, bật |

Chạy lại bộ cài sẽ cập nhật wdock và hiện các thiết lập hiện tại, nên bạn cũng dùng nó để đổi thiết lập được. Chỉ những tùy chọn bạn đổi mới được ghi vào `config.toml`.

Để gỡ wdock, vào **Settings > Apps > wdock > Uninstall**, hoặc chạy `%LOCALAPPDATA%\Programs\wdock\uninstall.exe --uninstall`. agent-usage-bar có mục riêng trong Settings > Apps.

**Cập nhật:** khi mở cửa sổ cài đặt, bộ cài hỏi GitHub bản phát hành mới nhất. Nếu bản đó mới hơn bản nằm trong bộ cài, nút **Get wdock x.y.z (newer)** sẽ tải bộ cài mới, kiểm tra với `SHA256SUMS.txt` của bản phát hành rồi chạy nó. Không có mạng thì không hiện gì. Đây là lần gọi mạng duy nhất của bộ cài; bản thân wdock vẫn không gọi mạng, và chạy im lặng `/S` thì không kiểm tra.

Để cài im lặng, chạy `wdock-setup-<version>.exe /S`, có thể thêm `/WithUsage /NoSignIn /NoStart /NoShortcut /NoIsland /NoEqualizer /Theme=auto|dark|light /Backdrop=acrylic|solid /TopBar=all|primary /Dock=all|primary|follow /AutoHide=smart|on|off`. Nếu cài im lặng bị lỗi, lý do được ghi vào `%TEMP%\wdock-setup.log`. Trình gỡ cũng nhận cờ `/S`.

Bản phát hành còn có file zip dạng portable gồm `wdock.exe` và các script cài đặt.

### Từ mã nguồn

Để build cần [Rust toolchain](https://rustup.rs) (stable, edition 2024) với target MSVC, mặc định của rustup trên Windows. Với toolchain GNU, bản setup vẫn build được nhưng không có giao diện control mới. Cài đặt không cần quyền admin.

```bash
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
```

Script này:

1. Build bản release.
2. Copy file chạy vào `%LOCALAPPDATA%\Programs\wdock\wdock.exe`.
3. Tạo scheduled task tên `wdock` cho tài khoản của bạn, chạy `"<exe>" --guard` mỗi lần đăng nhập.
4. Khởi động wdock ngay.

Dùng scheduled task thay cho khóa registry `Run` vì khi script chạy từ terminal bên trong một app dạng gói (MSIX), Windows chuyển hướng các thay đổi `HKCU` vào gói đó, và explorer sẽ không bao giờ thấy mục `Run`.

Các tùy chọn:

| Tùy chọn | Tác dụng |
|---|---|
| `-NoBuild` | dùng bản `target\release` đã build |
| `-NoStart` | chỉ cài, không khởi động wdock |
| `-WithUsage` | cài thêm [agent-usage-bar](https://github.com/Buim1nh/agent-usage-bar) (xem bên dưới) |
| `-UsageRepo <path>` | thư mục mã nguồn của agent-usage-bar (mặc định là thư mục `agent-usage-bar` cạnh repo này, tự clone nếu chưa có) |

Cần thoát wdock trước khi cài đè.

**agent-usage-bar** là một app khay riêng, không bắt buộc. Nó hiện mức sử dụng của Claude, Codex, Antigravity (và biểu đồ đóng góp GitHub) trên top bar của wdock. App được tách riêng để bản thân wdock vẫn không giữ thông tin đăng nhập và không gọi mạng. Nó tự chạy khi đăng nhập bằng scheduled task riêng. Mặc định không cài.

**Guard:** tiến trình `--guard` chạy lúc đăng nhập sẽ chạy shell dưới dạng tiến trình con `--shell`.

- Nếu shell crash, guard khởi động lại nó sau khoảng 1 giây.
- Nếu crash 3 lần trong 60 giây, guard bỏ cuộc và trả lại taskbar của explorer.
- Mỗi phiên đăng nhập chỉ chạy một guard.

## Phím tắt

| Phím | Chức năng |
|---|---|
| Win+Alt+Space | Launcher |
| Win+Alt+O | Overview các cửa sổ của desktop hiện tại |
| Win+Alt+V | Lịch sử clipboard dạng text |
| Win+Alt+J | Bookmarks và nhóm file |
| Win+Ctrl+Trái / Phải | Sang desktop trước / sau (phím tắt có sẵn của Windows) |
| Ctrl+Alt+Shift+Q | Thoát wdock, trả lại taskbar của explorer |

Bốn phím đầu đổi hoặc tắt được trong mục `[shortcuts]` của `config.toml` (ví dụ `overview = "Ctrl+Alt+Tab"`, hoặc `""` để tắt); lưu file là áp dụng. Nếu phím đã bị app khác chiếm, wdock ghi vào log rồi bỏ qua; mọi thứ vẫn mở được từ top bar và launcher. Overview không mở khi đang có app toàn màn hình; launcher, clipboard và bookmarks không mở khi game đang chạy fullscreen độc quyền (mở ra sẽ làm game bị thu nhỏ).

## Tùy chỉnh

Thay đổi tùy chọn không cần chạy lại trình cài đặt. Bấm vào các icon trạng thái trên top bar, rồi chọn **wdock settings**. Panel được chia nhóm giống `config.toml` và chỉnh được:

- **Appearance:** giao diện, màu nhấn (System, Blue hoặc một màu có sẵn; giá trị `#RRGGBB` đặt trong file hiện là Custom), nền (backdrop) và độ đục của nền, font (kèm **Use font in Windows** / **Windows default font**), renderer (software hoặc GPU)
- **Top bar:** hiện trên màn hình nào (tất cả, màn hình chính, các màn hình còn lại, hoặc chọn theo số khi có nhiều màn hình), chiều cao, đồng hồ 24 giờ hoặc 12 giờ, kiểu ngày, số icon tray hiện trước nút tràn
- **Dock:** hiện trên màn hình nào (các lựa chọn như top bar, thêm một dock đi theo chuột), hiện cửa sổ nào (tất cả hoặc của màn hình đó; khi có dock trên mọi màn hình thì mặc định mỗi dock hiện cửa sổ của màn mình), tự ẩn, hiệu ứng hover (magnify hoặc glass), kích thước icon và kích thước khi hover
- **Dynamic Island:** bật/tắt, hiện trên màn hình nào (mặc định giống top bar), kiểu (Island hoặc Notch) và độ rộng notch, thông báo trạng thái, hiệu ứng equalizer, nền chuyển động của lời bài hát, kệ file và thứ tự tab, lịch sử clipboard text trong RAM, thời lượng tập trung và nghỉ của Pomodoro
- **Shortcuts:** bấm vào một dòng rồi nhấn tổ hợp phím mới (phải có Win, Ctrl hoặc Alt). **Esc** để hủy, **Del** để tắt phím tắt đó. Tổ hợp đã dùng cho phím tắt khác của wdock sẽ bị từ chối. Panel chỉ đọc phím gửi tới chính nó; wdock vẫn không dùng keyboard hook.
- khởi động cùng Windows (một tác vụ theo người dùng tên `wdock`, cùng tác vụ mà trình cài đặt tạo)

Mỗi thay đổi được lưu vào `config.toml` (giữ nguyên chú thích và các khóa khác) và áp dụng ngay. **Open config file**, hoặc dòng **Game mode apps**, mở file trong trình soạn thảo mặc định để chỉnh phần còn lại: các danh sách như `[game_mode]`, `[tray] overflow`, `[dock] pinned`, và giá trị ngày, giờ, màu nhấn tùy ý.

## Cấu hình

File cấu hình là `%APPDATA%\wdock\config.toml`, được tạo tự động từ mẫu có chú thích ở lần chạy đầu.

- Lưu file dưới dạng UTF-8 không có BOM.
- Sửa trong file là áp dụng ngay khi lưu; wdock theo dõi thư mục bằng thông báo thay đổi của Windows nên không phải quét định kỳ. File bị lỗi cú pháp sẽ bị bỏ qua (lý do ghi vào `wdock.log`) và wdock giữ cấu hình đang chạy. Khi đang có app toàn màn hình, thay đổi đợi tới lúc thoát app đó mới áp dụng.

| Mục | Thiết lập chính |
|---|---|
| `[appearance]` | `theme` = `"auto"`, `"dark"` hoặc `"light"`; `backdrop` = `"acrylic"` hoặc `"solid"`; `font` = `"auto"` (SF Pro nếu đã cài, không thì Segoe UI Variable) hoặc tên bất kỳ font đã cài; `accent` = `"system"` (màu accent của Windows), `"blue"` hoặc `"#RRGGBB"`; `opacity` tùy chọn (20–100): mức nền che phần phía sau |
| `[performance]` | `renderer` = `"software"` (WARP, khoảng 10 MB, không đánh thức GPU rời) hoặc `"gpu"` |
| `[topbar]` | `height` (30), `monitors` (`"all"`, `"primary"`, `"secondary"` cho mọi màn hình phụ, hoặc số thứ tự như `"2"`, đếm từ trái sang phải), `date_format`, `time_format` |
| `[tray]` | `max_visible`: số icon trước nút tràn (12); `overflow`: các tên file chạy luôn bị đưa vào phần tràn |
| `[dock]` | `icon_size` (32), `hover_effect` (`"magnify"` hoặc `"glass"`), `hover_size` tùy chọn, `magnification` cũ (2.0), `monitors` (mặc định `"all"`; giống top bar, hoặc `"follow"`: một dock duy nhất, chuyển sang màn hình nơi chuột chạm cạnh dưới), `windows` (`"all"` hoặc `"this-monitor"`; bỏ trống thì là `"this-monitor"` khi có dock trên mọi màn hình, còn lại là `"all"`), `auto_hide`, `pinned` |
| `[island]` | `enabled`, `style` (`"island"` hoặc `"notch"`), `notch_width` (200), `lyrics_background_motion`, `file_shelf`, `clipboard_history` (false, chỉ text trong RAM), `widget_order`, `pomodoro_work`, `pomodoro_break`, `notices`, `animate_equalizer`, `monitors` tùy chọn (giống top bar; bỏ trống thì theo top bar) |
| `[game_mode]` | `always`, `never`: tên file chạy (`"cs2.exe"`) luôn bật hoặc không bao giờ bật game mode |
| `[shortcuts]` | `launcher` (`"Win+Alt+Space"`), `overview` (`"Win+Alt+O"`), `clipboard` (`"Win+Alt+V"`), `bookmarks` (`"Win+Alt+J"`); `""` để tắt |

Để Windows cũng dùng font đó, mở wdock settings và bấm **Use font in Windows** (cần quyền admin; đăng xuất rồi đăng nhập lại để áp dụng). wdock thay các họ font Segoe UI và cài trước các file `.ttf`/`.otf` còn thiếu trong `%LOCALAPPDATA%\wdock\fonts`. **Windows default font** trả lại như cũ. SF Pro không được đóng gói sẵn vì Apple không cho phép phân phối lại; xem `fonts\README.md`.

Khi chưa có danh sách ghim riêng, wdock nhập các app từ taskbar Windows theo thứ tự và sao chép shortcut vào thư mục dữ liệu của mình. Các thay đổi sau đó chỉ lưu vào `%LOCALAPPDATA%\wdock\pinned.txt`, không sửa taskbar Windows. Nếu nhập thất bại, wdock tạm dùng danh sách trong cấu hình và thử lại lần khởi động sau. Giao diện Windows dùng để nhập chưa được Microsoft công bố.

Discord, Slack, GitHub Desktop và các app cập nhật bằng cách tạo thư mục phiên bản mới vẫn giữ nguyên chỗ trên dock. wdock ghim chúng theo ID trong Start menu nếu có; khi thư mục đã ghim không còn, ghim chuyển sang ID đó, hoặc sang thư mục cùng kiểu tên có phiên bản mới nhất. Nếu kết quả không rõ ràng, ghim tạm ẩn trong lần chạy đó, vẫn nằm trong `pinned.txt`, và lý do được ghi vào log.

Trong **wdock settings**, chọn **Dock hover** để đổi giữa phóng to và Glass; dùng dấu −/+ ở **Icon size** và **Hover size** để chỉnh kích thước. Đơn vị là pixel độc lập DPI (Windows scale được áp dụng theo từng màn hình). Icon thường từ 16–96, icon khi hover tối đa 192 và không quá 3 lần kích thước thường. `hover_size` chỉ có tác dụng trong chế độ phóng to; khi chưa đặt, `magnification` cũ vẫn được tôn trọng.

Dữ liệu và log nằm trong `%LOCALAPPDATA%\wdock\`:

| File | Nội dung |
|---|---|
| `logs\wdock.log`, `logs\wdock-guard.log` | log (xoay vòng khi vượt 2 MB) |
| `pinned.txt` | app ghim, theo thứ tự trên dock |
| `taskbar.txt` | trạng thái auto-hide gốc của explorer |
| `running` | có mặt khi wdock đang chạy; nếu lần khởi động sau vẫn còn, `wdock.log` ghi rằng lần chạy trước bị kill hoặc crash |
| `tray-hidden.txt`, `tray-shown.txt` | lựa chọn vị trí icon khay trong wdock |
| `bookmarks.toml` | tham chiếu file/thư mục, mục ghim và nhóm; giữ `island-files.txt` cũ làm bản dự phòng khi chuyển dữ liệu |

## Xử lý sự cố

| Sự cố | Cách xử lý |
|---|---|
| Top bar đè lên cửa sổ maximize | wdock tự sửa trong vài giây (xem [Cách hoạt động](#cách-hoạt-động)). Lỗi xảy ra khi bộ quản lý AppBar của explorer bị kẹt, ví dụ sau khi wdock bị khởi động lại liên tục nhiều lần. Nếu vẫn còn, khởi động lại explorer trong Task Manager. |
| wdock bị lag hoặc dock không hiện nữa | Gõ `reload` trong launcher (Win+Alt+Space) hoặc bấm nút đó ở cuối phần cài đặt của wdock. Nếu giao diện không phản hồi, chạy `"%LOCALAPPDATA%\Programs\wdock\wdock.exe" --reload`. Trạng thái lúc đó được ghi vào `wdock.log`. |
| Taskbar của explorer không hiện lại sau khi wdock bị kill | Chạy `"%LOCALAPPDATA%\Programs\wdock\wdock.exe" --restore-taskbar`. |
| Thiếu một icon khay | Khởi động lại app sở hữu icon đó. wdock yêu cầu các app thêm lại icon lúc khởi động và thêm một lần sau 5 giây. |
| Island không có ảnh bìa khi xem video | Trang web không khai báo ảnh bìa. Island sẽ hiện biểu tượng app, và khi mở rộng thì hiện khung hình trực tiếp của cửa sổ. |
| wdock không tự chạy khi đăng nhập | Kiểm tra task `wdock` trong Task Scheduler, hoặc chạy lại `scripts\install.ps1 -NoBuild`. |

## Gỡ cài đặt

```bash
powershell -ExecutionPolicy Bypass -File scripts\uninstall.ps1
```

Script này:

1. Gỡ scheduled task (và mục `Run` của các bản cài cũ).
2. Dừng guard rồi dừng shell.
3. Trả lại taskbar của explorer (và các cửa sổ mà bản cũ còn để ẩn).

`-RemoveFiles` xóa luôn file chạy, `-RemoveData` xóa log, cache và trạng thái. File cấu hình luôn được giữ lại.

## Phát triển

| Lệnh | Mục đích |
|---|---|
| `cargo run --release -- --dev` | chạy kèm supervisor dev, tự khởi động lại khi crash, ghi log vào `wdock-dev.log` |
| `cargo test --release` | chạy unit test |
| `cargo clippy --release --workspace` | kiểm tra lint (hiện không có cảnh báo nào) |
| `cargo build --release -p wdock && cargo build --release -p wdock-setup` | build bộ cài, có nhúng `wdock.exe` (`crates/wdock-setup`) |

Các chế độ dòng lệnh:

| Tham số | Chế độ |
|---|---|
| không có hoặc `--shell` | chạy shell |
| `--guard` | supervisor lúc đăng nhập |
| `--dev` | supervisor dev |
| `--reload` | dựng lại shell đang chạy, hoặc khởi động lại nếu nó bị treo, rồi thoát |
| `--restore-taskbar` | trả lại taskbar của explorer và các cửa sổ đang ẩn, rồi thoát |

Mã nguồn nằm trong `crates/wdock/src`:

| Thư mục | Nội dung |
|---|---|
| `app.rs` | vòng lặp message, phím tắt, game mode, kiểm tra AppBar |
| `ui/` | các thanh Direct2D, dock, island, popup, lớp composition |
| `platform/` | lớp bọc Win32, tray host, AppBar, sự kiện cửa sổ |
| `services/` | âm thanh, mạng và Wi-Fi, nguồn, độ sáng, phiên media, bridge lời bài hát, chỉ mục app, icon |
| `model/` | cấu hình, cửa sổ, khay, pin, tìm kiếm, Pomodoro, hẹn giờ, kệ file của Island |

Ngoài crate: `crates/wdock-setup` (trình cài đặt), `extensions/` (bridge lời bài hát cho Spicetify và extension trình duyệt WDock Lyrics), `scripts/` (cài, gỡ, font Windows). Agent lập trình nên đọc [AGENTS.md](AGENTS.md) trước.

GitHub Actions chạy Clippy (có cảnh báo là build hỏng), các test và test của bridge Spicetify trên Windows cho mỗi pull request và mỗi lần push lên `main`.

Để phát hành: merge commit `Release x.y.z`, rồi push tag `vx.y.z`. Workflow release kiểm tra tag có khớp với version trong `Cargo.toml` không, chạy test, build `wdock-setup-x.y.z.exe`, `wdock-x.y.z-x64.zip` và `SHA256SUMS.txt`, rồi tạo một bản release nháp kèm các file đó. Ghi chú phát hành lấy từ `docs/release-notes/vx.y.z.md` nếu có, không thì dùng ghi chú GitHub tự tạo. Vào trang Releases để công bố bản nháp.

## Kết quả đo

Bản release trên Windows 11, 2 màn hình 1080p.

| Hạng mục | Kết quả |
|---|---|
| Bộ nhớ riêng (shell / guard) | ~17 MB sau khi khởi động, ~18–20 MB sau khi dùng launcher, quick settings và cài đặt / ~1,7 MB |
| CPU khi rảnh | 15–110 ms mỗi 60 giây (dưới 0,2%) |
| CPU khi đang phát media (equalizer chuyển động) | ~16 ms mỗi 60 giây; tải của DWM không đổi |
| CPU khi có app toàn màn hình ở phía trước | 0 ms trong 20 giây; một trận TFT 20 phút: không tốn CPU, bộ nhớ không tăng |
| Thời gian phát hiện F11/toàn màn hình | ~15 ms |
| Rò rỉ (200 lần mở/đóng overview + 20 lần launcher; 30 lần mở launcher) | handle ổn định, GDI 40–43, bộ nhớ dừng ở ~19,5 MB |
| Shell crash | guard khởi động lại sau ~1 giây; icon khay hiện lại, taskbar vẫn ẩn |

## Giấy phép

MIT
