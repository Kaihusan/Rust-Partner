# RustPartner

Aplikasi desktop **karakter virtual** (3D & 2D) yang melayang di atas layar seperti
desktop pet, dibangun dengan **Rust**. Karakter 3D dirender dari model hasil export
Blender (glTF/GLB), dengan rencana dukungan AI chat dan suara.

> Status: **Milestone 1 selesai** — overlay window transparan, always-on-top, dan
> pipeline render `wgpu` berjalan (segitiga uji). 3D, settings, AI, dan voice menyusul.

## Fitur yang direncanakan

- [x] Overlay window transparan + always-on-top (Windows: DirectComposition)
- [ ] Render model 3D (glTF) + animasi skinned
- [ ] Karakter 2D (sprite sheet)
- [ ] Jendela settings (ukuran, opacity, on/off, click-through, hotkey)
- [ ] AI chat (provider-agnostik: OpenAI-compatible / Claude / Ollama / custom)
- [ ] Suara via cloud (mic → STT → AI → TTS)

## Prasyarat

- **Rust** (stable) — https://rustup.rs
  - Windows: toolchain `x86_64-pc-windows-msvc` (disarankan) atau `x86_64-pc-windows-gnu`
  - Linux: `x86_64-unknown-linux-gnu`
- Windows: Visual Studio Build Tools (untuk MSVC) **atau** MinGW-w64 (untuk GNU)
- Linux (build): `libxkbcommon-dev`, `libwayland-dev`, `libx11-xcb-dev`,
  `libxcb-render0-dev`, `libxcb-shape0-dev`, `libxcb-xfixes0-dev`, `libudev-dev`

## Build & jalankan

```bash
cargo run
```

Mode rilis:

```bash
cargo run --release
```

## Struktur proyek

```
src/
├── main.rs        # entry point, inisialisasi logging & event loop
├── app.rs         # state aplikasi + ApplicationHandler (winit)
└── render/
    ├── mod.rs     # Renderer wgpu: surface, pipeline, frame loop
    └── shader.wgsl
```

## Catatan teknis (transparansi Windows)

Agar window benar-benar tembus pandang di Windows:

1. Window dibuat **tanpa** `with_transparent(true)` (flag itu menambahkan backdrop
   opaque dari DWM), dan dengan `with_no_redirection_bitmap(true)`.
2. Renderer memakai backend **DX12** dengan
   `Dx12SwapchainKind::DxgiFromVisual` (swapchain berbasis DirectComposition).
3. `SurfaceConfiguration.alpha_mode = PreMultiplied`, dan clear color alpha `0`.

Di Linux, transparansi bergantung pada compositor (GNOME/KDE mendukung; sebagian
window manager tiling tidak).

## Lisensi

MIT — lihat [LICENSE](LICENSE).
