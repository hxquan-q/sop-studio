#!/usr/bin/env bash
# 在 183 上编出 Windows 版桌面外壳与命令行：前端产物打进程序，两个 exe 经 MinGW 剥离。
# 引擎压缩包按 scripts/sidecars.json 核对，解出的 exe 以 GNU 三元组命名放进 binaries/，供 Tauri 取用。
set -euo pipefail

TOOLCHAIN="${MINGW_TOOLCHAIN:-/data/disk2/sop-bom-ui-7e9e15ae/toolchain/usr}"
TARGET=x86_64-pc-windows-gnu
JOBS="$(nproc)"
SKIP_CLIPPY=0
SRC=""
OUT=""
ARCHIVES=""
COMMIT=""

usage() {
    cat <<'USAGE'
用法: build-desktop-183.sh --src <仓库> --out <输出目录> --archives <引擎压缩包目录> [选项]

  --src       仓库副本（cargo 与 pnpm 在这里执行）
  --out       输出目录：sop.exe、sop-studio-desktop.exe、licenses/、skills/、SHA256SUMS.txt
  --archives  含 solidcraft-cli-*.zip 与 rebon-*.zip 的目录，文件名须与 sidecars.json 一致
  --commit    写入 BUILD-COMMIT.txt 的提交号；默认读仓库 HEAD
  --toolchain MinGW 根目录（默认 183 的共享工具链）
  --skip-clippy  跳过 clippy（默认对命令行与桌面都跑 -D warnings）
USAGE
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --src) SRC="$2"; shift 2 ;;
        --out) OUT="$2"; shift 2 ;;
        --archives) ARCHIVES="$2"; shift 2 ;;
        --commit) COMMIT="$2"; shift 2 ;;
        --toolchain) TOOLCHAIN="$2"; shift 2 ;;
        --skip-clippy) SKIP_CLIPPY=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "未知参数：$1" >&2; usage; exit 2 ;;
    esac
done

[[ -n "$SRC" && -n "$OUT" && -n "$ARCHIVES" ]] || { usage; exit 2; }
[[ -x "$TOOLCHAIN/bin/x86_64-w64-mingw32-gcc" ]] || { echo "找不到 MinGW：$TOOLCHAIN" >&2; exit 1; }
SRC="$(cd "$SRC" && pwd)"
ARCHIVES="$(cd "$ARCHIVES" && pwd)"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
COMMIT="${COMMIT:-$(git -C "$SRC" rev-parse --short=7 HEAD)}"

export PATH="$TOOLCHAIN/bin:$HOME/.cargo/bin:$PATH"
export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc
export CXX_x86_64_pc_windows_gnu=x86_64-w64-mingw32-g++
export AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar
export RC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-windres
export WINDRES_x86_64_pc_windows_gnu=x86_64-w64-mingw32-windres
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export CFLAGS_x86_64_pc_windows_gnu="-D_WIN32_WINNT=0x0A00 -DWINVER=0x0A00"
export CXXFLAGS_x86_64_pc_windows_gnu="-D_WIN32_WINNT=0x0A00 -DWINVER=0x0A00"
export CARGO_BUILD_JOBS="$JOBS"

echo "== 核对并放置随附引擎"
python3 - "$SRC" "$ARCHIVES" <<'PY'
import hashlib, json, pathlib, shutil, sys, zipfile
src, archives = map(pathlib.Path, sys.argv[1:3])
manifest = json.loads((src / "scripts" / "sidecars.json").read_text(encoding="utf-8"))
entries = [entry for group in manifest.values() for entry in group]
binaries = src / "apps" / "desktop-tauri" / "src-tauri" / "binaries"
licenses = binaries / "licenses"
target = "x86_64-pc-windows-gnu"

def digest(path):
    h = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()

for entry in entries:
    name = entry["name"]
    archive = archives / pathlib.PurePosixPath(entry["archive"]["url"]).name
    if not archive.is_file():
        sys.exit(f"缺少 {name} 的压缩包：{archive}")
    actual = digest(archive)
    if actual != entry["archive"]["sha256"]:
        sys.exit(f"{archive.name} 的 SHA-256 不符：应为 {entry['archive']['sha256']}，实际 {actual}")
    with zipfile.ZipFile(archive) as bundle:
        with bundle.open(entry["exe"]["path"]) as handle:
            data = handle.read()
    exe_actual = hashlib.sha256(data).hexdigest()
    if exe_actual != entry["exe"]["sha256"]:
        sys.exit(f"{name} 的可执行文件 SHA-256 不符：应为 {entry['exe']['sha256']}，实际 {exe_actual}")
    binaries.mkdir(parents=True, exist_ok=True)
    (binaries / f"{name}-{target}.exe").write_bytes(data)
    (binaries / f"{name}.manifest.json").write_text(json.dumps({
        "name": name, "version": entry["version"], "sha256": exe_actual,
    }, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    folder = licenses / name
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    with zipfile.ZipFile(archive) as bundle:
        for license_path in entry["licenses"]:
            shutil.copyfileobj(bundle.open(license_path), open(folder / pathlib.PurePosixPath(license_path).name, "wb"))
    print(f"{name} {entry['version']} 已放置，可执行文件 {exe_actual[:12]}…")
PY

echo "== 安装前端依赖并构建"
cd "$SRC"
if [[ ! -d node_modules ]]; then
    pnpm install --frozen-lockfile
fi
pnpm --filter @sop-studio/web build
test -f apps/web/dist/index.html

if [[ "$SKIP_CLIPPY" == 0 ]]; then
    echo "== clippy：桌面外壳"
    cargo +1.100.1 clippy --release --locked --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml \
        --features tauri/custom-protocol --target "$TARGET" --all-targets -- -D warnings
    echo "== clippy：命令行"
    cargo +1.100.1 clippy --release --locked -p sop-cli --no-default-features \
        --target "$TARGET" -- -D warnings
fi

echo "== 编译命令行"
cargo +1.100.1 build --release --locked -p sop-cli --no-default-features --target "$TARGET"
CLI="target/$TARGET/release/sop.exe"
test -f "$CLI"

echo "== 编译桌面外壳"
cargo +1.100.1 build --release --locked --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml \
    --features tauri/custom-protocol --target "$TARGET"
DESKTOP="apps/desktop-tauri/src-tauri/target/$TARGET/release/sop-studio-desktop.exe"
test -f "$DESKTOP"

echo "== 剥离并整理产物"
cp "$CLI" "$OUT/sop.exe"
cp "$DESKTOP" "$OUT/sop-studio-desktop.exe"
cp "apps/desktop-tauri/src-tauri/target/$TARGET/release/WebView2Loader.dll" "$OUT/WebView2Loader.dll"
x86_64-w64-mingw32-strip --strip-all "$OUT/sop.exe" "$OUT/sop-studio-desktop.exe"
rm -rf "$OUT/licenses" "$OUT/skills"
cp -r apps/desktop-tauri/src-tauri/binaries/licenses "$OUT/licenses"
cp -r skills "$OUT/skills"
printf '%s\n' "$COMMIT" > "$OUT/BUILD-COMMIT.txt"

cd "$OUT"
sha256sum sop.exe sop-studio-desktop.exe WebView2Loader.dll > SHA256SUMS.txt
ls -l sop.exe sop-studio-desktop.exe WebView2Loader.dll
cat SHA256SUMS.txt
