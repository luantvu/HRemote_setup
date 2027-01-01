#!/usr/bin/env bash
# Phát hành một bản HRemote (Rust) lên nhánh main của kho công khai luantvu/HRemote_setup.
# Các máy đang chạy HRemote, kể cả bản Go 2.47, tự tải bản đó trong vòng khoảng 10 phút.
#
#   rust/release.sh khoa.key ghi-chu.md --build    chỉ thử, dựng và ký vào rust/dist/
#   rust/release.sh khoa.key ghi-chu.md            rồi phát hành
#
# Khóa ký chỉ nằm trên máy dựng bản, không bao giờ đưa lên GitHub.
set -euo pipefail
key=$(realpath "$1") notes=$(realpath "$2") mode=${3:-}
cd "$(dirname "$0")"
root=$PWD win=x86_64-pc-windows-gnu
who=$(git config user.name) mail=$(git config user.email)
repo=luantvu/HRemote_setup

ver=$(sed -n 's/^pub const VERSION: &str = "\([0-9.]*\)";$/\1/p' src/server.rs)
[ -n "$ver" ] || { echo "không đọc được phiên bản trong src/server.rs"; exit 1; }
for f in Cargo.toml windows.manifest; do
  grep -q "version *= *\"$ver\.0" "$f" || { echo "$f chưa đổi sang bản $ver"; exit 1; }
done
[ -s "$notes" ] || { echo "thiếu ghi chú phát hành"; exit 1; }
if [ -n "$(git status --porcelain)" ]; then echo "còn thay đổi chưa commit"; exit 1; fi

cargo test --lib
cargo test --lib --no-run --target $win # chạy phần này trong Wine hoặc Windows, xem README
node --test ../scan_core_test.mjs

mkdir -p dist
cargo build --release --target $win --bin HRemote
zip="dist/HRemote-$ver.zip"
cargo run --release --bin sign -- "$key" target/$win/release/HRemote.exe "$ver" "$zip"
HREMOTE_RELEASE="$PWD/$zip" cargo test --lib release_file
echo "đã dựng rust/$zip"
[ "$mode" = --build ] && exit 0

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git clone -q "https://github.com/$repo" "$work/repo"
cd "$work/repo"
git checkout -q main
if [ -e "HRemote-$ver.zip" ]; then echo "bản $ver đã đăng rồi, hãy tăng số phiên bản"; exit 1; fi
cp "$root/$zip" .
echo "$ver" > version.txt
{ echo "## $ver"; echo; cat "$notes"; echo; [ ! -f CHANGELOG.md ] || cat CHANGELOG.md; } > new.md
mv new.md CHANGELOG.md
sed -i -E "s/HRemote-[0-9.]+\.zip/HRemote-$ver.zip/g; s/Tải HRemote [0-9.]+/Tải HRemote $ver/" README.md
# Giữ ba bản gần nhất để còn tải lại được bản cũ.
ls HRemote-*.zip | sort -V | head -n -3 | xargs -r git rm -q --
git add -A
git -c user.name="$who" -c user.email="$mail" commit -qm "HRemote $ver"
git push -q origin main
echo "đã đăng https://github.com/$repo/blob/main/HRemote-$ver.zip"
