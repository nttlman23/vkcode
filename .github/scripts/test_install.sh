#!/bin/sh
# Проверяет install.sh в отдельном домашнем каталоге, без сети.
# Неудача выводится так, чтобы GitHub показал её в сводке.
# Первый аргумент: оболочка, которой выполнять (sh, dash, bash).

set -eu

shell=${1:-sh}
script=$(cd "$(dirname "$0")/../.." && pwd)/install.sh
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
export HOME="$root/home" SHELL=/bin/bash
unset XDG_DATA_HOME
mkdir "$HOME" "$root/dist"

case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) platform=macos-arm64 ;;
    Darwin-*) platform=macos-x86_64 ;;
    *) platform=linux-x86_64 ;;
esac
# В macOS нет sha256sum, а sed -i требует суффикс.
sums() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }
drop_line() { sed "/$1/d" "$2" >"$2.new" && mv "$2.new" "$2"; }

check() { eval "$2" || { echo "::error::FAILED: $1"; exit 1; }; echo "ok: $1"; }
refuses() {
    title=$1; shift
    if "$shell" "$script" "$@" >"$root/out" 2>&1; then
        cat "$root/out"; echo "::error::FAILED: $title"; exit 1
    fi
    echo "ok: $title"
}

# Выпуск версии $1 из поддельной программы.
release() {
    name=vkcode-v$1-$platform
    mkdir "$root/dist/$name"
    printf '#!/bin/sh\necho vkcode %s\n' "$1" >"$root/dist/$name/vkcode"
    chmod 755 "$root/dist/$name/vkcode"
    echo license >"$root/dist/$name/LICENSE"
    (cd "$root/dist" && tar czf "$name.tar.gz" "$name" && sums ./*.tar.gz | sed 's|\./||' >SHA256SUMS)
}
release 1.0.0
release 1.1.0

bin=$HOME/.local/bin/vkcode
install() { "$shell" "$script" --from "$root/dist" "$@" >"$root/out"; }

install --version 1.0.0
check 'installs' '[ "$("$bin")" = "vkcode 1.0.0" ]'
check 'license is kept' '[ -f "$HOME/.local/share/doc/vkcode/LICENSE" ]'
check 'PATH is added' 'HOME="$HOME" sh -c ". ~/.profile; command -v vkcode" | grep -qx "$bin"'
install --version v1.1.0
check 'updates' '[ "$("$bin")" = "vkcode 1.1.0" ]'
check 'PATH is added once' '[ "$(grep -c "vkcode: PATH" "$HOME/.profile")" = 1 ]'
check 'no leftovers' '[ "$(ls -A "$HOME/.local/bin")" = vkcode ]'

echo '# user line' >>"$HOME/.profile"
"$shell" "$script" --uninstall >"$root/out"
check 'uninstalls' '[ ! -e "$bin" ] && [ ! -e "$HOME/.local/share/doc/vkcode" ]'
check 'own lines only' '! grep -q vkcode "$HOME/.profile" && grep -q "user line" "$HOME/.profile"'

install --version 1.0.0 --dir "$root/other place" --no-path
check 'other folder' '[ "$("$root/other place/vkcode")" = "vkcode 1.0.0" ]'
check 'PATH is left alone' '! grep -q vkcode "$HOME/.profile"'

printf x >>"$root/dist/vkcode-v1.1.0-$platform.tar.gz"
refuses 'damaged archive' --from "$root/dist" --version 1.1.0
check 'nothing is installed' '[ ! -e "$bin" ]'
drop_line 1.0.0 "$root/dist/SHA256SUMS"
refuses 'missing checksum' --from "$root/dist" --version 1.0.0
refuses 'strange version' --from "$root/dist" --version '../x'
refuses 'unknown option' --wrong
refuses 'option without a value' --dir
