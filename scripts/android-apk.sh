#!/usr/bin/env bash
# Builds the Android APK locally (needs Rust + cargo-ndk, Android SDK/NDK,
# Gradle 8.x and a JDK 17+).
#
#   scripts/android-apk.sh            # debug-signed APK (installable anywhere)
#   ANDROID_KEYSTORE=... scripts/android-apk.sh  # release-signed APK
#
# The APK is written to apps/pdfnotes-android/app/build/outputs/apk/.
set -euo pipefail
cd "$(dirname "$0")/.."

: "${ANDROID_HOME:?Set ANDROID_HOME to the Android SDK}"
: "${ANDROID_NDK_HOME:=$ANDROID_HOME/ndk/${NDK_VERSION:-27.2.12479018}}"
export ANDROID_NDK_HOME

echo "==> building libnotes_ffi.so for Android ABIs"
cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 \
    -o apps/pdfnotes-android/app/src/main/jniLibs \
    build --release -p notes-ffi

echo "==> generating Kotlin bindings"
cargo build --release -p notes-ffi --lib --target aarch64-linux-android
cargo run --release -p notes-ffi --bin uniffi-bindgen -- generate \
    --library target/aarch64-linux-android/release/libnotes_ffi.so \
    --language kotlin \
    --out-dir apps/pdfnotes-android/app/src/main/java

echo "==> building APK"
cd apps/pdfnotes-android
if [ -n "${ANDROID_KEYSTORE:-}" ]; then
    gradle assembleRelease --no-daemon \
        -Pandroid.injected.signing.store.file="$ANDROID_KEYSTORE" \
        -Pandroid.injected.signing.store.password="${ANDROID_KEYSTORE_PASSWORD:?}" \
        -Pandroid.injected.signing.key.alias="${ANDROID_KEY_ALIAS:?}" \
        -Pandroid.injected.signing.key.password="${ANDROID_KEY_PASSWORD:?}"
else
    gradle assembleDebug --no-daemon
fi
echo "==> done:"
find app/build/outputs/apk -name '*.apk'
