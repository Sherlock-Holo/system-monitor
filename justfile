# 应用二进制名称与桌面应用 ID（需与 Cargo.toml 及 nsh.json 保持一致）
name := 'system-monitor'
appid := 'io.holo.system_monitor'

# Cargo 构建输出目录
cargo-target-dir := env('CARGO_TARGET_DIR', 'target')

# 本地用户目录安装路径（~/.local）
local-prefix := env('HOME') / '.local'
bin-dst := local-prefix / 'bin' / name
exec-escaped := replace(replace(replace(replace(replace(bin-dst, "\\", "\\\\"), "\"", "\\\""), "$", "\\$"), "`", "\\`"), "%", "%%")
apps-dir := local-prefix / 'share' / 'applications'
desktop := appid + '.desktop'
desktop-dst := apps-dir / desktop
icons-dir := local-prefix / 'share' / 'icons' / 'hicolor'
icon-dst := icons-dir / '512x512' / 'apps' / (appid + '.png')

# 默认执行 release 构建
default: build

# 构建 release 二进制
build *args:
    cargo build --release --locked --bin {{ quote(name) }} {{ args }}

# 构建 debug 二进制
build-debug *args:
    cargo build --locked --bin {{ quote(name) }} {{ args }}

# 运行 clippy 检查
check *args:
    cargo clippy --all-targets --locked {{ args }} -- -D warnings

# 运行全部测试
test *args:
    cargo test --all-targets --locked {{ args }}

# 以 release 模式运行应用
run *args:
    cargo run --release --locked --bin {{ quote(name) }} -- {{ args }}

# 安装二进制、图标与 desktop 文件到 ~/.local
install-local: build
    install -Dm0755 {{ quote(cargo-target-dir / 'release' / name) }} {{ quote(bin-dst) }}
    install -Dm0644 logo.png {{ quote(icon-dst) }}
    desktop-file-install --dir={{ quote(apps-dir) }} --mode=0644 --set-exec={{ quote("\"" + exec-escaped + "\"") }} {{ quote(desktop) }}
    @if command -v update-desktop-database >/dev/null 2>&1; then update-desktop-database {{ quote(apps-dir) }} >/dev/null 2>&1 || true; fi
    @if command -v gtk-update-icon-cache >/dev/null 2>&1; then gtk-update-icon-cache -f -t {{ quote(icons-dir) }} >/dev/null 2>&1 || true; fi

# 从 ~/.local 卸载已安装的文件
uninstall-local:
    rm -f {{ quote(bin-dst) }} {{ quote(desktop-dst) }} {{ quote(icon-dst) }}
    @if command -v update-desktop-database >/dev/null 2>&1; then update-desktop-database {{ quote(apps-dir) }} >/dev/null 2>&1 || true; fi
    @if command -v gtk-update-icon-cache >/dev/null 2>&1; then gtk-update-icon-cache -f -t {{ quote(icons-dir) }} >/dev/null 2>&1 || true; fi
