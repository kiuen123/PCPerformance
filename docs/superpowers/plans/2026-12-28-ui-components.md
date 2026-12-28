# Kế hoạch tách giao diện thành component

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Viết lại `src/ui` theo component dùng lại được ở nhiều nơi, giao diện không đổi một pixel nào.

**Architecture:** Ba lớp. `components/` là khối vẽ thuần, không biết tới `MetricStore`. `panels/` là khối nghiệp vụ của Dashboard (CPU, RAM, GPU...): mỗi khối có struct dữ liệu riêng và hàm `show`, đặt được ở bất kỳ `Ui` nào. `dashboard.rs` và các `*_view.rs` chỉ còn lấy dữ liệu và xếp bố cục.

**Tech Stack:** Rust 2021, egui/eframe 0.31.1, parking_lot. Không thêm dependency.

**Spec:** Yêu cầu của người dùng ngày 2026-12-28: "viết lại theo cấu trúc component để có thể tái sử dụng ở nhiều nơi, cố gắng giữ nguyên giao diện dashboard". Không có file spec riêng.

## Global Constraints

- Ảnh chụp shape trước và sau mỗi task phải giống hệt nhau (`diff -rq` không in gì). Nếu khác, sửa code; không chụp lại baseline.
- Giữ nguyên mọi con số, thứ tự vẽ và các lệnh `add_space`, kể cả chỗ trông như thừa: `item_spacing` toàn cục là 8 và cộng thêm vào `add_space`.
- Không sửa `collector/`, `buffer/`, `alerts.rs`, `mcp.rs`, `tray.rs`. Không thêm tính năng, không sửa lỗi hiển thị có sẵn.
- `components/` không được import `MetricStore`, `ActiveTab` hay `collector`. `panels/` chỉ đọc store trong `from_store`, không bao giờ ghi.
- Giữ nguyên mọi `Id`/`id_salt` đang có. Không thêm salt cho `ScrollArea`.
- Mỗi component phải có nơi dùng ngay trong task tạo ra nó (clippy chạy với `-D warnings`, nên code thừa sẽ báo lỗi).
- Chữ song ngữ Anh/Việt giữ nguyên từng ký tự. Component nhận chuỗi đã dịch, không tự chọn ngôn ngữ.

## Review Focus

1. Đặt cùng một panel hai lần trong một màn hình: không được báo trùng Id. Test ở Task 3.
2. Đặt panel vào chỗ hẹp (320px): không panic, không cần bố cục Dashboard. Test ở Task 3.
3. Cảm biến thiếu dữ liệu (`None`): vẫn hiện "N/A", không thành 0. Bao phủ bởi trạng thái `multi` ở Task 1.
4. Nút "Chi tiết" và "Xem tất cả" vẫn chuyển tab sau khi panel không còn ghi store. Test ở Task 5.
5. Tổng dung lượng bằng 0 (swap tắt, GPU không rõ VRAM): không chia cho 0, chữ không đổi. Bao phủ bởi trạng thái `empty` và `multi` ở Task 1.

## Cấu trúc file sau khi xong

| File | Trách nhiệm |
|---|---|
| `src/ui/components/mod.rs` | Khai báo module và re-export |
| `components/surface.rs` | `card`, `bento_card`, `sub_card` |
| `components/chart.rs` | Các biểu đồ, lưới và nhãn trục dùng chung |
| `components/bar.rs` | `flat_bar`, `usage_bar`, `Meter`, `core_columns` |
| `components/text.rs` | Kiểu chữ, `trim_name`, `split_row` |
| `components/layout.rs` | Khung trang, chia cột |
| `components/stat.rs` | `stat_cell`, `hero_header`, `stat_grid`, `hero_chart_card`, `rate_cards` |
| `components/dialog.rs` | `confirm` |
| `src/ui/panels/{alerts,cpu,ram,gpu,disk,network,top_processes}.rs` | Bảy khối của Dashboard |
| `src/ui/dashboard.rs` | Chỉ còn bố cục, từ 1140 dòng xuống khoảng 100 |
| `src/ui/widgets.rs` | Xóa |

