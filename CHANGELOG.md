## 4.3.1

- Từ iPhone, iPad bấm và gõ được vào cửa sổ chạy bằng quyền quản trị, ví dụ Task Manager, khi HRemote 4 trên máy đích được cài kèm phần Mở khóa từ xa. Ai vào được HRemote 4 của bạn cũng bấm được các cửa sổ đó.
- Máy không cài phần đó thì báo rõ cửa sổ nào đang chặn thao tác.

## 4.3.0

- Biểu tượng HRemote 4 ở khay có mục Máy của tôi, trình chiếu, mở khóa: cửa sổ của HRemote 3 nay chạy trong HRemote 4, gồm phân hệ trình chiếu, cài phần Mở khóa và điều khiển một máy Windows khác cùng tài khoản Tailscale.
- Thiết lập trình chiếu đã có từ bản trước được mang sang.
- Phần công cụ trên máy đích vừa bị tắt thì vẫn bấm và gõ được, chỉ tạm thời không gõ dấu. Bản chạy như dịch vụ tự mở lại phần đó.
- Mở địa chỉ gốc bằng http thì được chuyển sang https.
- Cửa sổ chạy bằng quyền quản trị, ví dụ Task Manager, vẫn không bấm được từ iPhone và iPad.
- Chưa thử với máy chiếu thật và với hai máy Windows thật.

## 4.2.1

- Mở khóa Windows từ xa: máy đích tự gõ mật khẩu đã lưu khi bạn bắt đầu điều khiển, hoặc bấm nút Mở khóa máy đích. Cần phần Mở khóa đã cài trước đó.
- Cài HRemote 4 kèm phần chạy như dịch vụ thì xem và gõ được ngay ở màn hình khóa.
- Nếu địa chỉ Tailscale của máy chưa có dịch vụ nào khác dùng, HRemote 4 mở được bằng địa chỉ đó mà không cần :7543.
- Màn hình máy đích không còn nháy đổi cỡ liên tục khi chưa nối được hình.
- Chưa thử trên iPhone, iPad thật.

## 4.2.0

- iPhone và iPad dùng lại giao diện và cách thao tác của HRemote 2: cử chỉ một ngón và hai ngón, bàn phím riêng, thanh nút, bảng Thêm, cỡ màn hình, điều khiển riêng một ứng dụng. Phần hình vẫn là của HRemote 4.
- Nút Ảnh mở Phím tắt của iPhone dùng được lại.
- Có thêm công tắc Nghe tiếng máy đích trong Tùy chỉnh, tắt sẵn.
- Trình duyệt trên máy tính vẫn dùng trang của bản 4.1, nay ở địa chỉ /viewer.
- Chưa mở khóa Windows từ xa được trên HRemote 4.
- Mới thử trên iPhone, iPad giả lập.

## 4.1.1

- Bản mới dựng trên nhân của TailRemote: hình truyền thẳng qua WebRTC, nén bằng card đồ họa. Đo trên máy thật được 60 hình/giây.
- Giữ điều khiển riêng một ứng dụng, gửi ảnh và tệp vào ứng dụng đang mở, quét giấy tờ, nhập bằng giọng nói, bàn phím Telex, phím tắt tự cài.
- Tự tìm bản mới có chữ ký; tự chạy lại khi bị treo hoặc tắt ngang.
- Chưa có Trình chiếu và nút Ảnh mở Phím tắt của iPhone; cần thì dùng tiếp HRemote 2.
- Máy đang dùng HRemote 2 phải cài bản này bằng tay một lần.
- Chưa thử trên iPhone, iPad thật và qua mạng di động.

## 2.47

- Máy đích chụp màn hình qua card đồ họa và gửi ngay khi có hình mới, nên hình trên iPhone và iPad ra dày hơn khi cuộn hay xem nội dung chuyển động.
- Card không hỗ trợ, màn hình xoay dọc hoặc card không trả lời thì tự dùng cách chụp cũ.
- Đo độ mượt khi vuốt ghi rõ số đo của lần khựng lâu nhất, và có chụp qua card hay không.
- Chưa thử trên iPhone, iPad thật.

## 2.46

- Điều khiển từ iPhone, iPad thì màn hình đang xem trên máy đích tự về 1920 × 1080. Không còn điện thoại nào xem khoảng một phút, hoặc HRemote thoát, thì màn hình về cỡ gốc.
- Chọn cỡ khác trong Cỡ màn hình thì dùng cỡ đó tới hết lần điều khiển. Công tắc Tự về 1920 × 1080 bật sẵn, tắt được trên từng thiết bị.
- Màn hình không nhận 1920 × 1080, hoặc máy đang trình chiếu, thì giữ nguyên. Điều khiển từ máy Windows khác không đổi gì.
- Chưa thử đổi độ phân giải trên Windows thật.

