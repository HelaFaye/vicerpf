#!/bin/sh
# packaging/appimage.sh <vicerpf binary> <version> <appimagetool>: vicerpf-<version>-<arch>.AppImage in this folder
set -eu
bin=$1; ver=$2; tool=$3
dir=$(mktemp -d)/vicerpf.AppDir
install -Dm755 "$bin" "$dir/usr/bin/vicerpf"
cat > "$dir/AppRun" <<'RUN'
#!/bin/sh
exec "$(dirname "$(readlink -f "$0")")/usr/bin/vicerpf" "$@"
RUN
chmod +x "$dir/AppRun"
cat > "$dir/vicerpf.desktop" <<DESK
[Desktop Entry]
Type=Application
Name=vicerpf
Exec=vicerpf
Icon=vicerpf
Terminal=true
Categories=Utility;
DESK
cp assets/icon-256.png "$dir/vicerpf.png"
ARCH=$(uname -m) "$tool" --appimage-extract-and-run "$dir" "vicerpf-$ver-$(uname -m).AppImage"