## Không làm, và lý do

- **`history_view.rs`**: bốn thẻ tự vẽ của nó khác lề hoặc độ rộng với `card`, và nội dung đọc từ file lịch sử thật trên máy nên không chụp ổn định được. Chỉ đổi tên import.
- **`overlay.rs`, `sidebar.rs`, bảng tiến trình**: chỉ dùng một nơi, và cách vẽ riêng gắn với Id. Chỉ đổi tên import nếu có.
- **Các ngưỡng màu và định dạng trông giống nhau nhưng khác**: `process_view.rs:323` dùng ngưỡng 50/15; nhiệt độ có ba kiểu viết (`°C`, ` °C`, một số lẻ). Giữ riêng.
- **Lỗi có sẵn, không sửa ở đây**: overlay tô màu nhiệt độ theo ngưỡng phần trăm (`overlay.rs:82`, `:94`), khác với Dashboard.

## Lệnh kiểm tra

Chạy bằng Git Bash ở thư mục gốc. Biên dịch một lần, rồi chạy các phần độc lập song song.

`VERIFY`:

```bash
cargo test --locked --no-run && {
  UI_SNAPSHOT_DIR=target/ui-snapshots/after cargo test --locked ui_snapshot -- --ignored > target/v1.log 2>&1 & a=$!
  cargo test --locked > target/v2.log 2>&1 & b=$!
  cargo clippy --locked --all-targets -- -D warnings > target/v3.log 2>&1 & c=$!
  wait $a; ra=$?; wait $b; rb=$?; wait $c; rc=$?
  echo "snapshot=$ra tests=$rb clippy=$rc"
  diff -rq target/ui-snapshots/before target/ui-snapshots/after && echo SAME
}
```

Đạt khi in `snapshot=0 tests=0 clippy=0` và `SAME`.

Cách này đã được thử trên một bản sao tạm: 264 ảnh giống hệt nhau qua 5 lần chạy, mỗi lần khoảng 6 giây. Đổi một khoảng cách từ 6 thành 7 làm khác đúng 24 ảnh Dashboard và không ảnh nào khác. Giới hạn: egui in tọa độ với một số lẻ, nên lệch dưới 0,1px không bị phát hiện.

## Phân công

Antigravity viết phần lớn code; Claude giữ phần khó, kiểm tra và commit.

| Task | Antigravity | Claude |
|---|---|---|
| 1 | Step 1-2: dữ liệu mẫu, test `ui_snapshot` | Step 3-6: chụp baseline, thử độ nhạy |
| 2 | Step 1-2: chuyển file, gộp phần lặp | Step 3-4 |
| 3 | Step 2: chuyển nguyên văn bảy panel; màu trong `theme.rs` | Step 1 và 3: test panel độc lập, khóa store, chuyển tab; Step 4-5 |
| 4 | Step 1-3: test đơn vị, component, áp dụng vào CPU và RAM | Step 4-5 |
| 5 | 5a-5d, làm lần lượt | Test điều hướng (làm song song), kiểm tra, commit |
| 6 | Step 1-6 | Step 7-8 |
| 7 | Step 5: đoạn README | Step 1-4 và 6, cùng `rust-reviewer` |

Cách giao mỗi lượt:

- Dùng `agent-desktop` với `--headed`: project "MyCode", chat "PC Performance", model Helium High. Viết prompt thẳng vào chat, không tạo file mới để giao việc.
- Trước mỗi lượt, xem hạn mức tuần và giờ: dưới 10% thì Claude làm phần đó. Ngữ cảnh từ 85% thì chạy lệnh nén trước.
- Mỗi prompt gồm: đường dẫn kế hoạch này, số task và step, danh sách file được sửa, và yêu cầu không commit, không sửa file khác, không chụp lại baseline.
- Mỗi lượt một task. Claude đọc diff và chạy `VERIFY` trước khi commit rồi mới giao task tiếp theo. Nếu ảnh khác, gửi lại đúng dòng khác cho Antigravity sửa; sau hai lần chưa được thì Claude tự sửa.
- Hai bên không sửa cùng một file cùng lúc.

