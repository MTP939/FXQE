#!/usr/bin/env bash
# 在 macOS 上执行：产出 fxqe.app（可拖进 /Applications）
set -euo pipefail
cd "$(dirname "$0")/../.."

ARCH=$(uname -m)
if [ "$ARCH" = "arm64" ]; then TARGET=aarch64-apple-darwin; else TARGET=x86_64-apple-darwin; fi
cargo build --release -p fxqe --target "$TARGET"
BIN="target/$TARGET/release/fxqe"

APP="dist/fxqe.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/fxqe"
cp ../../easytier.toml "$APP/Contents/Resources/easytier.toml" 2>/dev/null || true
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>fxqe</string>
  <key>CFBundleIdentifier</key><string>top.fxqe.app</string>
  <key>CFBundleVersion</key><string>3.2.0</string>
  <key>CFBundleExecutable</key><string>fxqe</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST

# 临时签名，避免 Gatekeeper 直接拦；正式分发要 Apple Developer 证书
codesign --force --deep --sign - "$APP" 2>/dev/null || echo "未装 Xcode 命令行工具，跳过签名"

echo "已生成 $APP"
echo "首次运行：右键 → 打开；或 xattr -dr com.apple.quarantine $APP"
echo "启动后浏览器访问 http://127.0.0.1:8737"
