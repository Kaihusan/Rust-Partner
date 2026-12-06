# RustPartner — Progress & Lessons Learned

## Milestone 3 (Animasi) — Selesai

- Overlay transparan + always-on-top via DirectComposition (Windows) / compositor alpha (Linux).
- Model Aemaeth skinned dari `assets/models/aemeath_idle.glb` dengan satu clip statis.
- Semua animasi prosedural di atas clip dasar: idle (napas, weight shift, glance, rambut),
  wave, dance, look-around, walk in-place.
- Menu aksi 5 tombol (Idle/Wave/Dance/Look around/Walk); crossfade 0.22 s antar aksi.
- Head tracking: spine1 → neck → head menoleh ke arah kursor.
- Screenshot F12.

## Milestone 4 (Desktop MVP) — Selesai

### Apa yang dibangun

| Fitur | File | Catatan |
|-------|------|---------|
| Global cursor tracking | `src/platform.rs` | Win32 `GetCursorPos` + `ScreenToClient`; karakter mengikuti kursor di mana pun di desktop, bukan hanya di dalam window overlay. |
| Click-through transparan | `src/platform.rs` | Toggle `WS_EX_TRANSPARENT` langsung via `GetWindowLongPtrW`/`SetWindowLongPtrW`. Tidak pakai `WS_EX_LAYERED` supaya tidak konflik dengan DirectComposition. Area karakter interaktif, area kosong click-through. |
| Click-vs-drag | `src/app.rs` | Press + release di karakter → buka menu. Press + geser >5 px → drag window. Drag pakai koordinat layar (screen coords) supaya stabil, bukan client coords yang feedback loop. |
| Autonomy scheduler | `src/autonomy.rs` | Rule-based, seeded RNG. Gesture otomatis (wave/dance/look-around) dengan durasi tetap lalu kembali idle. Cooldown antar gesture. Reaksi kursor dekat, greeting setelah user kembali dari idle 2+ menit, glance saat foreground app berubah. Pause saat menu/drag/fullscreen. |
| Foreground/fullscreen awareness | `src/platform.rs` | `GetForegroundWindow` → process name + window title. Fullscreen detection: `GetWindowRect` vs `MonitorFromWindow` bounds, toleransi 2 px. Exclude `explorer.exe` (shell) dan `IsZoomed` (maximized ≠ fullscreen). |
| Overlay hide saat fullscreen | `src/app.rs` | `window.set_visible(false)` saat app lain fullscreen. Opt-out via `RP_NO_HIDE_FULLSCREEN=1`. |
| Logging | `src/main.rs` | `RP_LOG=debug/trace/warn/error/info`. |

### Environment variables

| Variable | Efek |
|----------|------|
| `RP_LOG` | Level logging: `trace`, `debug`, `info` (default), `warn`, `error`. |
| `RP_MODEL` | Path GLB alternatif. |
| `RP_ACTION` | Mulai di aksi tertentu (0–4). Disable autonomy by default. |
| `RP_CAPTURE_DIR` | Rekam 14 frame ke folder (BMP). Disable autonomy by default. |
| `RP_GAZE` | Override arah pandang, format `x,y`. Disable autonomy by default. |
| `RP_MENU` | Buka menu saat start. |
| `RP_AUTONOMY` | `1`/`on` paksa aktif, `0`/`off` paksa mati. Default: aktif kecuali ada diagnostik. |
| `RP_AUTONOMY_FAST` | Interval pendek (2–4 s) untuk testing. |
| `RP_NO_HIDE_FULLSCREEN` | Jangan sembunyikan overlay saat fullscreen. |
| `RP_DEBUG_CONTEXT` | Log foreground window info setiap berubah. |

### Pelajaran teknis

1. **`windows-sys` 0.52 pakai `isize`/`HWND = isize`, bukan pointer.**
   `.is_null()` tidak ada di `isize`; gunakan `== 0` untuk null check.

2. **Maximized window bukan fullscreen.**
   `GetWindowRect` pada window maximized mengembalikan rect yang lebih besar dari monitor (karena resize border tersembunyi: -8,-8,1928,1088 pada monitor 1920×1080). `IsZoomed()` harus dicek dan di-exclude dari deteksi fullscreen.

3. **DWM extended frame bounds terlalu akurat untuk fullscreen check.**
   `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)` mengembalikan visible bounds yang persis sama dengan monitor untuk maximized windows, menyebabkan false positive. Solusi: pakai `GetWindowRect` saja + exclude `IsZoomed`.

4. **Drag window harus pakai screen coordinates, bukan client coordinates.**
   Client coords bergeser saat window bergerak, menyebabkan feedback loop (window loncat). Solusi: hitung `outer_position + client_pos` sebagai screen position, lalu delta dari screen ke screen.

5. **`WS_EX_TRANSPARENT` tanpa `WS_EX_LAYERED`.**
   winit's `set_cursor_hittest(false)` menambahkan `WS_EX_LAYERED` yang bisa konflik dengan DirectComposition swapchain. Manipulasi `GWL_EXSTYLE` langsung via `SetWindowLongPtrW` lebih aman.

6. **`WS_EX_TRANSPARENT` harus di-clear saat menu terbuka.**
   Kalau tidak, klik menu akan tembus ke app di belakang.

7. **Autonomy harus di-pause saat menu terbuka, dragging, dan fullscreen.**
   Kalau tidak, gesture otomatis bisa mengganggu interaksi user.

