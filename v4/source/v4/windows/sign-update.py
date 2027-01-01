#!/usr/bin/env python3
"""Viết latest.json đã ký cho kênh cập nhật của HRemote 4.

python3 sign-update.py <khóa.pem> <setup.exe> <phiên bản> <địa chỉ tải> <ghi chú> <latest.json>
Khóa không nằm trong kho mã nguồn.
"""
import hashlib, json, subprocess, sys


def raw_signature(der: bytes) -> bytes:
    """DER SEQUENCE(INTEGER r, INTEGER s) thành 64 byte r||s như Windows CNG cần."""
    assert der[0] == 0x30 and der[1] == len(der) - 2
    out, at = b"", 2
    for _ in range(2):
        assert der[at] == 2
        n = der[at + 1]
        out += der[at + 2:at + 2 + n].lstrip(b"\0").rjust(32, b"\0")
        at += 2 + n
    assert len(out) == 64 and at == len(der)
    return out


def envelope(key: str, manifest: str) -> str:
    der = subprocess.run(["openssl", "dgst", "-sha256", "-sign", key], input=manifest.encode(), stdout=subprocess.PIPE, check=True).stdout
    return json.dumps({"manifest": manifest, "signature": raw_signature(der).hex()}, ensure_ascii=False, indent=1) + "\n"


if __name__ == "__main__":
    key, setup, version, url, notes, out = sys.argv[1:]
    with open(setup, "rb") as f:
        digest = hashlib.sha256(f.read()).hexdigest()
    entry = {"version": version, "urls": [url], "sha256": digest}
    manifest = json.dumps({"version": version, "notes": notes, "platforms": {"windows-x64-setup": entry}}, ensure_ascii=False)
    with open(out, "w", encoding="utf-8", newline="\n") as f:
        f.write(envelope(key, manifest))
    print(version, digest)