## 2.45

- iPad có bàn phím rời: không hiện bàn phím ảo khi iPad có trackpad hoặc khi vừa gõ phím thật. Gõ được tiếng Việt kiểu Telex, nút VI/EN nằm trên thanh. Bấm Bàn phím vẫn gọi được bàn phím ảo. Chọn Tự nhận, Luôn dùng, Tắt trong Thêm, Tùy chỉnh.
- Nút Cỡ hình trên iPad (iPhone thì trong Thêm): ba cỡ máy đích hợp với khung hình đang dùng, như iPad Pro 11 inch. Không thấy hình ở cỡ mới thì máy đích tự về cỡ cũ.
- Thêm Lấp đầy và Thu gọn thanh nút.
- Danh sách cỡ có thêm các cỡ 3:2 và 4:3 nếu màn hình máy đích nhận được.
- Chưa thử trên iPad và Windows thật.

## 2.44

- Tự mở khóa máy đích: chờ tới khi thấy ô mật khẩu rồi mới gõ, thay vì gõ sau 1,5 giây.
- Chưa thấy ô mật khẩu thì không gõ, và tự thử lại tối đa ba lần khi vẫn có người xem.
- Lần trước không mở được máy thì điện thoại và cửa sổ điều khiển có nút thử lại mật khẩu đã lưu.
- hremote.log ghi các bước mở khóa, không ghi mật khẩu.
- Máy đã cài phần Mở khóa cần làm một lần: mở HRemote trên máy đó, vào Cài đặt, bấm Cài lại (Windows hỏi quyền quản trị). Mật khẩu đã lưu được giữ.
- Chưa thử trên màn hình khóa Windows thật.

## 2.43

- Nhập bằng giọng nói: nút micro trên bàn phím HRemote của điện thoại. Google nhận tiếng nói, thêm dấu câu rồi gõ thẳng sang máy đích; đọc xong có thể nói để sửa câu.
- Cần một khóa Google của riêng bạn, cài một lần trong Thêm, Tùy chỉnh, Nhập bằng giọng nói. Khóa được mã hóa và chỉ nằm trên máy đích. Chưa cài khóa thì tính năng không gửi gì đi.
- Khi dùng, đoạn đọc được gửi tới Google. Ở gói miễn phí, Google được dùng nội dung để cải thiện sản phẩm, nên đừng đọc nội dung cần giữ kín.
- Dán vào ô cài đặt trong trang không còn bị gõ sang máy đích.
- Chưa thử nhận tiếng nói với Google thật và trên iPhone thật.

## 2.42

- Nút kẹp giấy dưới bàn phím trên điện thoại đổi thành nút Quét giấy tờ, bấm là vào thẳng trang quét.
- Kèm tệp vẫn có trong bảng Thêm.

## 2.41

- Vuốt để cuộn trên điện thoại đều tay hơn: quãng cuộn được rải đều trên máy đích, không dồn thành từng cục.
- Đang cuộn thì hình tạm giảm nét cho kịp, dừng tay là nét lại.
- Thêm mục Đo độ mượt khi vuốt (Thêm, Tùy chỉnh): hiện số đo sau mỗi cú vuốt để biết chỗ nào còn chậm.
- Bánh xe chuột từ cửa sổ điều khiển trên máy Windows khác giữ nguyên từng nấc.
- Chưa thử trên iPhone và Windows thật.

## 2.40

- Điều khiển từ điện thoại: hình mượt hơn khi cuộn hoặc xem nội dung chuyển động. Trang xin sẵn vài hình kế tiếp, không chờ từng hình một. Vẫn dùng Safari như cũ, không phải cài gì thêm.
- Cửa sổ điều khiển từ máy Windows khác giữ nguyên như trước.
- Chưa thử trên iPhone và Windows thật.

## 2.39

- Quét giấy tờ: sửa lỗi báo không đọc được ảnh khi đổi kiểu ảnh ở phần xem lại. Các bản đã quét trước đây vẫn mở và chỉnh được.
- Chỉnh không xong thì nút chọn quay về đúng kiểu của hình đang hiện.
- Kiểu Màu dịu hơn trên thẻ in màu, giữ hoa văn và màu da.
- Chưa thử trên iPhone thật.

## 2.38

- Quét giấy tờ: xóa bóng tay, vết nám và dải mặt bàn lọt vào mép giấy. Chỉ sửa đúng các vùng đó, chỗ khác giữ nguyên.
- Con dấu, ô bảng tô xám và giấy màu được giữ lại.
- Chữ bị che kín hẳn thì không khôi phục được.
- Chưa thử trên iPhone thật.

