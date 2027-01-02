#!/usr/bin/env bash
# 手工出 APK：aapt2 + javac + d8 + zipalign + apksigner，不依赖 Gradle
set -euo pipefail
cd "$(dirname "$0")/../.."   # p2p-im 根目录

SDK=${ANDROID_HOME:-$HOME/android/sdk}
JDK=${JAVA_HOME:-$HOME/android/jdk-17.0.21.1+2}
BT="$SDK/build-tools/34.0.0"
PLATFORM="$SDK/platforms/android-34/android.jar"
NDK="${NDK:-$SDK/ndk/26.1.10909125}"
OUT=${OUT:-$PWD/dist/android}
APP_ID=top.fxqe.app

export PATH="$HOME/.cargo/bin:$JDK/bin:$PATH"
mkdir -p "$OUT"/{classes,dex,apk/lib/arm64-v8a}

# 内置 Android arm64 版 EasyTier 可执行文件（来自 EasyTier 官方 GitHub Release 的 Magisk 模块包）
# APK 里以 libeasytier-core.so 随 native libs 一起解压到 nativeLibraryDir，启动时由 Rust 侧自动拉起。
ET_BIN="${ET_BIN:-$HOME/.cache/fxqe/et_android/easytier-core}"
ET_VER="${ET_VER:-v2.6.4}"
if [ ! -f "$ET_BIN" ]; then
  mkdir -p "$(dirname "$ET_BIN")"
  ET_ZIP="$(dirname "$ET_BIN")/Easytier-Magisk-${ET_VER}.zip"
  if [ ! -f "$ET_ZIP" ]; then
    echo "下载 EasyTier Android arm64 可执行文件 ($ET_VER) ..."
    curl -fL --connect-timeout 20 --max-time 300 -o "$ET_ZIP" \
      "https://github.com/EasyTier/EasyTier/releases/download/${ET_VER}/Easytier-Magisk-${ET_VER}.zip" || \
    { echo "下载 EasyTier Android 二进制失败：请手动放到 $ET_BIN"; exit 1; }
  fi
  ET_SHA="39a6b4fa21d9fdc83d3b38c90562f610c0986ecc089c4026c3be22a0ab27c5e5"
  echo "$ET_SHA  $ET_ZIP" | sha256sum -c - || { echo "EasyTier Android 包 SHA-256 校验失败，拒绝使用"; exit 1; }
  unzip -o -q -j "$ET_ZIP" easytier-core -d "$(dirname "$ET_BIN")"
  chmod 755 "$ET_BIN"
fi

echo "[1/6] Rust 库"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android24-clang"
export CC_aarch64_linux_android="$CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER"
export AR_aarch64_linux_android="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-ar"
cargo build --release --target aarch64-linux-android -p fxqe-android
cp target/aarch64-linux-android/release/libfxqe.so "$OUT/apk/lib/arm64-v8a/"
cp "$ET_BIN" "$OUT/apk/lib/arm64-v8a/libeasytier-core.so"
chmod 755 "$OUT/apk/lib/arm64-v8a/libeasytier-core.so"

echo "[2/6] javac"
# ZXing 核心库不随仓库分发：优先用本地缓存，没有就自动下载（Maven Central / 阿里云镜像）
ZXING="${ZXING_JAR:-$HOME/.cache/fxqe/zxing-core-3.5.3.jar}"
if [ ! -f "$ZXING" ]; then
  mkdir -p "$(dirname "$ZXING")"
  echo "下载 zxing-core-3.5.3.jar ..."
  curl -fL --connect-timeout 15 --max-time 120 -o "$ZXING" \
    "https://repo1.maven.org/maven2/com/google/zxing/core/3.5.3/core-3.5.3.jar" || \
  curl -fL --connect-timeout 15 --max-time 120 -o "$ZXING" \
    "https://maven.aliyun.com/repository/public/com/google/zxing/core/3.5.3/core-3.5.3.jar" || \
  { echo "下载 zxing-core 失败：请手动放到 $ZXING 或设置 ZXING_JAR"; exit 1; }
fi
ZXING_SHA="8d8064c1636fdaef7189dd9055c7d59950a8940a12f2293956446ec3c109fd82"
echo "$ZXING_SHA  $ZXING" | sha256sum -c - || { echo "zxing-core-3.5.3.jar SHA-256 校验失败，拒绝使用"; exit 1; }
javac --release 8 -g:none -classpath "$PLATFORM:$ZXING" \
  -d "$OUT/classes" $(find apps/android/java -name '*.java')

echo "[3/6] d8"
"$BT/d8" --release --min-api 26 --lib "$PLATFORM" --output "$OUT/dex" \
  $(find "$OUT/classes" -name '*.class') "$ZXING"
cp "$OUT/dex/classes.dex" "$OUT/apk/"

echo "[4/6] aapt2 link"
RES_ARG=()
if [ -d apps/android/res ]; then
  "$BT/aapt2" compile --dir apps/android/res -o "$OUT/res.zip"
  RES_ARG=(-R "$OUT/res.zip")
fi
"$BT/aapt2" link -o "$OUT/base.apk" \
  -I "$PLATFORM" \
  --manifest apps/android/AndroidManifest.xml \
  "${RES_ARG[@]}" \
  --min-sdk-version 26 --target-sdk-version 34 \
  --version-code 22 --version-name b3.7.2

echo "[5/6] 合包 + 对齐"
cp "$OUT/base.apk" "$OUT/unsigned.apk"
cd "$OUT/apk"
# classes.dex 压缩；libfxqe.so 不压缩（配合 extractNativeLibs=false，安装后免解压、启动更快）
zip -q ../unsigned.apk classes.dex
zip -q -0 -r ../unsigned.apk lib
cd - >/dev/null
"$BT/zipalign" -p -f 4 "$OUT/unsigned.apk" "$OUT/aligned.apk"

echo "[6/6] 签名"
KS="$OUT/debug.keystore"
if [ ! -f "$KS" ]; then
  keytool -genkeypair -v -keystore "$KS" -alias fxqe -keyalg RSA -keysize 2048 \
    -validity 10000 -storepass fxqedebug -keypass fxqedebug \
    -dname "CN=fxqe debug, O=fxqe, C=CN" >/dev/null 2>&1
fi
"$BT/apksigner" sign --ks "$KS" --ks-key-alias fxqe \
  --ks-pass pass:fxqedebug --key-pass pass:fxqedebug \
  --v1-signing-enabled true --v2-signing-enabled true \
  --out "$OUT/FXQE-b3.7.2-arm64.apk" "$OUT/aligned.apk"

echo "完成: $OUT/FXQE-b3.7.2-arm64.apk"