8. **Global cursor polling di `about_to_wait` (~30 Hz) cukup smooth.**
   Tidak perlu thread terpisah. Foreground/idle polling lebih mahal → 2× per detik sudah cukup.

9. **Seeded RNG sederhana (xorshift64) cukup untuk autonomy.**
   Tidak perlu `rand` crate. Seed dari `SystemTime::now().as_nanos()`.

10. **`explorer.exe` shell window harus di-exclude dari fullscreen detection.**
    Desktop dan taskbar explorer.exe bisa match fullscreen bounds.

### Validasi yang sudah dilakukan

- ✅ `cargo check --all-targets` clean
- ✅ `cargo test` — 11 unit tests pass (5 autonomy: disabled, menu/drag pause, user action priority, scheduled gesture returns to idle, greeting after system idle; 6 perch: scaling, too-close rejection, maximized rejection, edge clamping, secondary monitor, overlay-height scaling)
- ✅ Capture frames: gaze neutral, gaze left, gaze right — head tracking correct
- ✅ Global cursor: karakter mengikuti kursor di luar window (cursor di kiri layar → menoleh kiri, cursor di kanan → menoleh kanan)
- ✅ Click-through: `WS_EX_TRANSPARENT` aktif di area kosong, mati di area karakter
- ✅ Click → menu → select action: verified via automated mouse_event
- ✅ Drag: verified via automated mouse_event, window position bergeser sesuai delta
- ✅ Autonomy: gesture otomatis muncul dan kembali ke idle, log verified
- ✅ Fullscreen detection: maximized Edge tidak trigger hide (after fix), log confirmed

### Struktur file

```
src/
├── main.rs          # entry point, RP_LOG, module declarations
├── app.rs           # state + ApplicationHandler: menu, drag, tick, autonomy wiring
├── platform.rs      # Win32 helpers: cursor, click-through, idle, foreground, fullscreen
├── autonomy.rs      # rule-based behavior scheduler + unit tests
└── render/
    ├── mod.rs           # Renderer: surface, pipeline, menu, gaze smoothing, screenshot
    ├── gltf_loader.rs   # GLB loader, skinning, procedural gestures, apply_gaze
    ├── animation.rs     # Action/ActionState
    └── shader.wgsl
```

## Milestone 5 (Window Perch) — Selesai

### Apa yang dibangun

| Fitur | File | Catatan |
|-------|------|---------|
| Perch placement | `src/perch.rs` | Fungsi murni `placement(window, monitor, overlay)` → posisi overlay + skala. Karakter diskalakan agar muat di ruang atas window; kaki menempel di tepi atas. Unit tests untuk scaling, window terlalu dekat atas, maximized, clamping tepi monitor, monitor sekunder, dan overlay yang di-resize. |
| Foreground geometry | `src/platform.rs` | `foreground_geometry()` ringan (tanpa query process) untuk polling tiap tick: HWND, class, rect, monitor, fullscreen, shell/popup flags. `window_available()` memvalidasi window yang sedang di-perch. |
| Perch state machine | `src/app.rs` | `perch_enabled`, target, posisi halus, `perch_hwnd`, `free_position`. Snap saat pindah window, smoothing ~100 ms saat window digeser. Suspend ke posisi bebas saat window maximized/minimized/kurang ruang; tetap armed untuk window berikutnya. |
| Dynamic scale | `src/render/mod.rs` | `set_perch(active, scale)`; model diskalakan di sekitar telapak kaki (`anchor = -0.89 * (1 - scale)`) supaya kaki tetap di tepi window. Hitbox klik ikut skala. |
| Toggle | `src/app.rs`, `src/platform.rs` | `RP_PERCH=1` saat start; **P** saat overlay fokus; **Ctrl+Alt+P** global via polling `GetAsyncKeyState` + edge detection. Drag dan klik karakter mematikan perch. |
| Window filtering | `src/platform.rs`, `src/app.rs` | Skip own window, shell (Progman/WorkerW/taskbar), popup/tool window (`#32768`, `WS_EX_TOOLWINDOW`), fullscreen, minimized, maximized, dan ruang atas <180 px. |
| Menu saat perch | `src/app.rs` | Menu digambar di top-left overlay; saat karakter diklik dalam mode perch, overlay kembali ke posisi bebas dulu agar menu terlihat. |

### Pelajaran teknis

1. **Skala harus di-anchor di telapak kaki, bukan di tengah model.**
   Fitted box model berakhir di `y = -0.89`; telapak kaki ada di batas itu. Anchor
   `-0.80` membuat kaki naik ~14 px saat karakter mengecil sehingga tampak melayang.
   Anchor `-0.89` membuat kaki tetap menempel di tepi window.

2. **Overlay boleh berada sebagian di atas layar.**
   Saat perch pada window yang tidak terlalu tinggi, overlay 640×640 bisa berada di
   `y` negatif. Windows menerima posisi negatif; hanya karakter yang perlu terlihat.
   Jangan clamp posisi overlay ke work area, cukup clamp pusat karakter.

3. **Foreground window cukup untuk perch, tapi query process terlalu mahal per tick.**
   `GetForegroundWindow` + class + rect + monitor murah; query process name tetap
   di poll 2 Hz untuk autonomy. `foreground_geometry()` dipisah dari
   `foreground_window()`.

4. **Popup dan tool window harus di-skip.**
   Context menu (`#32768`) dan window `WS_EX_TOOLWINDOW` bisa menjadi foreground
   sesaat; tanpa filter, karakter loncat ke atas menu. Shell class (desktop/taskbar)
   juga di-skip.