## 2.37

- Quét giấy tờ, mục Đã quét: xem lại các bản đã quét trên điện thoại, sửa góc, xoay, đổi kiểu ảnh, thêm hoặc bớt trang.
- Chỉnh xong thì chọn Cập nhật tệp cũ hoặc Lưu thành tệp mới. Tệp trên máy đích đã bị sửa tay thì không bị đè.
- Lưu bản quét vào ứng dụng Tệp của iPhone bằng một lần bấm sau khi lưu.
- Chọn lưu PDF hoặc ảnh rời từng trang ngay ở phần xem lại.
- Chọn nơi lưu có thêm iCloud Drive và OneDrive nếu máy đích có cài.
- Chưa thử trên iPhone thật và Windows thật.

## 2.36

- Quét giấy tờ: mở máy ảnh ở 12 MP khi điện thoại cho phép, tự giữ ảnh nét hơn giữa ảnh chụp và khung hình.
- Nút Camera mới: chụp bằng ứng dụng Camera của iPhone rồi cắt, nắn và làm sạch như thường.
- Lưu trang ở độ phân giải cao hơn, mép chữ mịn hơn. Tệp vì thế nặng hơn.
- Phần xem lại ghi rõ ảnh lấy từ đâu và cỡ bao nhiêu.
- Chưa thử trên iPhone thật.

## 2.35

- Quét giấy tờ: chữ đen đều cả ở góc bị bóng hoặc đèn hắt, nét chữ gọn hơn.
- Giấy hơi vênh thì dòng chữ được nắn thẳng theo.
- Kiểu Ảnh gốc chỉ áp cho trang đang xem; trang sau vẫn được làm sạch.
- Chưa thử lại trên iPhone thật.

## 2.34

- Quét giấy tờ bằng điện thoại: mở Thêm, Quét giấy tờ. Máy ảnh tự nhận ra tờ giấy, tự chụp khi giữ yên, cắt viền, nắn phẳng và làm sạch nền.
- Nhiều trang ghép thành một PDF, tìm và chép được chữ tiếng Việt; hoặc lưu mỗi trang một ảnh.
- Lưu thẳng vào thư mục chọn sẵn trên máy đích (mặc định: Tài liệu, Quét HRemote). Không đè tệp cũ.
- Ảnh chỉ được xử lý trên điện thoại và gửi về máy đích.
- Gói cài lớn hơn trước, khoảng 20 MB, nên lần cập nhật này tải lâu hơn.
- Chưa thử trên iPhone thật và Windows thật.

## 2.33

- Trình chiếu (vẫn tắt sẵn): chuột trên máy đang dùng không còn phụ thuộc vào việc vẽ hình của khung nhỏ, nên không bị khựng theo khi khung đang mở.
- Đưa chuột nhanh ra khỏi khung thì con trỏ không còn bị kéo ngược về máy chiếu.
- Chưa thử trên Windows thật với máy chiếu thật.

## 2.32

- Trình chiếu (vẫn tắt sẵn): bấm Chọn vùng rồi bấm vào một cửa sổ, ứng dụng đó mở đầy màn trên máy chiếu. Máy đang dùng có một khung nhỏ để xem, bấm và gõ; đổi cỡ khung không ảnh hưởng máy chiếu.
- Dừng chiếu thì cửa sổ về chỗ cũ.
- Kéo chọn một vùng vẫn như bản trước.
- Bấm vào cửa sổ đang bị cửa sổ khác che một phần vẫn chọn đúng cửa sổ đó.
- Chưa thử trên Windows thật với máy chiếu thật.

## 2.31

- Trình chiếu (vẫn tắt sẵn): chọn vùng trong một cửa sổ thì vùng đó đi theo cửa sổ. Dời, đổi cỡ hoặc để cửa sổ khác che lên thì máy chiếu vẫn hiện đầy, bạn cứ làm việc khác trên máy.
- Thu nhỏ cửa sổ thì máy chiếu giữ hình cuối. Đóng cửa sổ thì máy chiếu hiện hình nền.
- Chrome, Edge bị che kín hoàn toàn cũng giữ hình cuối; để hở một góc là hình chạy tiếp.
- Chưa thử trên Windows thật với máy chiếu thật.

## 2.30

- Trình chiếu (vẫn tắt sẵn): nút Vẽ trên thanh điều khiển, vẽ lên vùng đang chiếu bằng bộ công cụ của HKeys, máy chiếu hiện theo.
- Chép hoặc lưu được hình đã vẽ.
- Chưa thử với máy chiếu thật.

## 2.29