---

### Task 1: Lưới an toàn bằng ảnh chụp shape

**Files:**
- Modify: `src/ui/mod.rs` (module `tests`)

**Interfaces:**
- Produces: test `ui_snapshot` (`#[ignore]`, đọc biến `UI_SNAPSHOT_DIR`); hàm `populate_multi(store: &mut MetricStore)`; thư mục `target/ui-snapshots/before`.

- [ ] **Step 1: Mở rộng dữ liệu mẫu.** Thêm vào `populate`: một mạng `"Ethernet"` có lịch sử RX/TX, `swap_total_bytes` và `commit_total_bytes` khác 0. Viết `populate_multi`, gọi sau `populate`, để có:
  - 2 GPU: GPU 0 đủ mọi cảm biến; GPU 1 không có cảm biến nào, `vram_total_bytes: 0`, `shared_ram_total_bytes: 0`, tên dài 60 ký tự.
  - 3 ổ đĩa: một ổ `active_time_pct: None`, một ổ `drive_letter: None`, một ổ `total_bytes: 0`.
  - 3 mạng có lưu lượng, một mạng không có lịch sử.
  - `swap_total_bytes = 0`, `commit_total_bytes = 0`.
  - 2 cảnh báo có `ts` cố định là `1_600_000_000` và `1_600_086_400` (ngày cũ, để chữ không đổi theo ngày chạy); 1 `LeakSuspect`.

- [ ] **Step 2: Viết test `ui_snapshot`**

```rust
/// Writes every shape of every tab to UI_SNAPSHOT_DIR, to compare the UI before and after a refactor.
/// History is left out: it loads this computer's own records on a worker thread.
#[test]
#[ignore]
fn ui_snapshot() {
    let dir = std::path::PathBuf::from(std::env::var("UI_SNAPSHOT_DIR").expect("set UI_SNAPSHOT_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let store = Arc::new(RwLock::new(MetricStore::new()));
    let mut app = PerfMonApp::new(Arc::clone(&store), LhmClient::new());
    let ctx = Context::default();
    for state in ["empty", "single", "multi"] {
        match state {
            "single" => populate(&mut store.write()),
            "multi" => populate_multi(&mut store.write()),
            _ => {}
        }
        for theme in [AppTheme::Dark, AppTheme::Light] {
            for lang in [AppLanguage::English, AppLanguage::Vietnamese] {
                for tab in [
                    ActiveTab::Dashboard, ActiveTab::Cpu, ActiveTab::Memory, ActiveTab::Gpu, ActiveTab::Disk,
                    ActiveTab::Network, ActiveTab::Processes, ActiveTab::Sensors, ActiveTab::Tools, ActiveTab::Settings,
                ] {
                    {
                        let mut s = store.write();
                        (s.theme, s.language, s.active_tab) = (theme, lang, tab);
                    }
                    for width in [720.0, 1000.0, 1300.0, 1900.0] {
                        let mut text = String::new();
                        for _ in 0..2 { // the second frame is the settled layout
                            let input = egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 3000.0))),
                                time: Some(0.0),
                                ..Default::default()
                            };
                            let out = ctx.run(input, |ctx| app.draw(ctx));
                            text = out.shapes.iter().map(|s| format!("{s:?}\n")).collect();
                        }
                        std::fs::write(dir.join(format!("{state}-{theme:?}-{lang:?}-{tab:?}-{width}.txt")), text).unwrap();
                    }
                }
            }
        }
    }
    app.lhm_client.shutdown();
}
```

