# HRemote 4

Bản HRemote dựng trên nhân của [TailRemote](https://github.com/LewisOrton/tailremote) 2.0 của Lewis Orton: chụp màn hình bằng card đồ họa, nén HEVC/H.264 bằng phần cứng, truyền thẳng qua WebRTC (TailRTC) và chỉnh chất lượng theo mạng (TailVision).

## Giấy phép

TailRemote dùng giấy phép AGPL-3.0, nên toàn bộ thư mục `v4/` cũng theo AGPL-3.0 (xem `LICENSE`, `THIRD_PARTY_LICENSES.md`). Dùng riêng trên máy của mình thì không phải làm gì thêm. Nếu đưa bản cài cho người khác hoặc đăng công khai thì phải công khai cả mã nguồn của bản đó.

## Khác với TailRemote

- Đổi tên, biểu tượng, và mọi định danh trên Windows (dịch vụ, khóa registry, thư mục dữ liệu, tên tiến trình) thành `HRemote4`, để chạy song song với HRemote cũ và với TailRemote gốc.
- Cổng riêng: 27581 (nhân), 7543 (Tailscale Serve), 7544 (kết nối trực tiếp), 17591 (phần phụ), vì TailRemote giữ 17581, 7443 và 7444.
- Chỉ còn tiếng Việt (mặc định) và tiếng Anh; bản dịch đi kèm, không tải từ mạng.
- Không hỏi máy chủ cập nhật của TailRemote. Bản mới lấy từ kho HRemote_setup và phải có chữ ký (`windows/sign-update.py`).
- Chỉ giữ phần máy chủ Windows và trang web; bỏ phần macOS và Linux.
