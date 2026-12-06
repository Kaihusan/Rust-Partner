# RustPartner

Aplikasi desktop **karakter virtual** (3D & 2D) yang melayang di atas layar seperti
desktop pet, dibangun dengan **Rust**. Karakter 3D dirender dari model hasil export
Blender (glTF/GLB), dengan partner brain lokal, LLM opsional, dan rencana dukungan
suara.

> Status: **Milestone 10 (animation liveliness) selesai** — overlay transparan,
> model Aemeath HQ dengan material PBR (normal/metallic-roughness/occlusion),
> supersampling 2×, animasi idle berlapis + **blink**, clip eksternal hasil
> retargeting (wave, dance, walk) dengan fallback prosedural, **ekspresi wajah
> berbasis bone + decal** (senyum, kaget, sedih, marah, sayang, berpikir),
> **partner brain lokal** dengan mood/affection/ingatan nama dan **LLM opsional**
> (OpenAI-compatible), chat bilingual, UI pengaturan, otonomi yang bisa
> **berjalan keliling layar**, kepala mengikuti kursor **di seluruh desktop**,
> click-through, window-perch, overlay otomatis tersembunyi saat fullscreen,
> **screen awareness opt-in**, serta **persistensi, tray icon, autostart, dan
> single-instance** untuk pemakaian sehari-hari. Voice masih menyusul.

## Fitur yang direncanakan

- [x] Overlay window transparan + always-on-top (Windows: DirectComposition)
- [x] Render model 3D skinned (glTF/GLB) dengan material PBR: base-color,
      normal, metallic-roughness, occlusion, dan emissive
- [x] Animasi skinned: idle, wave, dance, look-around, walk
- [x] Idle berlapis: napas, weight shift, follow-through lengan, glance, kain/rambut
- [x] Blink acak + mulut bergerak saat bicara
- [x] Retargeting runtime clip eksternal (UAL, Vuena) ke skeleton karakter
- [x] Ekspresi wajah: senyum, kaget, sedih, marah, sayang, berpikir + micro-motion
- [x] Supersampling 2× + tone mapping untuk tepi dan pencahayaan lebih halus
- [x] Kepala mengikuti posisi kursor di seluruh desktop (global head tracking)
- [x] Interaksi partner: klik = pet, double-click = chat, klik kanan = menu
- [x] Panel pengaturan: bahasa, otonomi, window-perch, screen vision, autostart, status AI
- [x] Partner brain lokal: mood, affection, ingatan nama, obrolan kontekstual
- [x] LLM opsional lewat endpoint OpenAI-compatible (aktif jika API key di-set)
- [x] Screen awareness opt-in: window aktif dikirim ke LLM vision untuk chat dan komentar proaktif
- [x] Click-through: area transparan meneruskan klik ke app di belakang
- [x] Otonomi rule-based: gesture, jalan keliling layar, greeting, reaksi kursor
- [x] Overlay tersembunyi otomatis saat app fullscreen aktif
- [x] Window-perch: karakter berdiri di atas window aktif, mengikuti posisi window,
      dengan skala otomatis agar muat
- [x] Persistensi pengaturan, posisi bebas, dan memori partner antar restart
- [x] Tray icon: tampilkan/sembunyikan, pengaturan, dan keluar
- [x] Autostart saat login (Windows `Run` key / Linux `.desktop`)
- [x] Single-instance: hanya satu karakter yang berjalan
- [ ] Karakter 2D (sprite sheet)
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

- **Klik karakter** — elus (pet). Karakter bereaksi dengan ekspresi sayang dan
  dialog kecil; klik berulang menaikkan affection.
- **Double-click karakter** — buka chat. Ketik pesan, **Enter** untuk kirim,
  **Esc** untuk menutup.
- **Klik kanan karakter** — buka menu konteks: Ngobrol, Pengaturan, Keluar.
  Saat karakter sedang hinggap, membuka UI akan mengembalikannya ke posisi bebas
  dulu agar panel terlihat.
- **Drag karakter** — tahan dan geser >5 px untuk pindahkan window overlay.
  Drag otomatis mematikan window-perch dan menghentikan jalan otomatis.
- **P** — toggle window-perch saat window karakter sedang fokus.
- **Ctrl+Alt+P** — toggle window-perch dari app mana pun (global hotkey).
- **Esc** — tutup panel/chat yang terbuka; jika tidak ada UI, keluar dari aplikasi.
- **Enter** — buka chat saat tidak ada UI; kirim pesan saat chat terbuka.
- **Gerakkan kursor** — kepala dan badan atas mengikuti arah kursor di mana pun
  di desktop (global head tracking via Win32 `GetCursorPos`).