- [ ] **Step 3: Chụp baseline hai lần từ code chưa sửa**, vào `target/ui-snapshots/before` và `target/ui-snapshots/before2`.
  Expected: 480 file mỗi thư mục, `diff -rq` giữa hai thư mục không in gì. Mỗi trạng thái chụp bằng một tiến trình riêng (`UI_SNAPSHOT_STATE=empty|single|multi`), chạy song song; bản gốc và bản sau phải chụp cùng cách.
- [ ] **Step 4: Kiểm tra dữ liệu mẫu thật sự hiện ra.** `grep -l "No network adapters active"` chỉ khớp file `empty-*-English-Dashboard-*`; các file `multi-*-English-Dashboard-*` có đủ `Recent alerts`, `Memory keeps growing`, `Disabled / 0 B`, `3 drives`, `Temp N/A`.
- [ ] **Step 5: Thử độ nhạy.** Đổi tạm một `add_space(6.0)` trong `cpu_panel` thành `7.0`, chạy `VERIFY`, phải thấy khác; hoàn lại và thấy `SAME`.
- [ ] **Step 6: Commit** `test: add UI shape snapshots for refactoring`

### Task 2: Chuyển `widgets.rs` thành `components/`

**Files:**
- Create: `src/ui/components/{mod,surface,chart,bar,stat,dialog}.rs`
- Delete: `src/ui/widgets.rs`
- Modify: `src/ui/mod.rs` và mọi file đang gọi `widgets::`

**Interfaces:**
- Produces: mọi hàm cũ, chữ ký không đổi, gọi qua `components::<tên>` (ví dụ `components::card`).

- [ ] **Step 1: Chuyển nguyên văn** từng hàm vào file theo bảng cấu trúc; `mod.rs` re-export bằng `pub use`. Đổi `widgets::` thành `components::` ở mọi nơi gọi.
- [ ] **Step 2: Bỏ phần lặp bên trong**, không đổi chữ ký công khai:
  - `surface.rs`: `fn framed<R>(ui: &mut Ui, fill: Color32, width: f32, radius: u8, margin: f32, add_contents: impl FnOnce(&mut Ui) -> R) -> R` cho cả ba thẻ. Bán kính/lề: `card` 8/14, `bento_card` 4/12, `sub_card` 4/10. Độ rộng nội dung là `(width - 2*margin).max(40.0)`.
  - `chart.rs`: `fn paint_grid(painter: &Painter, rect: Rect, dark: bool)` và `fn paint_axis_labels(painter: &Painter, rect: Rect, labels: [&str; 3], color: Color32)`. Nền `area_sparkline` bo 6, `dual_line_chart` bo 4: giữ khác nhau.
  - Trả câu mô tả "Flat borderless tonal surface card" về đúng hàm `card` (hiện nằm nhầm trên `confirm`).
- [ ] **Step 3: Chạy `VERIFY`.** Expected: đạt, `SAME`.
- [ ] **Step 4: Commit** `refactor: split widgets into components`

### Task 3: Tách bảy panel, bỏ phụ thuộc vào store

**Files:**
- Create: `src/ui/panels/{mod,alerts,cpu,ram,gpu,disk,network,top_processes}.rs`
- Modify: `src/ui/dashboard.rs`, `src/ui/mod.rs`, `src/ui/theme.rs`
- Test: module `tests` trong `src/ui/panels/mod.rs`

**Interfaces:**
- Produces, mỗi panel theo cùng một mẫu:

```rust
pub struct CpuPanel { /* các giá trị mà hàm cũ đang lấy từ store, kèm lang */ }
impl CpuPanel {
    pub fn from_store(store: &MetricStore) -> Self;
    pub fn show(&self, ui: &mut Ui);
}
```

  - `CpuPanel`, `RamPanel`, `GpuPanel`, `DiskPanel`, `NetworkPanel`, `TopProcessesPanel`, `AlertsPanel`.
  - `NetworkPanel::show` và `TopProcessesPanel::show` trả về `bool`: `true` khi bấm "Chi tiết"/"Xem tất cả".
  - `AlertsPanel::is_empty(&self) -> bool`; khoảng cách phía sau do `dashboard.rs` thêm khi panel không rỗng.
