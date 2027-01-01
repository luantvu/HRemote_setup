#!/usr/bin/env bash
# Đăng một bản HRemote 4 vào kho công khai: bộ cài, latest.json đã ký và đúng mã nguồn của bản đó
# (giấy phép AGPL buộc đăng kèm). Không đụng tới version.txt của bản 2.x.
#   v4/publish.sh <khóa.pem> <setup.exe> <commit đã dựng ra setup.exe> <ghi chú> <thư mục HRemote_setup đang ở nhánh main>
set -euo pipefail
key=$1 setup=$(realpath "$2") commit=$3 notes=$4 out=$(realpath "$5")
here=$(cd "$(dirname "$0")" && pwd)
version=$(git -C "$here" show "$commit:v4/windows/CMakeLists.txt" | sed -n 's/^set(HREMOTE4_VERSION "\([0-9.]*\)".*/\1/p')
name=HRemote4-$version-setup.exe
mkdir -p "$out/v4"
rm -rf "$out/v4/source" "$out"/v4/HRemote4-*-setup.exe
mkdir "$out/v4/source"
git -C "$here/.." archive "$commit" v4 rust scan icons icon.png remote.html ios/demo.h264 ios/demo.png .github/workflows/v4.yml | tar -x -C "$out/v4/source"
cp "$setup" "$out/v4/$name"
python3 "$here/windows/sign-update.py" "$key" "$setup" "$version" \
  "https://raw.githubusercontent.com/luantvu/HRemote_setup/main/v4/$name" "$notes" "$out/v4/latest.json"