5. **Suspend berbeda dari disable.**
   Saat window maximized/minimized/tidak ada ruang, karakter kembali ke posisi bebas
   tapi mode perch tetap armed. Saat window perchable berikutnya fokus, karakter
   langsung snap ke atasnya. `perch_target` dipakai sebagai penanda "sedang perch".

6. **Drag harus mematikan perch dan menyimpan posisi akhir.**
   Kalau tidak, karakter bisa snap balik ke window lama atau restore posisi bebas
   yang stale. Drag memakai `disable_perch(false)` (jangan restore saat tombol masih
   ditekan), lalu `free_position` diperbarui saat mouse dilepas.

7. **Global hotkey tanpa message loop.**
   `GetAsyncKeyState(VK_CONTROL/VK_MENU/'P')` di-poll 30 Hz + edge detection cukup
   untuk Ctrl+Alt+P. Event `P` lokal harus di-skip saat Ctrl/Alt ditekan supaya
   tidak toggle dua kali. `ModifiersChanged` perlu dilacak terpisah di winit 0.30
   (`KeyEvent` tidak punya field modifiers).

8. **Hitbox klik harus ikut skala perch.**
   Karakter yang mengecil meninggalkan ruang kosong di overlay; hitbox lama membuat
   area kosong ikut menangkap klik dan memblokir window di belakang.

### Validasi yang sudah dilakukan

- ✅ `cargo check --all-targets` clean
- ✅ `cargo test` — 11 tests pass
- ✅ Perch visual: window 900×500 di `(300,500)` → overlay `(430,-81,1070,559)`, skala 0.833, kaki tepat di title bar (screen capture)
- ✅ Follow: window digeser ke `(500,600)` → overlay `(630,19,1270,659)`
- ✅ Suspend: window maximized → overlay kembali ke `(200,160,840,800)`; restore → perch lagi
- ✅ Toggle: `P` saat fokus dan `Ctrl+Alt+P` global (foreground tetap window lain) → off/on benar
- ✅ Klik karakter saat perch → overlay kembali ke posisi bebas, menu terbuka, Wave berhasil dipilih
- ✅ Drag saat perch → perch off (`restore_free=false`), overlay bergeser +150 px, tidak snap balik
- ✅ Click-through tetap benar saat karakter mengecil (hitbox mengikuti skala)

### Struktur file

```
src/
├── main.rs          # entry point, RP_LOG, module declarations
├── app.rs           # state + ApplicationHandler: menu, drag, perch, tick, autonomy wiring
├── platform.rs      # Win32 helpers: cursor, click-through, idle, foreground, fullscreen, window rect
├── autonomy.rs      # rule-based behavior scheduler + unit tests
├── perch.rs         # perch placement math + unit tests
└── render/
    ├── mod.rs           # Renderer: surface, pipeline, menu, gaze smoothing, perch scale, screenshot
    ├── gltf_loader.rs   # GLB loader, skinning, procedural gestures, apply_gaze
    ├── animation.rs     # Action/ActionState
    └── shader.wgsl
```

## Milestone 6 (Kualitas Visual & Animasi) — Selesai

### Apa yang dibangun

| Fitur | File | Catatan |
|-------|------|---------|
| Model HQ | `assets/models/aemeath_idle_hq.glb` | Rebuild dari `aemeath_idle.glb`: tekstur sumber 1024 px, 14 image, 8 material dengan normal map, tangen, 1 UV set, maks 4 influence, 1 clip idle 2 s. Hair/bangs normal scale 0.25 di-bake. |
| PBR loader | `src/render/gltf_loader.rs` | Normal, metallic-roughness, occlusion, emissive, faktor material, alpha mode, color space texture, tangen. `Rig`/`load_rig` memisahkan skeleton+clip dari mesh. |
| PBR shader | `src/render/shader.wgsl` | Normal mapping, occlusion, emissive, metallic-roughness sederhana, premultiplied alpha, tone mapping. Rekonstruksi Z untuk normal map RG-only. |
| SSAA 2× | `src/render/mod.rs`, `src/render/blit.wgsl` | Scene offscreen 2× + fullscreen blit; turun ke 1× di atas 4096×4096 piksel. Menghindari MSAA yang menyebabkan device removal. |
| Retargeting | `src/render/retarget.rs` | Mapping semantik UAL/Mixamo → Bip001, rest-direction alignment, yaw dari sumbu lateral, skala translasi pinggul dari panjang kaki, twist axial hanya pelvis/spine/head. Channel di-bake ke target-local. |
| Clip eksternal | `assets/animations/` | UAL `Walk_Loop` (1,33 s) → Walk; Vuena `dance` (1,60 s) → Dance; Vuena `wave` (1,60 s) → Wave. Fallback prosedural bila tidak cocok. |
| Diagnostik | `src/render/mod.rs`, `src/app.rs` | `RP_ANIMATIONS`, `RP_NO_RETARGET`; default model HQ. |

### Pelajaran teknis

1. **Texture lama bukan sumber masalah; normal map yang merusak tampilan.**
   Base texture HQ cocok dengan PNG sumber. Normal map rambut full-strength membuat
   highlight dan kain tampak pucat/“burik”; scale 0.25 + rekonstruksi normal RG-only
   memulihkan warna dan detail.

2. **Alpha `_D` bukan opacity untuk body/hair/bangs.**
   Channel alpha di diffuse adalah mask. Memakainya sebagai opacity membuat karakter
   tembus pandang. Hanya `Fx01_D` yang benar-benar blend.

