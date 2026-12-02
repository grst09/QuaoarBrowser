#!/usr/bin/env bash
# Builds Linux packages of Quaoar into target/package/:
#   quaoar-<version>-linux-<arch>.tar.gz   portable folder, run ./quaoar
#   quaoar_<version>_<debarch>.deb         installs to /opt/quaoar (Debian/Ubuntu)
#   Quaoar-<version>-<arch>.AppImage       single file (skip with NO_APPIMAGE=1)
#
# Needs: cargo, strip, dpkg-deb + dpkg-shlibdeps (for the .deb), curl (to
# fetch appimagetool once). Chromium (CEF) is downloaded into $CEF_PATH on
# the first build, as for scripts/run.sh.
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD
export CEF_PATH="${CEF_PATH:-$HOME/.local/share/cef}"

VERSION=$(cargo metadata --no-deps --format-version 1 \
  | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="quaoar"))')
ARCH=$(uname -m)
case "$ARCH" in x86_64) DEBARCH=amd64 ;; aarch64) DEBARCH=arm64 ;; *) DEBARCH=$ARCH ;; esac
OUT=$ROOT/target/package
mkdir -p "$OUT"

echo "==> Building Quaoar $VERSION (release)"
cargo build --release -p quaoar
CEF_DIR=$(dirname "$(find "$CEF_PATH" -maxdepth 3 -name libcef.so | head -n1)")
[ -f "$CEF_DIR/libcef.so" ] || { echo "libcef.so not found under $CEF_PATH" >&2; exit 1; }

# --- 1. The app folder: binary + Chromium runtime, stripped ----------------
NAME=quaoar-$VERSION-linux-$ARCH
APP=$OUT/$NAME
rm -rf "$APP" && mkdir -p "$APP"
cp target/release/quaoar "$APP/"
for f in libcef.so libEGL.so libGLESv2.so libvk_swiftshader.so libvulkan.so.1 \
         vk_swiftshader_icd.json chrome_100_percent.pak chrome_200_percent.pak \
         resources.pak icudtl.dat v8_context_snapshot.bin snapshot_blob.bin \
         chrome-sandbox CREDITS.html; do
  [ -e "$CEF_DIR/$f" ] && cp "$CEF_DIR/$f" "$APP/"