- Produces trong `theme.rs`: `COLOR_OK` (34,197,94), `COLOR_WARN` (245,158,11), `COLOR_DANGER` (239,68,68), `COLOR_NET_RX` (96,165,250), `COLOR_NET_TX` (34,197,94); `pub fn color_for_temperature(temp_c: f64) -> Color32` (thân của `temp_safety_color`). `color_for_percent` dùng ba màu đầu.

- [ ] **Step 1: Viết test cho panel độc lập**

```rust
/// A panel needs neither the dashboard around it nor a wide window, and may appear twice.
#[test]
fn panels_draw_anywhere_and_twice() {
    // for `MetricStore::new()` and a store after `populate_multi`, at widths 320.0 and 1200.0:
    //   draw all seven panels twice in one CentralPanel, two frames, collect the text of all shapes
    assert!(!text.contains("First use of"), "{text}");
    assert!(text.contains("CPU |") && text.contains("Top 5 GPU"));
}
```

  Chuyển `populate` và `populate_multi` thành `pub(super)` để dùng chung. Lấy chữ từ shape bằng cách có sẵn trong test `open_menu_survives_a_resort` của `process_view.rs`. Chạy: phải lỗi biên dịch vì chưa có `panels`.
- [ ] **Step 2: Chuyển nguyên văn** từng hàm `*_panel` sang file riêng: khối đọc store thành `from_store`, phần còn lại thành `show`. Chưa rút gọn gì. Hàm phụ `trim_name`, `missing` đặt tạm ở `panels/mod.rs`; `core_grid_dims` và `paint_core_columns` theo `panels/cpu.rs`.
- [ ] **Step 3: Viết lại `dashboard::render`** để tạo panel và xếp chỗ. Đọc bằng `let cpu = CpuPanel::from_store(&store.read());` để khóa được nhả trước khi vẽ. Khi panel mạng hoặc tiến trình trả `true`, ghi `active_tab` sau khi vẽ xong panel đó. Không gọi `store.write()` khi còn giữ khóa đọc.
- [ ] **Step 4: Chạy `VERIFY`.** Expected: đạt, `SAME`, test mới đạt.
- [ ] **Step 5: Commit** `refactor: turn dashboard panels into standalone components`

### Task 4: Component nhỏ dùng chung

**Files:**
- Create: `src/ui/components/text.rs`, `src/ui/components/layout.rs`
- Modify: `src/ui/components/{mod,bar,chart}.rs`, `src/ui/panels/{cpu,ram}.rs`, `src/ui/dashboard.rs`

**Interfaces:**
- Produces:

```rust
// text.rs
pub fn title(ctx: &Context, text: impl Into<String>) -> RichText;      // TITLE, primary, strong
pub fn body(ctx: &Context, text: impl Into<String>) -> RichText;       // BODY, primary
pub fn body_muted(ctx: &Context, text: impl Into<String>) -> RichText; // BODY, secondary
pub fn meta(ctx: &Context, text: impl Into<String>) -> RichText;       // META, secondary
pub fn trim_name(name: &str, max_chars: usize) -> String;
/// Left content, then right-aligned content on the same line.
pub fn split_row<R>(ui: &mut Ui, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui) -> R) -> R;

// layout.rs
pub fn column_width(available: f32, gap: f32, columns: usize) -> f32;  // (available - gap*(n-1)) / n
/// Two blocks side by side with the given widths, or stacked with `gap` between them when `widths` is None.
pub fn responsive_pair(ui: &mut Ui, gap: f32, widths: Option<(f32, f32)>, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui));

// bar.rs
pub struct Meter { pub label: String, pub percent: Option<f64>, pub percent_text: Option<String>, pub color: Color32, pub value: String }
/// Two labelled bars in equal columns, 12 apart.
pub fn meter_pair(ui: &mut Ui, bar_height: f32, min_column: f32, meters: [Meter; 2]);
pub fn core_columns(ui: &mut Ui, values: &[f64]);

// chart.rs
/// Full-width 0 to 100% area chart with axis labels.
pub fn percent_chart(ui: &mut Ui, data: &[DataPoint], color: Color32, height: f32);
```