3. **MSAA tidak aman di GPU integrated ini.**
   4× → `DXGI_ERROR_DEVICE_REMOVED (0x887A0005)`; 2× ditolak karena
   `Bgra8UnormSrgb` tidak mendukung sample count 2. SSAA 2× via texture offscreen
   + blit memberi tepi lebih halus tanpa device removal.

4. **Retargeting T-pose tidak bisa hanya menyalin delta rotasi world.**
   Source T-pose punya twist besar saat swing diekstrak; delta penuh memutar mesh
   lengan di porosnya. Solusi: arahkan bone target ke arah bone source, lalu
   tambahkan twist axial hanya untuk pelvis/spine/head. Twist limb dibuang.

5. **Rest pose dan proporsi harus dikompensasi terpisah.**
   Yaw dari sumbu lateral kiri-kanan, skala translasi pinggul dari rasio panjang
   kaki, dan arah bone dari child/parent. Tanpa itu kaki melayang atau badan miring.

6. **Pemilihan source per aksi penting.**
   Walk UAL lebih natural daripada walk Vuena; dance dan wave Vuena lebih baik
   daripada clip UAL. Tidak ada satu library yang menang untuk semua gerakan.

7. **Arah yaw `Bip001Head` terbalik terhadap ruang layar.**
   Rotasi +Y lokal menoleh ke kanan karakter (kiri layar). Gaze harus memakai
   `-dir.x` agar kursor di kanan layar menoleh ke kanan. Diverifikasi dengan
   capture kursor kiri/kanan dan `RP_GAZE=±1`.

8. **Swing-twist end bone tidak boleh memakai arah parent→bone.**
   Untuk `Bip001Head` (tanpa child), arah parent→bone digerakkan oleh leher,
   bukan rotasi kepala. Residual twist-nya jadi hampir tegak lurus terhadap
   sumbu bone, dan tanda sumbu berbalik di tengah walk (`t≈0,375 s` dan
   `t≈1,083 s`), membuat kepala menyentak 11–14° dalam satu frame. Solusi:
   putar rest direction dengan delta world untuk mendapat sumbu bone yang
   sebenarnya, lalu hitung sudut twist lewat proyeksi quaternion
   (`2·atan2(dot(q.xyz, axis), q.w)`) agar kontinu di sekitar nol. Regression
   test memastikan seluruh rantai axial tidak melompat >4° per key.

### Validasi yang sudah dilakukan

- ✅ `cargo fmt --all`, `cargo check --all-targets` clean (tanpa warning)
- ✅ `cargo test --quiet` — 12 tests pass (termasuk
  `walk_axial_chain_stays_smooth`: delta rotasi world pelvis/spine/neck/head
  <4° per key; sebelumnya head 11–14°)
- ✅ Capture walk 14 frame setelah fix: kepala halus, tidak ada snap; wave dan
  dance tetap benar
- ✅ Capture HQ 14 frame: menu, idle, look-around, wave, dance, walk — material,
  tepi, dan pose benar
- ✅ Retarget log: Walk 1,33 s/23 channel, Dance 1,60 s/23 channel, Wave 1,60 s/23 channel
- ✅ Menu klik → Wave: menu tertutup, crossfade 0,22 s, clip wave berjalan (capture frame 8–13)
- ✅ Autonomy fast: wave → idle → look → idle berulang, tanpa error
- ✅ Window-perch dengan window uji 900×200 di (300,850): overlay (430,269,1070,909);
  digeser +200 px → overlay (630,269,1270,909), kaki tetap di tepi window
- ✅ Click-through: area kosong `WS_EX_TRANSPARENT=true`, area karakter `false`
- ✅ Head tracking: kursor kanan → menoleh kanan, kursor kiri → kiri;
  `RP_GAZE=1,0`/`-1,0` sesuai arah layar
- ✅ Fallback prosedural via `RP_NO_RETARGET=1` untuk wave/dance/walk
- ✅ Release startup: adapter → siap ~0,52 s (HQ load + retarget + GPU preparation)

### Struktur file

```
src/
├── main.rs          # entry point, RP_LOG, module declarations
├── app.rs           # state + ApplicationHandler: menu, drag, perch, tick, autonomy wiring
├── platform.rs      # Win32 helpers: cursor, click-through, idle, foreground, fullscreen, window rect
├── autonomy.rs      # rule-based behavior scheduler + unit tests
├── perch.rs         # perch placement math + unit tests
└── render/
    ├── mod.rs           # Renderer: surface, SSAA, PBR pipeline, menu, gaze, perch scale, screenshot
    ├── gltf_loader.rs   # GLB loader, skinning, materials, clip sampling, procedural gestures
    ├── retarget.rs      # external clip retargeting onto the target skeleton
    ├── animation.rs     # Action/ActionState
    ├── shader.wgsl      # PBR, normal mapping, alpha, tone mapping
    └── blit.wgsl        # fullscreen SSAA blit + menu compositing
```

## Milestone 7 (Partner Otonom & Ekspresi) — Selesai

### Apa yang dibangun