done
cp -r "$CEF_DIR/locales" "$APP/"
echo "==> Stripping debug info from Chromium libraries"
strip --strip-unneeded "$APP"/*.so* 2>/dev/null || true
cp assets/icons/quaoar-256.png "$APP/quaoar.png"
cp LICENSE* "$APP/" 2>/dev/null || true
du -sh "$APP"

# --- 2. Portable archive ---------------------------------------------------
echo "==> $NAME.tar.gz"
tar -C "$OUT" -czf "$OUT/$NAME.tar.gz" "$NAME"

# --- 3. Debian package ------------------------------------------------------
if command -v dpkg-deb >/dev/null; then
  echo "==> quaoar_${VERSION}_$DEBARCH.deb"
  DEB=$OUT/deb
  rm -rf "$DEB" && mkdir -p "$DEB/DEBIAN" "$DEB/opt" "$DEB/usr/bin" "$DEB/usr/share/applications"
  cp -r "$APP" "$DEB/opt/quaoar"
  rm -f "$DEB/opt/quaoar/quaoar.png"
  ln -s /opt/quaoar/quaoar "$DEB/usr/bin/quaoar"
  cp assets/linux/quaoar.desktop "$DEB/usr/share/applications/"
  for s in 16 24 32 48 64 128 256 512; do
    install -Dm644 "assets/icons/quaoar-$s.png" "$DEB/usr/share/icons/hicolor/${s}x$s/apps/quaoar.png"
  done
  # Shared-library dependencies, worked out from the binaries.
  DEPS=$(cd "$DEB" && mkdir -p debian && printf 'Source: quaoar\n\nPackage: quaoar\nArchitecture: any\n' > debian/control \
    && dpkg-shlibdeps -O -l"$DEB/opt/quaoar" opt/quaoar/quaoar opt/quaoar/libcef.so 2>/dev/null \
    | sed -n 's/^shlibs:Depends=//p'; rm -rf debian)
  # Ubuntu 24.04 / Debian 13 renamed some libraries with a "t64" suffix;
  # accept the old names too so the package installs on older releases.
  DEPS=$(printf '%s' "$DEPS" | sed -E 's/(lib[a-z0-9.+-]+)t64( \([^)]*\))?/\1t64\2 | \1\2/g')
  SIZE=$(du -sk "$DEB" | cut -f1)
  cat > "$DEB/DEBIAN/control" <<CONTROL
Package: quaoar
Version: $VERSION
Architecture: $DEBARCH
Maintainer: Quaoar developers
Installed-Size: $SIZE
Depends: ${DEPS:-libnss3, libgtk-3-0}
Section: web
Priority: optional
Homepage: https://github.com/grst09/QuaoarBrowser
Description: Sidebar-first web browser built on Chromium
 Vertical tabs, spaces, pinned folders, auto-archiving, split view, peek
 previews and a command bar.
CONTROL
  # Chromium's setuid sandbox helper: lets the sandbox run where user
  # namespaces are restricted (Ubuntu 24.04+), as Chrome's own package does.
  cat > "$DEB/DEBIAN/postinst" <<'POSTINST'
#!/bin/sh
set -e
chown root:root /opt/quaoar/chrome-sandbox
chmod 4755 /opt/quaoar/chrome-sandbox
if command -v update-desktop-database >/dev/null; then update-desktop-database -q /usr/share/applications || true; fi
if command -v gtk-update-icon-cache >/dev/null; then gtk-update-icon-cache -q -t /usr/share/icons/hicolor || true; fi
POSTINST
  chmod 755 "$DEB/DEBIAN/postinst"
  dpkg-deb --root-owner-group -Zxz --build "$DEB" "$OUT/quaoar_${VERSION}_$DEBARCH.deb" >/dev/null
  rm -rf "$DEB"
else
  echo "(dpkg-deb not found: skipping .deb)"
fi

# --- 4. AppImage ------------------------------------------------------------
if [ "${NO_APPIMAGE:-}" != 1 ]; then
  echo "==> Quaoar-$VERSION-$ARCH.AppImage"
  TOOLS=$ROOT/target/tools
  TOOL=$TOOLS/appimagetool-$ARCH.AppImage
  if [ ! -x "$TOOL" ]; then
    mkdir -p "$TOOLS"
    curl -fsSL -o "$TOOL" "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-$ARCH.AppImage"
    chmod +x "$TOOL"
  fi
  APPDIR=$OUT/Quaoar.AppDir
  rm -rf "$APPDIR" && mkdir -p "$APPDIR/usr/lib"
  cp -r "$APP" "$APPDIR/usr/lib/quaoar"
  cp assets/linux/quaoar.desktop "$APPDIR/"
  cp assets/icons/quaoar-256.png "$APPDIR/quaoar.png"
  cat > "$APPDIR/AppRun" <<'APPRUN'
#!/bin/sh
HERE=$(dirname "$(readlink -f "$0")")
exec "$HERE/usr/lib/quaoar/quaoar" "$@"
APPRUN
  chmod +x "$APPDIR/AppRun"
  # --appimage-extract-and-run: works without FUSE (containers, CI).
  env ARCH="$ARCH" "$TOOL" --appimage-extract-and-run --no-appstream "$APPDIR" "$OUT/Quaoar-$VERSION-$ARCH.AppImage" >/dev/null
  rm -rf "$APPDIR"
fi

echo
echo "Packages in $OUT:"
for f in "$OUT"/*.tar.gz "$OUT"/*.deb "$OUT"/*.AppImage; do
  [ -e "$f" ] && echo "  $(du -h "$f" | cut -f1)  $(basename "$f")"
done