- **Area transparan** — klik meneruskan ke app di belakang (click-through).
- **F12** — simpan screenshot surface ke `screenshots/` (BMP, latar gelap).
- **Tray icon** — klik kiri untuk tampilkan/sembunyikan overlay; klik kanan untuk
  menu Tampilkan/Sembunyikan, Pengaturan, dan Keluar. Tersedia di Windows.

## Wajah & ekspresi

Rig Aemeath tidak punya morph target/blendshape, tetapi memiliki 20 bone wajah di
bawah `Bip001Head`. Ekspresi karena itu dibangun dari dua lapis:

- **Pose bone wajah** untuk senyum, kaget, sedih, marah, sayang, dan berpikir,
  ditambah micro-motion halus agar wajah tidak terasa beku.
- **Decal atlas** (`assets/ui/face_decals.png`) yang diproyeksikan ke area mulut
  dan dagu di UV wajah, lalu di-blend sesuai bobot ekspresi. Transisi memakai
  crossfade 0,28 s; ekspresi netral tidak mengencerkan decal ekspresi lain.

Rig tidak punya bone kelopak mata, jadi **blink** dibuat dengan menyusutkan
primitif mata secara vertikal di shader. Tekstur wajah sudah memuat kelopak mata
tertutup, sehingga hasilnya terbaca sebagai blink alami, bukan mata yang hilang.
Jadwalnya acak 2,4–7 s dan kadang melakukan double-blink. Saat speech bubble
tampil, decal mulut terbuka ditumpuk agar karakter terlihat sedang bicara.
Variasi ekspresi idle berkala (tersenyum, berpikir, sayang) melengkapi wajah, dan
mood partner (senang, sedih, marah, sayang, penasaran) memilih ekspresi secara
otomatis, jadi tidak ada tombol animasi manual.

## Otonomi

Karakter bergerak sendiri secara alami tanpa LLM:

- **Gesture otomatis** — wave, dance, atau look-around dipilih acak setiap 14–30 s
  (atau 2–4 s dengan `RP_AUTONOMY_FAST`). Setiap gesture berdurasi tetap lalu
  kembali ke idle.
- **Jalan keliling layar** — sesekali (25% dari decision) karakter berjalan
  3,5–6,5 s sambil window overlay bergeser horizontal. Arah dipilih ke sisi yang
  masih lapang, kecepatan ~95 px/s, dan posisi dijepit ke batas monitor aktif.
  Karakter menoleh ke arah jalan. Jalan berhenti di tepi layar, saat UI dibuka,
  saat drag, atau saat window-perch aktif.
- **Ekspresi idle** — wajah berganti halus setiap 9–21 s agar tidak kaku.
- **Obrolan proaktif** — partner kadang menyapa atau berkomentar berdasarkan jam,
  app yang sedang aktif, dan affection; interval 52–110 s.
- **Greeting** — melambaikan tangan saat user kembali setelah idle 2+ menit.
- **Reaksi kursor** — jika kursor diam dekat karakter >1.2 s, karakter bereaksi
  (wave atau look-around), dengan cooldown 28 s.
- **App switch glance** — 30% chance menoleh saat foreground app berubah.
- **Pause otomatis** — otonomi berhenti saat UI terbuka, dragging, atau fullscreen.
- **Overlay hide** — overlay otomatis tersembunyi saat app lain fullscreen
  (opt-out: `RP_NO_HIDE_FULLSCREEN=1`).

## Partner & AI

Partner brain berjalan lokal dan offline: mood dan affection berevolusi dari
interaksi, nama user diingat, dan balasan disusun dari aturan bahasa Indonesia/
Inggris. Ini membuat karakter tetap responsif tanpa API key.

LLM bebas-form aktif otomatis jika salah satu API key tersedia:

```powershell
$env:RP_LLM_KEY = "sk-..."
# opsional:
$env:RP_LLM_URL = "https://api.openai.com/v1/chat/completions"
$env:RP_LLM_MODEL = "gpt-4o-mini"
cargo run --release
```

Request berjalan di thread terpisah sehingga UI tetap 30 FPS. Jika koneksi gagal,
partner kembali ke balasan lokal. Tanpa screen awareness, hanya teks chat (dan nama
yang kamu sebutkan) yang dikirim ke endpoint. Endpoint harus kompatibel dengan
format chat completions OpenAI (`choices[0].message.content`). Panel pengaturan
menampilkan **AI online/offline** sesuai ada tidaknya key.