| Fitur | File | Catatan |
|-------|------|---------|
| Ekspresi wajah | `src/render/expression.rs`, `src/render/animation.rs` | Rig tidak punya morph target; 20 bone wajah di bawah `Bip001Head` dianimasikan untuk senyum, kaget, sedih, marah, sayang, berpikir, plus micro-motion. Pose diterapkan setelah clip dan gaze. |
| Decal ekspresi | `src/render/mod.rs`, `src/render/shader.wgsl`, `assets/ui/face_decals.png` | Atlas 7 tile diproyeksikan ke UV wajah pada rect `[0.36,0.36,0.64,0.66]`; hanya material `Face`. Crossfade bobot pose + decal 0,28 s. |
| Partner brain | `src/partner.rs` | Mood, affection, energi, ingatan nama, reaksi pet/drag/chat, obrolan proaktif kontekstual (jam, foreground app), balasan lokal bilingual. |
| LLM opsional | `src/partner.rs` | Aktif jika `RP_LLM_KEY`/`OPENAI_API_KEY` di-set; request OpenAI-compatible di thread terpisah dengan timeout 25 s dan fallback lokal. |
| UI partner | `src/render/ui.rs`, `src/render/font.rs` | Speech bubble, menu konteks, panel pengaturan, chat bar; layout piksel + atlas Segoe UI runtime. Chat satu baris menampilkan tail saat teks panjang. |
| Interaksi baru | `src/app.rs` | Klik = pet, double-click = chat, klik kanan = menu (Ngobrol/Pengaturan/Keluar). Tidak ada tombol animasi manual. Esc menutup UI atau keluar; Enter membuka/mengirim chat. |
| Pengaturan | `src/app.rs`, `src/render/ui.rs` | Bahasa ID/EN, otonomi on/off, window-perch on/off, status AI online/offline. |
| Jalan keliling layar | `src/app.rs`, `src/autonomy.rs` | `Decision::Walk` memutar clip walk sambil menggeser window ~95 px/s, arah ke sisi lapang, dijepit ke bounds monitor. Berhenti di tepi, UI, drag, atau perch. |
| Ekspresi otonom | `src/partner.rs` | Ekspresi idle berganti tiap 9–21 s; mood dan sentimen chat memilih ekspresi; tidak ada blink karena tidak ada bone kelopak. |

### Pelajaran teknis

1. **Tanpa blendshape, wajah harus dianimasikan lewat bone + tekstur.**
   Pose bone saja terlalu halus pada kamera full-body, sedangkan decal saja terlihat
   datar. Kombinasi keduanya memberi bentuk mulut/alis dan perubahan silhouette.

2. **Netral tidak boleh mengencerkan decal ekspresi.**
   Bobot total dipakai sebagai strength decal, dan ekspresi netral diberi bobot nol.
   Tanpa ini, transisi dari senyum ke netral memudar dua kali lebih cepat.

3. **Atlas decal tidak boleh memakai mipmap.**
   Tile 512×512 bersebelahan; mipmap level rendah mencampur tile tetangga dan
   menimbulkan warna bocor di sekitar mulut. Decal di-upload tanpa mipmap.

4. **Chat input perlu perilaku text field.**
   Bar selebar 460 px hanya muat ~50 karakter. Menampilkan suffix yang muat
   (bukan memotong dari awal) membuat caret tetap terlihat saat mengetik panjang.

5. **Jalan otomatis adalah gerakan window, bukan root motion.**
   Clip walk berjalan in-place. App memilih arah berdasarkan ruang kiri/kanan,
   menggeser `outer_position` per frame, memutar badan ke arah gerak, dan berhenti
   saat mencapai bounds monitor atau saat user membuka UI/drag.

6. **UI harus mematikan click-through sebelum panel bisa diklik.**
   Window transparan tetap meneruskan klik sampai `WS_EX_TRANSPARENT` dicabut.
   `ui_open` membuat seluruh overlay interaktif pada tick berikutnya; panel juga
   mengembalikan karakter dari perch agar posisinya tidak keluar layar.

7. **LLM tidak boleh memblokir render loop.**
   Request berjalan di thread dan hasilnya dipoll lewat channel. Timeout 25 s
   memunculkan balasan penyelamat; error koneksi memakai balasan lokal.

### Validasi yang sudah dilakukan

- ✓ `cargo check --all-targets` clean
- ✓ `cargo test --quiet` — 23 tests pass (termasuk ekspresi, UI, partner, autonomy walk)
- ✓ Capture wajah netral/senyum/kaget/sedih/marah — pose dan decal terlihat, mulut berubah
- ✓ Capture menu, pengaturan, dan chat — layout, teks Indonesia/Inggris, toggle, dan status AI benar
- ✓ Autonomi fast: walk pertama x=200 → 566 (3,85 s), walk kedua 566 → 1020 (4,78 s), finish log benar
- ✓ Arah jalan: badan berputar ke profil kanan (yaw +1,57) dan kiri (−1,57), capture
  menunjukkan karakter menghadap arah gerak, bukan meluncur menyamping
- ✓ Interaksi end-to-end via synthetic mouse/keyboard: pet, double-click chat, klik kanan menu,
  kirim chat, ingatan nama ("Nao"), Esc, toggle bahasa, otonomi on/off, dan Tutup
- ✓ LLM opsional diuji dengan mock OpenAI-compatible lokal: balasan mock tampil dan
  panel menunjukkan "AI online"; fallback lokal tetap aktif saat key kosong

### Struktur file

