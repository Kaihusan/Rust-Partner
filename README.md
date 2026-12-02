# RustPartner

Aplikasi desktop **karakter virtual** (3D & 2D) yang melayang di atas layar seperti
desktop pet, dibangun dengan **Rust**. Karakter 3D dirender dari model hasil export
Blender (glTF/GLB), dengan rencana dukungan AI chat dan suara.

> Status: **Milestone 6 (kualitas visual & animasi) selesai** — overlay transparan,
> model Aemeath HQ dengan material PBR (normal/metallic-roughness/occlusion),
> supersampling 2×, animasi idle + **clip eksternal hasil retargeting** (wave,
> dance, walk) dengan fallback prosedural, menu aksi, kepala mengikuti kursor
> **di seluruh desktop**, area transparan click-through, click-vs-drag, otonomi
> rule-based, overlay otomatis tersembunyi saat fullscreen, dan karakter bisa
> **hinggap di atas window aktif** dengan skala otomatis. Settings, AI, dan voice
> masih menyusul.

## Fitur yang direncanakan

- [x] Overlay window transparan + always-on-top (Windows: DirectComposition)
- [x] Render model 3D skinned (glTF/GLB) dengan material PBR: base-color,
      normal, metallic-roughness, occlusion, dan emissive
- [x] Animasi skinned: idle, wave, dance, look-around, walk
- [x] Retargeting runtime clip eksternal (UAL, Vuena) ke skeleton karakter
- [x] Supersampling 2× + tone mapping untuk tepi dan pencahayaan lebih halus
- [x] Kepala mengikuti posisi kursor di seluruh desktop (global head tracking)
- [x] Menu aksi saat karakter diklik + drag window
- [x] Click-through: area transparan meneruskan klik ke app di belakang
- [x] Otonomi rule-based: gesture otomatis, greeting, reaksi kursor & foreground
- [x] Overlay tersembunyi otomatis saat app fullscreen aktif
- [x] Window-perch: karakter berdiri di atas window aktif, mengikuti posisi window,
      dengan skala otomatis agar muat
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

## Kontrol

- **Klik karakter** — buka menu aksi: Idle, Wave, Dance, Look around, Walk.
  Saat karakter sedang hinggap, klik akan mengembalikannya ke posisi bebas dulu
  agar menu terlihat.
- **Drag karakter** — tahan dan geser >5 px untuk pindahkan window overlay.
  Drag otomatis mematikan window-perch.
- **P** — toggle window-perch saat window karakter sedang fokus.
- **Ctrl+Alt+P** — toggle window-perch dari app mana pun (global hotkey).
- **Esc** — keluar dari aplikasi.
- **Gerakkan kursor** — kepala dan badan atas mengikuti arah kursor di mana pun
  di desktop (global head tracking via Win32 `GetCursorPos`).
- **Area transparan** — klik meneruskan ke app di belakang (click-through).
- **F12** — simpan screenshot surface ke `screenshots/` (BMP, latar gelap).

## Otonomi

Karakter bergerak sendiri secara alami tanpa LLM:

- **Gesture otomatis** — wave, dance, atau look-around dipilih acak setiap 12–26 s
  (atau 2–4 s dengan `RP_AUTONOMY_FAST`). Setiap gesture berdurasi tetap lalu
  kembali ke idle.
- **Greeting** — melambaikan tangan saat user kembali setelah idle 2+ menit.
- **Reaksi kursor** — jika kursor diam dekat karakter >1.2 s, karakter bereaksi
  (wave atau look-around), dengan cooldown 28 s.
- **App switch glance** — 30% chance menoleh saat foreground app berubah.
- **Pause otomatis** — otonomi berhenti saat menu terbuka, dragging, atau
  fullscreen aktif.
- **Overlay hide** — overlay otomatis tersembunyi saat app lain fullscreen
  (opt-out: `RP_NO_HIDE_FULLSCREEN=1`).

## Window perch