- [ ] **Step 1: Viết test đơn vị**
  - `trim_name_counts_characters`: `trim_name("Tiến trình", 10) == "Tiến trình"`, `trim_name("Tiến trình", 8) == "Tiến ..."`.
  - `column_width_leaves_room_for_gaps`: `column_width(100.0, 10.0, 2) == 45.0`, `column_width(100.0, 10.0, 1) == 100.0`.
  - `core_grid_is_balanced` (cho `core_grid_dims` hiện có): `(0, 900.0) -> (1, 0)`, `(16, 760.0) -> (16, 1)`, `(16, 700.0) -> (8, 2)`, `(28, 900.0) -> (14, 2)`, `(48, 900.0) -> (16, 3)`, `(128, 900.0) -> (32, 4)`.
- [ ] **Step 2: Chạy test**, phải lỗi vì chưa có hàm.
- [ ] **Step 3: Viết component và dùng ngay** trong panel CPU, RAM và `dashboard.rs`.
  - `split_row` là `horizontal` + `with_layout(right_to_left(Align::Center))`; kiểu chữ do nơi gọi quyết định.
  - `Meter.percent_text = None` thì không vẽ phần trăm (swap/commit khi tổng bằng 0). `percent = None` vẽ thanh rỗng.
  - RAM gọi `meter_pair(ui, 3.0, 80.0, ..)`; GPU ở Task 5a gọi `meter_pair(ui, 4.0, 70.0, ..)`.
  - Chuyển `trim_name` từ `panels/mod.rs` và `core_columns` từ `panels/cpu.rs` về `components`.
- [ ] **Step 4: Chạy `VERIFY`.** Expected: đạt, `SAME`.
- [ ] **Step 5: Commit** `refactor: add shared text, layout and meter components`

### Task 5: Áp dụng cho các panel còn lại

Bốn phần độc lập, mỗi phần một nhóm file; Claude viết test điều hướng cùng lúc. Không sửa `components/`; nếu component thiếu gì, dừng và báo lại.

**Interfaces:**
- Consumes: toàn bộ Interfaces của Task 4.

- [ ] **5a `panels/gpu.rs`:** tách `fn gpu_unit(ui: &mut Ui, gpu: &GpuReading, index: usize, only_one: bool, is_en: bool)`, đổi tuple 9 phần tử thành `struct GpuReading` có tên trường; dùng `split_row`, `percent_chart` (cao 68), `meter_pair`.
- [ ] **5b `panels/disk.rs`:** tách `fn disk_tile(ui: &mut Ui, disk: &DiskInfo, history: &[DataPoint], width: f32, unit: NetworkUnit)`; dùng `column_width`, `split_row`, `percent_chart` (cao 54).
- [ ] **5c `panels/network.rs`:** tách `fn interface_tile(ui: &mut Ui, iface: &NetworkInterfaceInfo, rx: &[DataPoint], tx: &[DataPoint], width: f32, unit: NetworkUnit, is_en: bool)`; dùng `column_width`, `split_row`.
- [ ] **5d `panels/top_processes.rs`, `panels/alerts.rs`:** thay `mode: u8` bằng `enum TopMetric { Cpu, Gpu, Ram }`; tách `fn process_column(...)`; dùng `split_row` và kiểu chữ chung.
- [ ] **Test điều hướng** trong `src/ui/mod.rs`, `dashboard_buttons_open_their_tab`: vẽ Dashboard tiếng Anh với `populate`, bấm vào vị trí chữ `Details` rồi kiểm tra `active_tab == ActiveTab::Network`; làm lại với `View all` và `ActiveTab::Processes`. Theo cách bấm của `open_menu_survives_a_resort`.
- [ ] **Chạy `VERIFY`.** Expected: đạt, `SAME`.
- [ ] **Commit** `refactor: build remaining dashboard panels from components`