```
src/
├── main.rs          # entry point, RP_LOG, module declarations
├── app.rs           # state + ApplicationHandler: interaksi, chat, drag, perch, jalan, autonomy
├── partner.rs       # partner brain: mood, affection, balasan lokal, LLM async + tests
├── i18n.rs          # helper bahasa Indonesia/Inggris
├── platform.rs      # Win32 helpers: cursor, click-through, idle, foreground, fullscreen, window rect
├── autonomy.rs      # rule-based behavior scheduler + walk decisions + tests
├── perch.rs         # perch placement math + tests
└── render/
    ├── mod.rs           # Renderer: surface, SSAA, PBR pipeline, UI, ekspresi, screenshot
    ├── gltf_loader.rs   # GLB loader, skinning, materials, clip sampling, procedural gestures
    ├── retarget.rs      # external clip retargeting onto the target skeleton
    ├── expression.rs    # facial bone poses + micro-motion + tests
    ├── animation.rs     # Action/ActionState, Expression, decal layer
    ├── ui.rs            # immediate-mode speech/menu/settings/chat + tests
    ├── font.rs          # runtime glyph metrics
    ├── shader.wgsl      # PBR, normal mapping, alpha, face decal, tone mapping
    └── blit.wgsl        # fullscreen SSAA blit + UI compositing
```

## Milestone 8 (Fondasi Harian) — Selesai

### Apa yang dibangun

| Fitur | File | Catatan |
|-------|------|---------|
| Persistensi config | `src/config.rs` | JSON atomik (temp + rename), path `%APPDATA%\RustPartner` / `$XDG_CONFIG_HOME/rustpartner`, override `RP_CONFIG`, toleran BOM, fallback ke default bila file rusak. |
| Memori partner | `src/partner.rs` | `PartnerSnapshot` menyimpan nama user, affection, mood, dan 12 entri history. Speech yang sedang tampil dan request LLM tidak disimpan. |
| Window position | `src/app.rs` | Posisi bebas disimpan setelah drag/jalan selesai dan saat keluar; tidak menyimpan posisi perch. Posisi divalidasi terhadap monitor yang masih terpasang. |
| Single-instance | `src/instance.rs`, `src/main.rs` | Exclusive file lock lintas platform (`fs2`). Proses kedua keluar dengan warning; lock file berada di folder config yang sama. |
| Autostart | `src/autostart.rs` | Windows `HKCU\...\Run` (nilai `RustPartner`), Linux `~/.config/autostart/rustpartner.desktop`. State dibaca dari OS, path executable di-refresh saat start. |
| Tray icon | `src/tray.rs` | Ikon wajah digambar runtime; klik kiri show/hide, klik kanan menu Show/Hide, Settings, Quit. Label mengikuti bahasa aktif. Windows-only; platform lain tetap memakai menu konteks. |
| Settings | `src/render/ui.rs`, `src/app.rs` | Baris **Mulai otomatis** ditambahkan; toggle langsung menulis/menghapus entri startup OS. |
| Save on exit | `src/app.rs` | Close, Esc, Quit menu, tray Quit, dan render failure menyimpan config sebelum keluar. |

### Pelajaran teknis

1. **Autostart sebaiknya dimiliki OS, bukan diduplikasi di config.**
   Menyimpan boolean kedua di JSON menimbulkan konflik saat user mengubah startup
   lewat OS. Settings membaca `is_enabled()` dari registry/desktop file; saat aktif,
   path executable di-refresh setiap start agar tetap benar setelah app dipindah.

2. **Atomic write butuh rename yang menimpa file lama.**
   `std::fs::rename` di Windows memakai `MOVEFILE_REPLACE_EXISTING`, jadi temp file
   bisa langsung menggantikan config lama. `sync_all()` sebelum rename mengurangi
   risiko file kosong saat crash.

3. **Config yang diedit manual bisa ber-BOM.**
   PowerShell `Set-Content -Encoding utf8` menulis BOM; `serde_json` menolaknya.
   Loader sekarang membuang `U+FEFF` sebelum parsing dan mencatat error chain
   (`{err:#}`) agar masalah config mudah didiagnosis.

4. **Posisi perch tidak boleh ikut disimpan.**
   Saat menempel di window, posisi overlay adalah hasil perhitungan perch. Yang
   disimpan hanya `free_position`, supaya restart tidak membuka karakter melayang
   di tengah layar tanpa window perch.

5. **File lock lebih sederhana daripada named mutex + flock terpisah.**
   `fs2::try_lock_exclusive` memberi perilaku yang sama di Windows dan Linux.
   Lock file sengaja tidak dihapus saat exit; OS melepas lock saat proses berakhir,
   sehingga tidak ada race antara membuka dan menghapus file.

6. **Menu tray perlu message pump milik event loop.**
   `tray-icon` membuat window tersembunyi dan mengirim event lewat channel. Poll
   `MenuEvent::receiver()`/`TrayIconEvent::receiver()` di `about_to_wait` cukup,
   tanpa thread tambahan. Menu-on-left-click dimatikan agar klik kiri bisa
   show/hide dan klik kanan membuka menu.

### Validasi yang sudah dilakukan

- ✓ `cargo fmt`, `cargo check --all-targets` clean
- ✓ `cargo test` — 34 tests pass (config round-trip/BOM/corrupt, instance lock,
  registry autostart round-trip, partner snapshot, UI settings hit-test)
- ✓ Capture panel Pengaturan ID/EN: baris **Mulai otomatis** / **Start at login**
  tampil dan toggle terbaca
- ✓ Persistensi end-to-end: config `window: [350,240]`, bahasa Inggris, nama "Nao",
  affection 0.66, mood Happy, dan 2 history dimuat lalu ditulis kembali dengan benar
- ✓ Config baru: affection awal 0.35 (bukan 0), posisi `[200,160]`
- ✓ Single-instance: proses kedua exit 0 dan log
  `another RustPartner instance is already running`