## Screen awareness (opt-in)

Karakter bisa "melihat" window yang sedang aktif kalau kamu mengaktifkannya.
Fitur ini **mati secara default** dan capture saat ini hanya tersedia di Windows.

- Aktifkan baris **Lihat layar** / **Screen vision** di Pengaturan. Baris hanya
  bisa diaktifkan bila capture didukung; bila LLM belum online, pengaturan tetap
  tersimpan dan mulai bekerja saat API key tersedia.
- Saat chat dibuka, partner menangkap window non-overlay terakhir, memperkecilnya
  ke maksimal 1152x720, lalu mengirim JPEG bersama pesanmu ke endpoint LLM.
- Saat idle, partner sesekali (maksimal tiap 4 menit) melihat window aktif dan
  memberi satu komentar singkat. Observasi dilewati saat UI terbuka, dragging,
  fullscreen, overlay tersembunyi, atau user idle lebih dari 2 menit.
- Screenshot hanya ada di memori selama request; tidak ditulis ke disk dan tidak
  disimpan di config maupun history. Data tetap meninggalkan mesin lewat endpoint
  yang sama dengan chat, jadi perlakukan seperti isi chat biasa.
- Prompt meminta model tidak mengulang password, token, atau pesan pribadi, dan
  overlay/chat tidak dijadikan target capture. Tetap waspada: apa pun yang terlihat
  di window target bisa terbaca model.
- Fallback: bila window aktif tidak tersedia, monitor yang sama dengan overlay
  dipakai. Di platform non-Windows baris settings dinonaktifkan.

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

## Persistensi, autostart & single-instance

State harian disimpan otomatis saat pengaturan berubah, setelah drag/jalan selesai,
dan saat aplikasi keluar:

- **Lokasi config** — Windows: `%APPDATA%\RustPartner\config.json`; Linux:
  `${XDG_CONFIG_HOME:-~/.config}/rustpartner/config.json`. Override dengan
  `RP_CONFIG=/path/config.json`.
- **Yang disimpan** — bahasa, otonomi, window-perch, posisi bebas (bukan posisi
  perch), nama user, affection, mood, dan 12 entri terakhir percakapan.
- **Bukan yang disimpan** — speech bubble yang sedang tampil, request LLM yang
  masih berjalan, dan posisi saat sedang menempel di window.
