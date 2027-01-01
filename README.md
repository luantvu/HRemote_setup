# HRemote

Điều khiển máy Windows của bạn từ iPhone, iPad hoặc máy Windows khác, qua Tailscale.

## HRemote 4

**[Tải HRemote 4.3.1](https://github.com/luantvu/HRemote_setup/raw/main/v4/HRemote4-4.3.1-setup.exe)** · [Có gì mới](CHANGELOG.md) · [Mã nguồn](v4/source)

1. Cần Windows 10 trở lên và [Tailscale](https://tailscale.com/download) đã đăng nhập trên cả hai thiết bị.
2. Chạy tệp cài đặt. Nếu Windows báo chưa rõ nhà phát hành, bấm Thông tin thêm rồi Vẫn chạy.
3. Mở HRemote 4 trên máy Windows và làm theo cửa sổ hiện ra để lấy địa chỉ mở trên điện thoại.

HRemote 4 chạy song song với HRemote 2, nên cài không làm mất bản cũ. Từ bản này, HRemote 4 tự tìm bản mới trong kho này và chỉ nhận bản có chữ ký của dự án.

HRemote 4 dựng trên [TailRemote](https://github.com/LewisOrton/tailremote) của Lewis Orton và dùng giấy phép AGPL-3.0. Mã nguồn đầy đủ của bản đang đăng nằm ở [v4/source](v4/source), các bước dựng nằm trong [v4.yml](v4/source/.github/workflows/v4.yml).

## HRemote 2

**[Tải HRemote 2.47](https://github.com/luantvu/HRemote_setup/raw/main/HRemote-2.47.zip)** · [Có gì mới](CHANGELOG.md)

1. Tải tệp ZIP ở trên, giải nén rồi mở `HRemote.exe`.
2. Cần Windows 10 trở lên và [Tailscale](https://tailscale.com/download) đã đăng nhập trên cả hai thiết bị.
3. Từ bản 2.17.2, HRemote tự tải và cài bản mới từ kho này.

HRemote chỉ tự cài tệp có chữ ký của dự án, và tự quay về bản cũ nếu bản mới không chạy được.