Karakter bisa berdiri di atas window yang sedang aktif:

- Aktif via `RP_PERCH=1`, tombol **P** (saat fokus), atau **Ctrl+Alt+P** (global).
- Posisi mengikuti window aktif dengan gerakan halus; saat window dipindah,
  karakter ikut dengan lag singkat.
- Skala otomatis mengecil agar muat di ruang antara atas monitor dan window
  (min 0.3×, maks 1.0×). Kaki tetap menempel di tepi atas window.
- Dilewati: window maximized, minimized, fullscreen, desktop/taskbar, menu popup,
  dan window dengan ruang atas kurang dari 180 px. Saat itu karakter kembali ke
  posisi bebas dan menunggu window berikutnya.
- Klik karakter atau drag akan mematikan perch; posisi bebas terakhir dipakai
  saat perch dimatikan.
- Multi-monitor: posisi karakter dijepit agar tetap terlihat di monitor window.

## Environment variables

Variabel lingkungan untuk konfigurasi dan diagnostik:

| Variable | Efek |
|----------|------|
| `RP_LOG` | Level logging: `trace`, `debug`, `info` (default), `warn`, `error`. |
| `RP_MODEL` | Path GLB alternatif (default `assets/models/aemeath_idle_hq.glb`). |
| `RP_ACTION` | Mulai di aksi tertentu (`0` idle, `1` wave, `2` dance, `3` look around, `4` walk). Menonaktifkan otonomi secara default. |
| `RP_CAPTURE_DIR` | Rekam 14 frame animasi ke folder (BMP). Menonaktifkan otonomi secara default. |
| `RP_ANIMATIONS` | Direktori library animasi eksternal (default `assets/animations` di samping model). |
| `RP_NO_RETARGET` | `1` untuk mematikan retargeting dan memakai gesture prosedural (untuk perbandingan). |
| `RP_GAZE` | Override arah pandang, format `x,y` (contoh `1,0` menoleh ke kanan). Menonaktifkan otonomi secara default. |
| `RP_MENU` | Buka menu aksi saat start (untuk diagnostik tampilan). |
| `RP_AUTONOMY` | `1`/`on` paksa aktif, `0`/`off` paksa mati. Default: aktif kecuali ada variabel diagnostik. |
| `RP_AUTONOMY_FAST` | Interval pendek (2–4 s) untuk testing otonomi. |
| `RP_NO_HIDE_FULLSCREEN` | Jangan sembunyikan overlay saat fullscreen. |
| `RP_PERCH` | `1`/`on` untuk mengaktifkan window-perch saat start. |
| `RP_DEBUG_CONTEXT` | Log foreground window info setiap berubah. |

## Aset & animasi

Model default adalah `assets/models/aemeath_idle_hq.glb` (12,4 MB), hasil rebuild
dari `aemeath_idle.glb` dengan tekstur sumber 1024 px, normal map, tangen, satu
UV set, maksimal 4 bone influence, dan satu clip idle 2 detik. Material memakai
base-color, normal, metallic-roughness, occlusion, dan emissive; `Fx01` memakai
alpha blending, material lain opaque.

Animasi eksternal dimuat dari `assets/animations/`:

| Aksi | Sumber | Clip | Durasi |
|------|--------|------|--------|
| Wave | Vuena `blocky_01_hero.glb` | `wave` | 1.60 s |
| Dance | Vuena `blocky_01_hero.glb` | `dance` | 1.60 s |
| Walk | UAL (Universal Animation Library) | `Walk_Loop` | 1.33 s |

`src/render/retarget.rs` memetakan bone secara semantik (UAL/Mixamo → Bip001),
menyamakan arah bone rest, lalu memanggang rotasi target-local dan translasi
pinggul ke clip baru. Playback tidak menambah biaya per frame. Jika library tidak
ada, clip tidak ditemukan, atau bone tidak cocok, aksi otomatis memakai gesture
prosedural di `src/render/gltf_loader.rs`. Target mapping saat ini memakai nama
bone Bip001 (rig Aemeath); model lain dengan rig yang sama dapat memakai library
ini, sedangkan model tanpa kecocokan tetap memakai fallback prosedural.