- Trình chiếu (vẫn tắt sẵn): kéo chọn vùng hoặc bấm vào một cửa sổ để chiếu trực tiếp.
- Thanh điều khiển khi chiếu có Tạm dừng, Nền chờ, Chọn vùng, Chụp nền chờ, Dừng chiếu.
- Chụp nhanh một vùng màn hình làm nền chờ.
- Rút máy chiếu quá 15 phút thì HRemote khóa lại máy và tự cập nhật như thường.
- Chưa thử với máy chiếu thật.

## 2.28

- Thêm mục Trình chiếu, tắt sẵn: phủ máy chiếu bằng hình nền có ảnh, logo, tên cơ quan, tên cuộc họp và đồng hồ, không để lộ màn hình làm việc.
- Khi dừng chiếu, HRemote trả lại chế độ màn hình như trước.
- Trong lúc chiếu, HRemote không tự cập nhật và không tự khóa máy.
- Chưa thử với máy chiếu thật.

## 2.27

- iPhone: nút Ảnh có thể vào thẳng thư viện qua ứng dụng Phím tắt. Mặc định tắt, bật trong Thêm, Tùy chỉnh.

## 2.26

- Nút Ứng dụng trên điện thoại: chọn một ứng dụng để điều khiển riêng, vừa màn hình điện thoại.
- Claude có thêm nút phiên mới, đổi phiên, chế độ, mô hình, dừng.

## 2.25

- HRemote tự chạy lại khi bị treo hoặc dừng đột ngột.
- Tự bật lại kết nối Tailscale nếu bị mất.
- Công tắc mới trong Cài đặt: Giữ máy thức khi cắm điện, mặc định bật.

## 2.24

- Điều khiển từ máy Windows khác: mọi tổ hợp Ctrl, Alt, phím Windows và Print Screen sang máy đích. Ctrl + Alt + Home để về máy đang ngồi.
- Chép tệp có thanh tiến trình: phần trăm, tốc độ, thời gian còn lại, nút Dừng. Gửi ảnh, tệp từ điện thoại cũng có.
- Khi không thấy được màn hình máy đích, HRemote nói đúng lý do, không còn báo nhầm hộp thoại quản trị.
- Tự đóng trình bảo vệ màn hình khi đang có người xem.

## 2.23

- Điện thoại: trong hàng phím mặc định, Chọn hết đứng ngay sau Dán.

## 2.22

- Điện thoại: chọn được kiểu thao tác, có hình mô phỏng (Thêm, Tùy chỉnh, Kiểu thao tác).
- Kéo một ngón: cuộn nếu chỗ đó cuộn được, không thì dời hình. Bấm đúp, giữ rồi rê để phóng to, thu nhỏ.
- Thao tác hai ngón dễ nhận hơn. Hàng phím có thứ tự mặc định mới.

## 2.21

- Điện thoại: tự sắp xếp hàng phím phía trên bàn phím (Thêm, Tùy chỉnh, Sắp xếp hàng phím).

## 2.20

- Điện thoại: kéo dọc để phóng to thu nhỏ, kéo ngang để dời hình.
- Bấm đúp, lần thứ hai giữ rồi rê để cuộn dọc hoặc ngang. Cuộn hai ngón mượt hơn.
- Giữ phím cách để đổi EN/VI. Phím Xuống dòng nằm ở cuối hàng.
- Nút Album và nút Kèm tệp: tệp được dán thẳng vào ứng dụng đang mở.

## 2.19

- Giao diện mới trên Windows: menu bên trái gồm Máy của tôi, Ghép thiết bị và Cài đặt.
- Giao diện mới trên điện thoại: bảng Thêm và các màn hình trạng thái.
- Bảng Cài đặt mới trong cửa sổ đang điều khiển.

## 2.18

- Hiện phần trăm tải và trạng thái khi cập nhật: trong cửa sổ HRemote, trên điện thoại và trên máy đang điều khiển.
- Bấm chuột phải vào biểu tượng cạnh đồng hồ để xem phiên bản và cập nhật ngay lên bản mới nhất.
- Có công tắc Tự cập nhật bản mới trong thẻ Máy này.
- Logo mới: màn hình máy tính và con trỏ chuột.
- Sửa nút Mở khóa máy đích và các nút nổi trên hình ở điện thoại để không bấm lọt xuống máy đích.

## 2.17.2

- HRemote tự tải và cài bản mới từ kho này, không phải tải ZIP bằng tay nữa.
- Mở khóa màn hình máy đích từ xa (cài phần Mở khóa một lần trên máy đích). Máy vẫn được khóa lại sau khi HRemote cập nhật.
- Hai máy điều khiển lẫn nhau không còn bị hình chồng hình.

