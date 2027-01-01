# HRemote viết bằng Rust (từ bản 3.0)

Thay cho bản Go ở thư mục gốc, giữ đủ tính năng của 2.47. Trang web (`../remote.html`, `../scan/`), biểu tượng và tệp Go vẫn ở chỗ cũ; bản Rust dùng chung trang web và biểu tượng, nên sửa một chỗ là cả hai cùng đổi. Mã Go chỉ xóa sau khi bản Rust đã chạy tốt trên máy thật.

Không đổi: tệp cài đặt, lệnh HTTP, cách hai máy Windows nói chuyện với nhau, tham số dòng lệnh, gói cập nhật và khóa ký. Vì vậy 2.47 tự lên 3.0 được, hai bản điều khiển lẫn nhau được, và phần Mở khóa cài từ 2.47 dùng tiếp, không phải cài lại.

## Dựng

    rustup target add x86_64-pc-windows-gnu      # và cài mingw-w64
    cargo test --lib                             # phần chung, chạy trên Linux
    cargo build --release --target x86_64-pc-windows-gnu --bin HRemote
    ./release.sh khoa.key ghi-chu.md --build     # thử, dựng, ký vào dist/

Đổi phiên bản ở ba chỗ: `VERSION` trong `src/server.rs`, `Cargo.toml`, `windows.manifest`. Luôn dùng `sign` của thư mục này: nó còn ghi vào tệp chạy bảng khiến Windows chỉ nạp DLL từ System32.

Kiểm thử phần Windows: `cargo test --lib --no-run --target x86_64-pc-windows-gnu`, rồi chạy tệp .exe vừa dựng trên Windows hoặc trong Wine. Trong Wine `files::both_ways` luôn hỏng, bản Go cũng vậy.

## Mã ở đâu

- `src/*.rs`: phần chung, không phụ thuộc Windows. `src/present/`: phép tính của phần trình chiếu.
- `src/sys/win/`: mọi thứ gọi Windows. `desk.rs`, `tap.rs` (chụp màn hình, chuột, phím), `panel*.rs` (cửa sổ chính), `view*.rs`, `job.rs` (cửa sổ điều khiển máy khác, chép tệp), `lock.rs` (Mở khóa), `stage.rs`, `cast.rs`, `pane.rs`, `seat.rs`, `ink.rs` (trình chiếu).
- `src/sys/win/fault.rs`: ghi `crash.txt` khi chương trình truy cập sai bộ nhớ, tiến trình canh sẽ mở lại.
- `src/sys/win/trust.rs`: Windows tự kiểm tra chứng chỉ HTTPS, không hỏi danh sách thu hồi, như bản Go.
- `src/tests/` và `src/sys/win/stage_tests.rs`: kiểm thử.

## Chưa thử được trong Wine

Chụp qua card đồ họa (DXGI), hình ghép của Windows khi chiếu cửa sổ (DWM), màn hình khóa thật, máy chiếu thật, iPhone và iPad thật.