### Task 6: Dùng component ở các trang chi tiết

**Files:**
- Modify: `src/ui/{cpu,memory,gpu,disk,network,sensors,process,tools,settings}_view.rs`, `src/ui/components/{layout,stat}.rs`

**Interfaces:**
- Produces:

```rust
// layout.rs
/// Page margin of the detail tabs (20 at the sides, 16 above and below).
pub fn page<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> R;
/// `page` with a vertical scroll area inside.
pub fn scroll_page<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> R;

// stat.rs
pub struct Stat<'a> { pub label: &'a str, pub value: String, pub caption: String }
/// Cells of 54 height, 12 apart: `wide_columns` of them from `breakpoint` width on, otherwise 2.
pub fn stat_grid(ui: &mut Ui, breakpoint: f32, wide_columns: usize, stats: &[Stat]);
pub fn hero_chart_card(ui: &mut Ui, data: &[DataPoint], color: Color32, height: f32, caption: &str);
pub struct Rate<'a> { pub label: &'a str, pub value: String, pub data: &'a [DataPoint], pub color: Color32, pub caption: Option<&'a str> }
pub fn rate_cards(ui: &mut Ui, card_height: f32, chart_height: f32, rates: [Rate; 2]);
```

- [ ] **Step 1: `scroll_page`** cho cpu, memory, gpu, disk, network, sensors, settings; **`page`** cho process và tools. `ScrollArea` không có salt, đúng như hiện tại.
- [ ] **Step 2: `hero_chart_card`** với chiều cao cpu 210, memory 220 (màu `COLOR_ACCENT_VIOLET`), gpu 200, disk 170; các trang khác dùng `COLOR_ACCENT`.
- [ ] **Step 3: `stat_grid`** với cpu 640/5, gpu 600/4, memory 560/4.
- [ ] **Step 4: `rate_cards`** với disk 130/64 không chú thích, network 160/94 có chú thích.
- [ ] **Step 5: `split_row` và kiểu chữ chung** ở những dòng nhãn trái/giá trị phải của chính các file này. Giữ nguyên kiểu chữ từng bên.
- [ ] **Step 6: Không đụng** khung tự vẽ ở `tools_view.rs:302` và `:404`: đổi sang `card` có thể làm đổi độ rộng.
- [ ] **Step 7: Chạy `VERIFY`.** Expected: đạt, `SAME`.
- [ ] **Step 8: Commit** `refactor: build detail tabs from shared components`

### Task 7: Kiểm tra cuối

- [ ] **Step 1:** `rust-reviewer` xem toàn bộ diff, chú ý khóa đọc/ghi store và Id của egui.
- [ ] **Step 2:** `grep -rn "MetricStore\|ActiveTab\|collector::" src/ui/components` không in gì; `grep -rn "widgets::" src` không in gì.
- [ ] **Step 3:** Chạy `VERIFY` lần cuối với baseline chụp ở Task 1.
- [ ] **Step 4:** Mở app thật, so Dashboard với bản trước ở hai kích thước cửa sổ, cả nền sáng và tối; bấm "Chi tiết", "Xem tất cả", cuộn trang, đổi ngôn ngữ. Đây là phần ảnh chụp shape không bao phủ: cuộn, rê chuột, GPU thật.
- [ ] **Step 5:** Thêm vào `README.md` một đoạn ngắn về ba lớp và lệnh chụp ảnh.
- [ ] **Step 6: Commit** `docs: describe the UI component layers`
