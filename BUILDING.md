# Build Afterglow yourself

You need [Rust](https://rustup.rs). No Visual Studio, Windows SDK or MinGW.

```
rustup toolchain install stable-x86_64-pc-windows-gnu --target x86_64-pc-windows-gnullvm
rustup default stable-x86_64-pc-windows-gnu
rustup component add rust-mingw --target x86_64-pc-windows-gnullvm
cargo build --release
```

The app is then `target\x86_64-pc-windows-gnullvm\release\afterglow.exe`. `cargo test` runs the tests.

The downloads are built by GitHub from the code here, see [release.yml](.github/workflows/release.yml).