- ✓ Tray: log `tray icon ready`; ikon dibuat tanpa error
- ✓ Autostart end-to-end via klik UI: registry value
  `"D:\it\rustpartner\target\debug\rustpartner.exe"` dibuat, lalu dihapus saat
  toggle dimatikan
- ✓ Semua run memakai `RP_CONFIG` di folder temp agar config user tidak tersentuh

### Struktur file

```
src/
├── main.rs          # entry point, logging, single-instance guard
├── app.rs           # state, interaksi, tray commands, save/quit hooks
├── config.rs        # config JSON atomik + tests
├── instance.rs      # single-instance file lock + tests
├── autostart.rs     # Windows Run key / Linux .desktop + tests
├── tray.rs          # tray icon Windows
├── partner.rs       # partner brain + snapshot/restore + tests
├── i18n.rs          # helper bahasa Indonesia/Inggris
├── platform.rs      # Win32 helpers
├── autonomy.rs      # rule-based behavior scheduler + tests
├── perch.rs         # perch placement math + tests
└── render/          # renderer, UI, ekspresi, retargeting
```

## Milestone 9 (Screen Awareness) — Selesai

### Apa yang dibangun

| Fitur | File | Catatan |
|-------|------|---------|
| Toggle + config | `src/config.rs`, `src/render/ui.rs`, `src/app.rs` | `vision: false` default; baris **Lihat layar** / **Screen vision** dengan status mati bila platform tidak mendukung. Toggle disimpan ke config. `RP_VISION=1/0` hanya override diagnostik. |
| Capture Windows | `src/vision.rs` | GDI `StretchBlt` dari region window non-overlay terakhir, downscale maksimal 1152x720, JPEG quality 74, base64 data URL. Fallback ke monitor yang sama. Platform lain memakai stub `SUPPORTED = false`. |
| Capture non-blocking | `src/vision.rs`, `src/app.rs` | `capture_async` berjalan di worker thread dan dipoll dari event loop. Chat memakai pre-capture saat dibuka; observasi memakai job yang sama. |
| Chat vision | `src/partner.rs` | `chat_with_screen` menempelkan `image_url` hanya ke pesan user terakhir; history lama tetap teks. System prompt meminta model tidak mengulang password, token, atau pesan pribadi. |
| Observasi proaktif | `src/app.rs`, `src/partner.rs` | Maksimal tiap 4 menit saat idle; dilewati saat UI terbuka, drag, fullscreen, overlay tersembunyi, atau user idle >120 s. Gagal/timeout tetap senyap. Chat user membatalkan observasi yang masih pending. |
| Isolasi history | `src/partner.rs` | Balasan observasi tidak masuk history karena tidak punya pasangan pesan user. `finish_observation` hanya menampilkan speech dan mood. |
| Fallback chat | `src/app.rs` | Bila pre-capture belum selesai, `send_chat` melakukan satu capture sinkron; bila capture gagal, chat tetap berjalan tanpa gambar. |

### Pelajaran teknis

1. **Capture layar harus memakai window kerja terakhir, bukan foreground saat chat.**
   Saat chat dibuka, foreground adalah overlay sendiri. Menyimpan rect window
   non-overlay terakhir (dan monitor-nya) membuat capture fokus ke window kerja,
   bukan seluruh layar dengan overlay di atasnya.

2. **Region window bisa keluar monitor.**
   Rect di-clip ke monitor, dan bila hasilnya terlalu kecil (<160x120) monitor
   penuh dipakai. Ini menghindari crop dialog sempit yang tidak informatif.

3. **Downscale lebih baik dilakukan oleh GDI.**
   `StretchBlt` langsung menggambar ke ukuran target, jadi tidak perlu mengalokasikan
   buffer 4K lalu mengecilkannya di CPU. Hasil 1920x1080 menjadi 1152x648.

4. **`GetDIBits` membutuhkan bitmap yang sudah di-deselect dari DC.**
   `SelectObject` harus mengembalikan objek sebelumnya sebelum membaca pixel;
   semua DC/bitmap dibersihkan di jalur sukses maupun gagal.

5. **JPEG + base64 tetap cukup kecil untuk chat.**
   Capture 1129x635 menghasilkan ~45-51 KB JPEG (~60-68 KB base64), jauh di bawah
   batas image provider, dan bisa dikirim bersama chat biasa.

6. **Observasi adalah bonus, bukan permintaan user.**
   Kegagalan, timeout, atau hasil kosong tidak boleh memunculkan fallback lokal.
   Balasannya juga tidak boleh masuk history, supaya percakapan berikutnya tidak
   dimulai dengan pesan assistant tanpa konteks.

7. **Pre-capture harus punya fallback sinkron.**
   Worker thread bisa belum selesai saat user langsung menekan Enter. Satu capture
   sinkron pada saat itu lebih baik daripada mengirim chat tanpa konteks layar.

### Validasi yang sudah dilakukan

- ✅ `cargo fmt --check`, `cargo check --all-targets` clean
- ✅ `cargo test` — 41 tests pass, 1 manual capture test ignored
- ✅ `cargo clippy --all-targets` — tidak ada warning baru; warning lama tetap
- ✅ Capture live: 1152x648, data URL 129.727 byte, JPEG valid
- ✅ E2E chat dengan mock OpenAI-compatible: request berisi 2 message,
  `image_url` JPEG 45.317 byte, gambar ter-decode 1129x635
- ✅ E2E observasi proaktif: request pertama muncul pada detik ke-75, berisi
  gambar JPEG 51.371 byte 1129x635, tanpa input chat