Gerakan yang tetap prosedural:

- **Idle** — napas, weight shift, gerakan kepala, dan rambut/ribbon.
- **Head tracking** — kepala, leher, dan spine atas menoleh halus ke arah kursor.
- **Look around** — kepala dan torso menoleh pelan.
- **Wave/Dance/Walk fallback** — gesture lama tetap tersedia lewat
  `RP_NO_RETARGET=1` atau saat library eksternal tidak termuat.

Tidak ada root motion, sehingga karakter berjalan di tempat.
`assets/models/aemeath.glb` adalah model sumber statis.

## Struktur proyek

```
src/
├── main.rs          # entry point, RP_LOG, module declarations
├── app.rs           # state + ApplicationHandler: menu, drag, perch, tick, autonomy wiring
├── platform.rs      # Win32 helpers: cursor, click-through, idle, foreground, fullscreen, window rect
├── autonomy.rs      # rule-based behavior scheduler + unit tests
├── perch.rs         # perhitungan posisi & skala window-perch + unit tests
└── render/
    ├── mod.rs           # Renderer wgpu: surface, SSAA, pipeline PBR, menu, gaze, screenshot
    ├── gltf_loader.rs   # Loader GLB, skinning, material, sampling clip, gesture prosedural
    ├── retarget.rs      # Retargeting clip eksternal ke skeleton target
    ├── animation.rs     # Action/ActionState
    ├── shader.wgsl      # PBR, normal mapping, alpha, tone mapping
    └── blit.wgsl        # Fullscreen blit SSAA + komposit menu
```

## Catatan teknis (transparansi Windows)

Agar window benar-benar tembus pandang di Windows:

1. Window dibuat **tanpa** `with_transparent(true)` (flag itu menambahkan backdrop
   opaque dari DWM), dan dengan `with_no_redirection_bitmap(true)`.
2. Renderer memakai backend **DX12** dengan
   `Dx12SwapchainKind::DxgiFromVisual` (swapchain berbasis DirectComposition).
3. `SurfaceConfiguration.alpha_mode = PreMultiplied`, dan clear color alpha `0`.

### Kualitas render

- Scene dirender 2× ke texture offscreen (`scene_view`), lalu di-blit ke surface
  dengan fullscreen triangle. Faktor turun ke 1× bila hasilnya melebihi
  4096×4096 piksel. MSAA tidak dipakai: 4× menyebabkan device removal pada GPU
  integrated, 2× tidak didukung untuk `Bgra8UnormSrgb`.
- Shader memakai PBR sederhana: normal mapping, metallic-roughness, occlusion,
  emissive, premultiplied alpha, dan tone mapping. Normal map RG-only
  (blue ≈ 0) direkonstruksi di shader.
- Texture base-color/emissive di-upload sebagai sRGB; normal/metallic-roughness/
  occlusion sebagai linear, dengan mipmap.

### Window perch

- Perch mengikuti **foreground window** (window yang sedang fokus), bukan urutan
  z-order. Ini cukup untuk perilaku desktop-pet dan jauh lebih murah daripada
  enumerasi semua window.
- Overlay 640×640 boleh berada sebagian di atas layar saat perch; hanya karakter
  yang perlu terlihat. Windows menerima posisi `y` negatif.
- Skala model di-anchor di telapak kaki (batas bawah fitted box), sehingga kaki
  tetap menempel di tepi window saat karakter mengecil.
- Hitbox klik ikut mengecil mengikuti skala, jadi ruang kosong di sekitar
  karakter tetap click-through.

Di Linux, transparansi bergantung pada compositor (GNOME/KDE mendukung; sebagian
window manager tiling tidak).

## Lisensi

MIT — lihat [LICENSE](LICENSE).