- **Autostart** — toggle **Mulai otomatis** di Pengaturan. Windows memakai
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`; Linux menulis
  `~/.config/autostart/rustpartner.desktop`. State dibaca dari OS, bukan dari
  config, sehingga tetap sinkron bila diubah lewat sistem.
- **Single-instance** — proses kedua keluar dengan log peringatan. Lock file
  (`instance.lock`) berada di folder config yang sama.
- **Posisi off-screen** — posisi tersimpan hanya dipakai bila overlay masih
  beririsan dengan monitor yang tersedia; kalau monitor dilepas, karakter kembali
  ke posisi default.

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
| `RP_EXPRESSION` | Paksa ekspresi: `neutral`, `smile`, `surprise`, `sad`, `angry`, `affection`, `thinking`. Untuk diagnostik. |
| `RP_EXPRESSION_AMOUNT` | Kekuatan ekspresi `0..1` (default `1`). |
| `RP_BLINK` | Paksa blink `0..1` (diagnostik tampilan mata). |
| `RP_SPEECH` | Tampilkan teks speech bubble tertentu saat start. |
| `RP_CAMERA` | `face` untuk kamera close-up wajah (diagnostik ekspresi). |
| `RP_LANG` | `en` untuk mulai dalam bahasa Inggris; default mengikuti config. |
| `RP_CONFIG` | Path config alternatif (berguna untuk test/diagnostik). |
| `RP_MENU` | Buka menu konteks saat start (diagnostik tampilan). |
| `RP_SETTINGS` | Buka panel pengaturan saat start. |
| `RP_CHAT` / `RP_CHAT_TEXT` | Buka chat saat start, opsional dengan teks awal. |
| `RP_AUTONOMY` | `1`/`on` paksa aktif, `0`/`off` paksa mati. Default: nilai tersimpan; diagnostik mematikan otonomi. |
| `RP_AUTONOMY_FAST` | Interval pendek (2–4 s) untuk testing otonomi dan jalan. |
| `RP_EXIT_AFTER` | Keluar otomatis setelah N detik (diagnostik/capture). |
| `RP_NO_HIDE_FULLSCREEN` | Jangan sembunyikan overlay saat fullscreen. |
| `RP_PERCH` | `1`/`on` untuk mengaktifkan window-perch saat start; default mengikuti config. |
| `RP_VISION` | `1`/`on` atau `0`/`off` untuk override screen awareness; default mengikuti config. Override ini tidak mengubah config tersimpan. |
| `RP_DEBUG_CONTEXT` | Log foreground window info setiap berubah. |
| `RP_LLM_KEY` / `OPENAI_API_KEY` | API key untuk mengaktifkan LLM opsional. |
| `RP_LLM_URL` | Endpoint chat completions (default OpenAI). |
| `RP_LLM_MODEL` | Nama model (default `gpt-4o-mini`). |
| `RP_TZ_OFFSET` | Offset zona waktu untuk sapaan berbasis jam (default `7`). |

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

Clip walk tidak memiliki root motion; saat otonomi memutuskan berjalan, aplikasi
yang menggeser window overlay dan karakter memutar badan ke arah gerak. Model
`assets/models/aemeath.glb` adalah sumber statis.

Aset UI tambahan:

| Aset | Isi |
|------|-----|
| `assets/ui/face_decals.png` | Atlas 7 ekspresi (neutral, smile, surprise, sad, angry, affection, thinking), tile 512×512. |
| `assets/ui/decal_*.png` | Tile sumber per ekspresi untuk tuning. |
| `assets/ui/font_atlas.png` | Atlas glyph Segoe UI untuk semua teks UI (ASCII + heart). |

Tidak ada tombol aksi/animasi di layar. Ekspresi dan gerakan dipilih oleh partner
brain dan scheduler otonomi.

## Struktur proyek

```
src/
├── main.rs          # entry point, logging, single-instance guard, module declarations
├── app.rs           # state + ApplicationHandler: interaksi, chat, drag, perch, jalan, autonomy
├── config.rs        # config JSON atomik + path platform + tests
├── instance.rs      # single-instance file lock + tests
├── autostart.rs     # Windows Run key / Linux .desktop + tests
├── tray.rs          # tray icon Windows: show/hide, settings, quit
├── partner.rs       # partner brain: mood, affection, memori, balasan lokal, LLM async + tests
├── i18n.rs          # helper bahasa Indonesia/Inggris
├── platform.rs      # Win32 helpers: cursor, click-through, idle, foreground, fullscreen, window rect
├── autonomy.rs      # rule-based behavior scheduler + walk decisions + tests
├── perch.rs         # perhitungan posisi & skala window-perch + tests
├── vision.rs        # capture window GDI, downscale, JPEG data URL + tests
└── render/
    ├── mod.rs           # Renderer wgpu: surface, SSAA, pipeline PBR, UI, ekspresi, screenshot
    ├── gltf_loader.rs   # Loader GLB, skinning, material, sampling clip, gesture prosedural
    ├── retarget.rs      # Retargeting clip eksternal ke skeleton target
    ├── expression.rs    # Pose bone wajah + micro-motion + tests
    ├── animation.rs     # Action/ActionState, Expression, layer decal
    ├── ui.rs            # immediate-mode UI: speech, menu, settings, chat + tests
    ├── font.rs          # Metrik glyph atlas runtime
    ├── shader.wgsl      # PBR, normal mapping, alpha, face decal, tone mapping
    └── blit.wgsl        # Fullscreen blit SSAA + komposit UI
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

### Ekspresi wajah

- Pose ekspresi diterapkan sebagai rotasi tambahan pada 20 bone wajah setelah
  sampling clip dan gaze, sehingga tetap kompatibel dengan retargeting dan model
  lain yang memakai nama bone Bip001 serupa.
- Decal ekspresi diproyeksikan memakai UV asli mesh wajah pada rect
  `[0.36, 0.36, 0.64, 0.66]`; hanya primitive dengan material bernama `Face` yang
  menerima decal.
- Atlas decal sengaja di-upload tanpa mipmap. Mipmap akan mencampur tile ekspresi
  yang bersebelahan di atlas dan menimbulkan bocor warna di tepi mulut.
- Crossfade bobot ekspresi dipakai untuk pose bone dan decal; ekspresi netral
  berbobot nol agar transisi ke ekspresi nyata tidak memudar.

### UI runtime

- UI digambar sebagai mesh warna + mesh glyph dari atlas font, dikomposit setelah
  scene 3D pada target SSAA yang sama.
- Bubble/menu/settings/chat memakai layout piksel overlay, sehingga tetap tajam
  dan konsisten saat window di-resize.
- Chat input satu baris menampilkan bagian akhir teks jika melebihi lebar bar
  (scrolling ala text field), dengan caret berkedip.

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