- ✅ Toggle UI: klik baris **Lihat layar** mengubah `vision: false → true` di config
- ✅ Restart membaca `vision: true` dari config; `RP_VISION=0` memaksa mati
- ✅ Override `RP_VISION` tidak ikut tersimpan saat app keluar
- ✅ Semua run memakai `RP_CONFIG` di folder temp agar config user tidak tersentuh

### Struktur file

```
src/
├── vision.rs        # capture GDI, crop/downscale, JPEG, base64 + tests
├── app.rs           # state vision, pre-capture chat, polling, observasi
├── partner.rs       # chat vision, observasi senyap, history isolation + tests
├── config.rs        # field vision + tests
└── render/ui.rs     # baris settings screen vision + hit-test
```

## Milestone 10 (Animation Liveliness) — Selesai

### Apa yang dibangun

| Fitur | File | Catatan |
|-------|------|---------|
| Blink | `src/render/mod.rs`, `src/render/shader.wgsl` | Primitif mata disusutkan vertikal di vertex shader (rig tidak punya bone kelopak). Pusat tiap mata dihitung dari bounds primitif, dikirim lewat uniform. Jadwal acak 2,4–7 s, 18% peluang double-blink; kurva cepat menutup, tahan, lalu membuka lebih lambat. `RP_BLINK` untuk diagnostik. |
| Idle berlapis | `src/render/gltf_loader.rs` | Napas menjalar lewat spine/neck/head, weight shift pelvis dengan counter-rotation spine, lutut/ankle lembut agar kaki tetap menapak, lengan menggantung lebih dekat tubuh dengan follow-through siku/pergelangan, glance sesekali, dan drift kepala multi-frekuensi. |
| Kain & rambut | `src/render/gltf_loader.rs` | Semua root chain `Bone_Hair`/`Bone_Skirt`/`Bone_Piao` bergerak dengan energi berbeda per aksi (idle 1.0, walk 1.8, dance 2.0), bukan hanya 10 bone tetap. |
| Gaze frame-rate independent | `src/render/mod.rs` | Smoothing memakai `1 - exp(-dt * 5.5)` sehingga kecepatan respons sama di FPS berapa pun. |
| Mulut bicara | `src/render/mod.rs`, `src/render/expression.rs` | Saat speech bubble tampil, decal mulut terbuka dianimasikan dengan dua frekuensi + gate frasa. Ekspresi surprise/angry yang sudah bermulut terbuka tidak ditimpa. |
| Transisi aksi | `src/render/mod.rs` | Crossfade masuk aksi diperpanjang 0,22 → 0,30 s agar perubahan pose tidak terasa menyentak. |

### Pelajaran teknis

1. **Blink butuh pusat mata per sisi.**
   Kedua mata berada dalam satu primitif, jadi shader memilih pusat x positif
   atau negatif berdasarkan posisi vertex, lalu menyusutkan y menuju pusat itu.
   Primitive yang tidak punya geometri di satu sisi mengembalikan `None` agar
   seluruh mesh tidak pernah runtuh ke origin.

2. **Kaki tetap ditanam saat lutut ditekuk.**
   Rotasi thigh dan foot masing-masing setengah dari rotasi calf membuat kaki
   bawah tetap vertikal dan telapak tidak melayang, tanpa IK.

3. **Rotasi chain hanya di root.**
   Memutar setiap segmen rambut mengalikan sudut di sepanjang chain. Rotasi
   diterapkan hanya pada segmen yang parent-nya bukan bagian chain yang sama.

4. **Idle tidak boleh berupa satu sine loop.**
   Beberapa frekuensi yang tidak kelipatan (0.95, 0.62/0.24/0.083, 0.11/0.037)
   membuat pose tidak pernah mengulang persis dan terlihat lebih hidup.

### Validasi yang sudah dilakukan

- ✅ `cargo fmt --check`, `cargo check --all-targets` clean
- ✅ `cargo test` — 43 tests pass, 1 manual capture test ignored
- ✅ `cargo clippy --all-targets` — tidak ada warning baru; warning lama tetap
- ✅ Capture idle full-body: stance rileks, kaki tetap menapak, lengan dan kepala
  bergerak halus antar frame
- ✅ Capture wajah `RP_BLINK=1`: mata tertutup dengan kelopak painted terlihat
- ✅ Capture wajah saat `RP_SPEECH`: mulut terbuka/tertutup bergantian
- ✅ Capture walk: clip retarget tetap dimainkan, kain mengikuti dengan energi lebih
- ✅ Semua run memakai `RP_CONFIG` di folder temp agar config user tidak tersentuh

### Struktur file

```
src/render/
├── mod.rs          # blink scheduler + shader uniform, speech decal, gaze smoothing
├── shader.wgsl     # squash primitif mata saat blink
├── gltf_loader.rs  # idle berlapis, cloth/hair follow-through, rotasi chain
├── expression.rs   # pose wajah + micro-motion
└── retarget.rs     # clip walk/wave/dance
```

## Next Steps

- [ ] Library animasi lebih luas (idle variation, emote, duduk) + pemilihan clip per model
- [ ] Auto-mapping bone untuk rig target non-Bip001
- [ ] Tray icon untuk Linux (butuh dependensi tray/AppIndicator)
- [ ] Pilihan "mulai tersembunyi di tray" dan posisi tray yang lebih kaya
- [ ] Screen control (synthetic input) — harus ada permission system
- [ ] Karakter 2D (sprite sheet) sebagai alternatif render mode
- [ ] Ukuran/opacity/click-through/hotkey configurable dari settings
