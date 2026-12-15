#!/bin/sh
set -eu

fail() {
  echo "tntop: $*" >&2
  exit 1
}

case "$(uname -s)/$(uname -m)" in
Darwin/arm64 | Darwin/aarch64) target=aarch64-apple-darwin ;;
Linux/x86_64) target=x86_64-unknown-linux-gnu ;;
*) fail "Unsupported platform: $(uname -s)/$(uname -m)" ;;
esac

version=${1:-latest}
directory=${2:-"$HOME/.local/bin"}
base=https://aaronmallen.dev/aaron/tntop/releases/download
if [ "$version" = latest ]; then
  version=$(curl --proto '=https' --tlsv1.2 -fsSL https://aaronmallen.dev/api/v1/repos/aaron/tntop/releases/latest |
    sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')
fi
printf '%s\n' "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || fail "Invalid release version: $version"
asset=tntop-$version-$target.tar.gz
temporary=$(mktemp -d)
staged=
trap 'rm -rf "$temporary"; [ -z "$staged" ] || rm -f "$staged"' EXIT
trap 'exit 1' HUP INT TERM
curl --proto '=https' --tlsv1.2 -fsSL "$base/$version/$asset" -o "$temporary/$asset"
curl --proto '=https' --tlsv1.2 -fsSL "$base/$version/SHA256SUMS" -o "$temporary/SHA256SUMS"
expected=$(awk -v asset="$asset" '$2 == asset || $2 == "*" asset {print $1}' "$temporary/SHA256SUMS")
[ "${#expected}" -eq 64 ] || fail "Missing or duplicate checksum for $asset"
case "$expected" in *[!0-9a-fA-F]*) fail "Invalid checksum for $asset" ;; esac
if command -v sha256sum >/dev/null 2>&1; then
  actual=$(sha256sum "$temporary/$asset" | awk '{print $1}')
else
  actual=$(shasum -a 256 "$temporary/$asset" | awk '{print $1}')
fi
[ "$actual" = "$expected" ] || fail "Checksum mismatch for $asset"
tar -xzf "$temporary/$asset" -C "$temporary" --strip-components=1 "${asset%.tar.gz}/tntop"
[ -f "$temporary/tntop" ] && [ ! -L "$temporary/tntop" ] || fail "Archive has no regular tntop binary"
mkdir -p "$directory"
directory=$(cd "$directory" && pwd -P)
desktop=
if [ "$target" = x86_64-unknown-linux-gnu ]; then
  tar -tzf "$temporary/$asset" >"$temporary/members"
  if grep -Fxq "${asset%.tar.gz}/tntop.desktop" "$temporary/members"; then
    for file in tntop.desktop icon.svg icon.png; do
      tar -xzf "$temporary/$asset" -C "$temporary" --strip-components=1 "${asset%.tar.gz}/$file"
      [ -f "$temporary/$file" ] && [ ! -L "$temporary/$file" ] || fail "Archive has no regular $file"
    done
    case "$directory" in
    *"="* | *"$(printf '\t')"* | *"$(printf '\r')"* | *'
'*) fail "Desktop launcher paths cannot contain =, tabs or newlines" ;;
    esac
    desktop=${XDG_DATA_HOME:-"$HOME/.local/share"}
    case "$desktop" in /*) ;; *) fail "Desktop data directory must be absolute" ;; esac
    TNTOP_BINARY="$directory/tntop" awk '
      BEGIN {
        path = ENVIRON["TNTOP_BINARY"]
        for (i = 1; i <= length(path); i++) {
          c = substr(path, i, 1)
          plain = plain (c == "\\" ? "\\\\" : c)
          if (c == "\\") command = command "\\\\\\\\"
          else if (c == "\"" || c == "$" || c == "`") command = command "\\\\" c
          else command = command (c == "%" ? "%%" : c)
        }
      }
      /^Exec=/ { print "Exec=\"" command "\""; next }
      /^TryExec=/ { print "TryExec=" plain; next }
      { print }
    ' "$temporary/tntop.desktop" >"$temporary/launcher.desktop"
    mkdir -p "$desktop/applications" "$desktop/icons/hicolor/scalable/apps" "$desktop/icons/hicolor/48x48/apps"
  fi
fi
staged=$(mktemp "$directory/.tntop.XXXXXX")
cp "$temporary/tntop" "$staged"
chmod 755 "$staged"
mv -f "$staged" "$directory/tntop"
staged=
echo "Installed tntop $version to $directory/tntop"
if [ -n "$desktop" ]; then
  install -m 644 "$temporary/launcher.desktop" "$desktop/applications/tntop.desktop"
  install -m 644 "$temporary/icon.svg" "$desktop/icons/hicolor/scalable/apps/tntop.svg"
  install -m 644 "$temporary/icon.png" "$desktop/icons/hicolor/48x48/apps/tntop.png"
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$desktop/applications" || echo "tntop: could not refresh desktop database" >&2
  fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$desktop/icons/hicolor" || echo "tntop: could not refresh icon cache" >&2
  fi
  echo "Installed desktop launcher to $desktop/applications/tntop.desktop"
fi
case ":$PATH:" in
*":$directory:"*) ;;
*)
  echo "Add $directory to PATH."
  echo "Bash/Zsh: add export PATH=\"$directory:\$PATH\" to your shell configuration."
  echo "Fish: run fish_add_path \"$directory\"."
  ;;
esac
