//! Immediate-mode overlay UI: speech bubble, context menu, settings panel, and
//! chat bar. Geometry is built in overlay pixels and converted to NDC, so the
//! same layout works for any window size and the 2x supersampled scene target.

use bytemuck::{Pod, Zeroable};
use glam::Vec2;

use crate::i18n::Language;

use super::font;

const TEXT: [f32; 4] = [0.94, 0.96, 0.99, 1.0];
const MUTED: [f32; 4] = [0.62, 0.70, 0.79, 1.0];
const ACCENT: [f32; 4] = [0.40, 0.76, 0.98, 1.0];
const ACCENT_DARK: [f32; 4] = [0.10, 0.38, 0.55, 1.0];
const PANEL: [f32; 4] = [0.045, 0.062, 0.092, 0.94];
const PANEL_HOVER: [f32; 4] = [0.10, 0.17, 0.24, 0.96];
const BORDER: [f32; 4] = [0.27, 0.44, 0.58, 0.62];
const SHADOW: [f32; 4] = [0.0, 0.0, 0.0, 0.32];
const ONLINE: [f32; 4] = [0.42, 0.86, 0.55, 1.0];

const MENU_WIDTH: f32 = 186.0;
const MENU_ITEM_HEIGHT: f32 = 42.0;
const MENU_PAD: f32 = 6.0;
const SETTINGS_WIDTH: f32 = 392.0;
const SETTINGS_HEADER: f32 = 64.0;
const SETTINGS_ROW: f32 = 44.0;
const SETTINGS_FOOTER: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuItem {
    Chat,
    Settings,
    Quit,
}

pub const MENU_ITEMS: [MenuItem; 3] = [MenuItem::Chat, MenuItem::Settings, MenuItem::Quit];

impl MenuItem {
    pub fn label(self, language: Language) -> &'static str {
        match self {
            Self::Chat => language.pick("Ngobrol", "Chat"),
            Self::Settings => language.pick("Pengaturan", "Settings"),
            Self::Quit => language.pick("Keluar", "Quit"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsItem {
    Language,
    Autonomy,
    Perch,
    Vision,
    Autostart,
    Close,
}

pub const SETTINGS_ITEMS: [SettingsItem; 6] = [
    SettingsItem::Language,
    SettingsItem::Autonomy,
    SettingsItem::Perch,
    SettingsItem::Vision,
    SettingsItem::Autostart,
    SettingsItem::Close,
];

pub struct SpeechState {
    pub text: String,
    pub alpha: f32,
}

pub struct MenuState {
    pub anchor: Vec2,
    pub hover: Option<MenuItem>,
}

pub struct SettingsState {
    pub hover: Option<SettingsItem>,
}

pub struct ChatState {
    pub text: String,
    pub caret: bool,
}

#[derive(Default)]
pub struct UiState {
    pub language: Language,
    pub speech: Option<SpeechState>,
    pub menu: Option<MenuState>,
    pub settings: Option<SettingsState>,
    pub chat: Option<ChatState>,
    pub autonomy: bool,
    pub perch: bool,
    pub vision: bool,
    pub vision_available: bool,
    pub autostart: bool,
    pub llm_online: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct ColorVertex {
    pub pos: [f32; 3],
    pub color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct TextVertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

#[derive(Default)]
pub struct Mesh {
    pub color: Vec<ColorVertex>,
    pub text: Vec<TextVertex>,
}

impl Mesh {
    fn with_capacity() -> Self {
        Self {
            color: Vec::with_capacity(1024),
            text: Vec::with_capacity(2048),
        }
    }
}

pub fn text_width(text: &str, scale: f32) -> f32 {
    text.chars().map(|c| font::glyph(c).advance * scale).sum()
}

pub fn menu_rect(anchor: Vec2, width: u32, height: u32) -> Rect {
    let panel_h = MENU_ITEMS.len() as f32 * MENU_ITEM_HEIGHT + MENU_PAD * 2.0;
    let x = anchor
        .x
        .clamp(8.0, (width as f32 - MENU_WIDTH - 8.0).max(8.0));
    let y = anchor
        .y
        .clamp(8.0, (height as f32 - panel_h - 8.0).max(8.0));
    Rect {
        x,
        y,
        w: MENU_WIDTH,
        h: panel_h,
    }
}

pub fn menu_item_at(x: f32, y: f32, anchor: Vec2, width: u32, height: u32) -> Option<MenuItem> {
    let rect = menu_rect(anchor, width, height);
    if !rect.contains(x, y) {
        return None;
    }
    let local = y - rect.y - MENU_PAD;
    if !(0.0..(MENU_ITEMS.len() as f32 * MENU_ITEM_HEIGHT)).contains(&local) {
        return None;
    }
    let index = (local / MENU_ITEM_HEIGHT) as usize;
    Some(MENU_ITEMS[index.min(MENU_ITEMS.len() - 1)])
}

pub fn settings_rect(width: u32, height: u32) -> Rect {
    let panel_h = SETTINGS_HEADER + SETTINGS_ITEMS.len() as f32 * SETTINGS_ROW + SETTINGS_FOOTER;
    Rect {
        x: (width as f32 - SETTINGS_WIDTH) * 0.5,
        y: (height as f32 - panel_h) * 0.5,
        w: SETTINGS_WIDTH,
        h: panel_h,
    }
}

pub fn settings_item_at(x: f32, y: f32, width: u32, height: u32) -> Option<SettingsItem> {
    let rect = settings_rect(width, height);
    if !rect.contains(x, y) {
        return None;
    }
    let local = y - rect.y - SETTINGS_HEADER;
    if !(0.0..(SETTINGS_ITEMS.len() as f32 * SETTINGS_ROW)).contains(&local) {
        return None;
    }
    let index = (local / SETTINGS_ROW) as usize;
    Some(SETTINGS_ITEMS[index.min(SETTINGS_ITEMS.len() - 1)])
}

pub fn chat_rect(width: u32, height: u32) -> Rect {
    let w = (width as f32 - 32.0).min(460.0);
    Rect {
        x: (width as f32 - w) * 0.5,
        y: height as f32 - 70.0,
        w,
        h: 46.0,
    }
}

pub fn build(state: &UiState, width: u32, height: u32) -> Mesh {
    let mut mesh = Mesh::with_capacity();
    if let Some(speech) = &state.speech {
        draw_speech(&mut mesh, speech, width, height);
    }
    if let Some(menu) = &state.menu {
        draw_menu(&mut mesh, menu, state.language, width, height);
    }
    if let Some(settings) = &state.settings {
        draw_settings(&mut mesh, settings, state, width, height);
    }
    if let Some(chat) = &state.chat {
        draw_chat(&mut mesh, chat, state.language, width, height);
    }
    mesh
}

fn ndc(x: f32, y: f32, width: f32, height: f32) -> [f32; 3] {
    [x / width * 2.0 - 1.0, 1.0 - y / height * 2.0, 0.0]
}

fn fade(color: [f32; 4], alpha: f32) -> [f32; 4] {
    [color[0], color[1], color[2], color[3] * alpha]
}

fn push_tri(mesh: &mut Mesh, p: [[f32; 3]; 3], color: [f32; 4]) {
    for pos in p {
        mesh.color.push(ColorVertex { pos, color });
    }
}

fn push_rect(
    mesh: &mut Mesh,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    color: [f32; 4],
    width: f32,
    height: f32,
) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let p = [
        ndc(x, y, width, height),
        ndc(x + w, y, width, height),
        ndc(x, y + h, width, height),
        ndc(x, y + h, width, height),
        ndc(x + w, y, width, height),
        ndc(x + w, y + h, width, height),
    ];
    for pos in p {
        mesh.color.push(ColorVertex { pos, color });
    }
}

fn push_round_rect(
    mesh: &mut Mesh,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    color: [f32; 4],
    width: f32,
    height: f32,
) {
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    if r <= 0.5 {
        push_rect(mesh, x, y, w, h, color, width, height);
        return;
    }
    // Cross: the straight edges between the four corner fans.
    push_rect(mesh, x + r, y, w - 2.0 * r, h, color, width, height);
    push_rect(mesh, x, y + r, r, h - 2.0 * r, color, width, height);
    push_rect(mesh, x + w - r, y + r, r, h - 2.0 * r, color, width, height);

    let corner = |mesh: &mut Mesh, cx: f32, cy: f32, start: f32, end: f32| {
        const SEGMENTS: usize = 7;
        let mut prev = start;
        for i in 1..=SEGMENTS {
            let next = start + (end - start) * (i as f32 / SEGMENTS as f32);
            let p0 = ndc(cx + prev.cos() * r, cy + prev.sin() * r, width, height);
            let p1 = ndc(cx + next.cos() * r, cy + next.sin() * r, width, height);
            let center = ndc(cx, cy, width, height);
            push_tri(mesh, [center, p0, p1], color);
            prev = next;
        }
    };
    use std::f32::consts::PI;
    corner(mesh, x + r, y + r, PI, PI * 1.5);
    corner(mesh, x + w - r, y + r, PI * 1.5, PI * 2.0);
    corner(mesh, x + w - r, y + h - r, 0.0, PI * 0.5);
    corner(mesh, x + r, y + h - r, PI * 0.5, PI);
}

fn push_circle(
    mesh: &mut Mesh,
    cx: f32,
    cy: f32,
    radius: f32,
    color: [f32; 4],
    width: f32,
    height: f32,
) {
    const SEGMENTS: usize = 18;
    let center = ndc(cx, cy, width, height);
    for i in 0..SEGMENTS {
        let a0 = i as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
        let a1 = (i + 1) as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
        let p0 = ndc(
            cx + a0.cos() * radius,
            cy + a0.sin() * radius,
            width,
            height,
        );
        let p1 = ndc(
            cx + a1.cos() * radius,
            cy + a1.sin() * radius,
            width,
            height,
        );
        push_tri(mesh, [center, p0, p1], color);
    }
}

#[allow(clippy::too_many_arguments)]
fn push_text(
    mesh: &mut Mesh,
    text: &str,
    x: f32,
    baseline: f32,
    scale: f32,
    color: [f32; 4],
    width: f32,
    height: f32,
) -> f32 {
    let mut pen = x;
    let atlas_w = font::ATLAS_WIDTH as f32;
    let top = baseline - font::BASELINE * scale;
    let glyph_h = font::ATLAS_HEIGHT as f32 * scale;
    for c in text.chars() {
        let glyph = font::glyph(c);
        if c != ' ' {
            let left = pen - 2.0 * scale;
            let right = left + glyph.width as f32 * scale;
            let u0 = glyph.x as f32 / atlas_w;
            let u1 = (glyph.x + glyph.width) as f32 / atlas_w;
            let p = [
                (left, top, u0, 0.0),
                (right, top, u1, 0.0),
                (left, top + glyph_h, u0, 1.0),
                (left, top + glyph_h, u0, 1.0),
                (right, top, u1, 0.0),
                (right, top + glyph_h, u1, 1.0),
            ];
            for (px, py, u, v) in p {
                mesh.text.push(TextVertex {
                    pos: ndc(px, py, width, height),
                    uv: [u, v],
                    color,
                });
            }
        }
        pen += glyph.advance * scale;
    }
    pen
}

pub fn wrap_text(text: &str, max_width: f32, scale: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        let mut line_width = 0.0;
        for word in paragraph.split_whitespace() {
            let word_width = text_width(word, scale);
            let space = if line.is_empty() {
                0.0
            } else {
                text_width(" ", scale)
            };
            if !line.is_empty() && line_width + space + word_width > max_width {
                lines.push(std::mem::take(&mut line));
                line_width = 0.0;
            }
            if !line.is_empty() {
                line.push(' ');
                line_width += text_width(" ", scale);
            }
            if word_width > max_width {
                for c in word.chars() {
                    let cw = font::glyph(c).advance * scale;
                    if line_width + cw > max_width && !line.is_empty() {
                        lines.push(std::mem::take(&mut line));
                        line_width = 0.0;
                    }
                    line.push(c);
                    line_width += cw;
                }
            } else {
                line.push_str(word);
                line_width += word_width;
            }
        }
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn draw_speech(mesh: &mut Mesh, speech: &SpeechState, width: u32, height: u32) {
    let (w, h) = (width as f32, height as f32);
    let alpha = speech.alpha.clamp(0.0, 1.0);
    if alpha <= 0.01 || speech.text.trim().is_empty() {
        return;
    }
    let scale = 1.0;
    let lines = wrap_text(&speech.text, 312.0, scale);
    let line_height = 22.0;
    let pad_x = 16.0;
    let pad_y = 13.0;
    let text_w = lines
        .iter()
        .map(|line| text_width(line, scale))
        .fold(0.0f32, f32::max);
    let bubble_w = (text_w + pad_x * 2.0).clamp(132.0, 344.0);
    let bubble_h = lines.len() as f32 * line_height + pad_y * 2.0;
    let x = (w - bubble_w) * 0.5;
    let bottom = 98.0;
    let y = (bottom - bubble_h).max(8.0);
    let actual_bottom = y + bubble_h;

    let panel = fade(PANEL, alpha * 0.96);
    let border = fade(BORDER, alpha);
    // Tail first so the panel covers its top edge.
    let tail = [
        ndc(x + bubble_w * 0.5 - 9.0, actual_bottom - 1.0, w, h),
        ndc(x + bubble_w * 0.5 + 9.0, actual_bottom - 1.0, w, h),
        ndc(x + bubble_w * 0.5, actual_bottom + 10.0, w, h),
    ];
    push_tri(mesh, tail, panel);

    push_round_rect(
        mesh,
        x - 1.0,
        y - 1.0,
        bubble_w + 2.0,
        bubble_h + 2.0,
        15.0,
        border,
        w,
        h,
    );
    push_round_rect(mesh, x, y, bubble_w, bubble_h, 14.0, panel, w, h);
    push_round_rect(
        mesh,
        x + 1.0,
        y + 9.0,
        3.0,
        bubble_h - 18.0,
        1.5,
        fade(ACCENT, alpha),
        w,
        h,
    );

    let mut baseline = y + pad_y + 16.0;
    for line in &lines {
        push_text(
            mesh,
            line,
            x + pad_x,
            baseline,
            scale,
            fade(TEXT, alpha),
            w,
            h,
        );
        baseline += line_height;
    }
}

fn draw_menu(mesh: &mut Mesh, menu: &MenuState, language: Language, width: u32, height: u32) {
    let (w, h) = (width as f32, height as f32);
    let rect = menu_rect(menu.anchor, width, height);
    push_round_rect(
        mesh,
        rect.x + 3.0,
        rect.y + 4.0,
        rect.w,
        rect.h,
        12.0,
        SHADOW,
        w,
        h,
    );
    push_round_rect(
        mesh,
        rect.x - 1.0,
        rect.y - 1.0,
        rect.w + 2.0,
        rect.h + 2.0,
        13.0,
        BORDER,
        w,
        h,
    );
    push_round_rect(mesh, rect.x, rect.y, rect.w, rect.h, 12.0, PANEL, w, h);

    for (index, item) in MENU_ITEMS.iter().enumerate() {
        let row_y = rect.y + MENU_PAD + index as f32 * MENU_ITEM_HEIGHT;
        let row = Rect {
            x: rect.x + MENU_PAD,
            y: row_y,
            w: rect.w - MENU_PAD * 2.0,
            h: MENU_ITEM_HEIGHT - 2.0,
        };
        if menu.hover == Some(*item) {
            push_round_rect(mesh, row.x, row.y, row.w, row.h, 8.0, ACCENT_DARK, w, h);
        }
        let color = if menu.hover == Some(*item) {
            TEXT
        } else {
            fade(TEXT, 0.92)
        };
        push_text(
            mesh,
            item.label(language),
            row.x + 14.0,
            row.y + row.h * 0.5 + 6.0,
            1.0,
            color,
            w,
            h,
        );
    }
}

fn draw_toggle(mesh: &mut Mesh, x: f32, y: f32, on: bool, width: f32, height: f32) {
    let w = 44.0;
    let h = 24.0;
    let bg = if on { ACCENT_DARK } else { fade(MUTED, 0.25) };
    push_round_rect(mesh, x, y, w, h, h * 0.5, bg, width, height);
    let knob_x = if on { x + w - h * 0.5 } else { x + h * 0.5 };
    push_circle(
        mesh,
        knob_x,
        y + h * 0.5,
        h * 0.5 - 3.0,
        if on { ACCENT } else { fade(MUTED, 0.85) },
        width,
        height,
    );
}

fn draw_settings(
    mesh: &mut Mesh,
    settings: &SettingsState,
    state: &UiState,
    width: u32,
    height: u32,
) {
    let (w, h) = (width as f32, height as f32);
    let rect = settings_rect(width, height);
    push_round_rect(
        mesh,
        rect.x + 4.0,
        rect.y + 5.0,
        rect.w,
        rect.h,
        16.0,
        SHADOW,
        w,
        h,
    );
    push_round_rect(
        mesh,
        rect.x - 1.0,
        rect.y - 1.0,
        rect.w + 2.0,
        rect.h + 2.0,
        17.0,
        BORDER,
        w,
        h,
    );
    push_round_rect(mesh, rect.x, rect.y, rect.w, rect.h, 16.0, PANEL, w, h);

    let title = state.language.pick("Pengaturan", "Settings");
    push_text(mesh, title, rect.x + 22.0, rect.y + 38.0, 1.22, TEXT, w, h);
    let status = if state.llm_online {
        state.language.pick("AI online", "AI online")
    } else {
        state.language.pick("AI offline", "AI offline")
    };
    let status_color = if state.llm_online { ONLINE } else { MUTED };
    let status_w = text_width(status, 0.78);
    push_text(
        mesh,
        status,
        rect.x + rect.w - 22.0 - status_w,
        rect.y + 35.0,
        0.78,
        status_color,
        w,
        h,
    );

    for (index, item) in SETTINGS_ITEMS.iter().enumerate() {
        let row_y = rect.y + SETTINGS_HEADER + index as f32 * SETTINGS_ROW;
        let row = Rect {
            x: rect.x + 8.0,
            y: row_y,
            w: rect.w - 16.0,
            h: SETTINGS_ROW - 2.0,
        };
        if settings.hover == Some(*item) && *item != SettingsItem::Close {
            push_round_rect(mesh, row.x, row.y, row.w, row.h, 8.0, PANEL_HOVER, w, h);
        }
        if *item == SettingsItem::Close {
            let label = state.language.pick("Tutup", "Close");
            let label_w = text_width(label, 1.0);
            let color = if settings.hover == Some(*item) {
                ACCENT
            } else {
                MUTED
            };
            push_text(
                mesh,
                label,
                rect.x + (rect.w - label_w) * 0.5,
                row.y + row.h * 0.5 + 6.0,
                1.0,
                color,
                w,
                h,
            );
            continue;
        }
        let (label, value, on) = match item {
            SettingsItem::Language => (
                state.language.pick("Bahasa", "Language"),
                state.language.name().to_owned(),
                false,
            ),
            SettingsItem::Autonomy => (
                state.language.pick("Jalan otomatis", "Autonomy"),
                if state.autonomy {
                    state.language.pick("Aktif", "On").to_owned()
                } else {
                    state.language.pick("Mati", "Off").to_owned()
                },
                state.autonomy,
            ),
            SettingsItem::Perch => (
                state.language.pick("Nempel jendela", "Window perch"),
                if state.perch {
                    state.language.pick("Aktif", "On").to_owned()
                } else {
                    state.language.pick("Mati", "Off").to_owned()
                },
                state.perch,
            ),
            SettingsItem::Vision => (
                state.language.pick("Lihat layar", "Screen vision"),
                if state.vision && state.vision_available {
                    state.language.pick("Aktif", "On").to_owned()
                } else {
                    state.language.pick("Mati", "Off").to_owned()
                },
                state.vision && state.vision_available,
            ),
            SettingsItem::Autostart => (
                state.language.pick("Mulai otomatis", "Start at login"),
                if state.autostart {
                    state.language.pick("Aktif", "On").to_owned()
                } else {
                    state.language.pick("Mati", "Off").to_owned()
                },
                state.autostart,
            ),
            SettingsItem::Close => unreachable!(),
        };
        let label_color = if matches!(item, SettingsItem::Vision) && !state.vision_available {
            MUTED
        } else {
            TEXT
        };
        push_text(
            mesh,
            label,
            rect.x + 22.0,
            row.y + row.h * 0.5 + 6.0,
            1.0,
            label_color,
            w,
            h,
        );
        if matches!(item, SettingsItem::Language) {
            let value_w = text_width(&value, 0.9);
            push_text(
                mesh,
                &value,
                rect.x + rect.w - 22.0 - value_w,
                row.y + row.h * 0.5 + 5.0,
                0.9,
                ACCENT,
                w,
                h,
            );
        } else {
            draw_toggle(
                mesh,
                rect.x + rect.w - 22.0 - 44.0,
                row.y + row.h * 0.5 - 12.0,
                on,
                w,
                h,
            );
        }
    }
}

/// Keep the end of a long chat line visible, like a single-line text field
/// scrolling horizontally. Returns a suffix that fits in `max_width`.
fn visible_tail(text: &str, max_width: f32, scale: f32) -> &str {
    let mut width = 0.0;
    let mut start = text.len();
    for (index, c) in text.char_indices().rev() {
        let advance = font::glyph(c).advance * scale;
        if width + advance > max_width {
            break;
        }
        width += advance;
        start = index;
    }
    &text[start..]
}

fn draw_chat(mesh: &mut Mesh, chat: &ChatState, language: Language, width: u32, height: u32) {
    let (w, h) = (width as f32, height as f32);
    let rect = chat_rect(width, height);
    push_round_rect(
        mesh,
        rect.x + 2.0,
        rect.y + 3.0,
        rect.w,
        rect.h,
        12.0,
        SHADOW,
        w,
        h,
    );
    push_round_rect(
        mesh,
        rect.x - 1.0,
        rect.y - 1.0,
        rect.w + 2.0,
        rect.h + 2.0,
        13.0,
        BORDER,
        w,
        h,
    );
    push_round_rect(mesh, rect.x, rect.y, rect.w, rect.h, 12.0, PANEL, w, h);

    let hint = language.pick("Enter: kirim   Esc: tutup", "Enter: send   Esc: close");
    push_text(
        mesh,
        hint,
        rect.x + 4.0,
        rect.y - 8.0,
        0.72,
        fade(MUTED, 0.9),
        w,
        h,
    );

    let baseline = rect.y + rect.h * 0.5 + 6.0;
    let text_x = rect.x + 16.0;
    if chat.text.is_empty() {
        let placeholder = language.pick("Ketik pesan...", "Type a message...");
        push_text(
            mesh,
            placeholder,
            text_x,
            baseline,
            1.0,
            fade(MUTED, 0.85),
            w,
            h,
        );
        if chat.caret {
            push_rect(
                mesh,
                text_x,
                rect.y + 12.0,
                2.0,
                rect.h - 24.0,
                ACCENT,
                w,
                h,
            );
        }
    } else {
        let visible = visible_tail(&chat.text, rect.w - 36.0, 1.0);
        let end = push_text(mesh, visible, text_x, baseline, 1.0, TEXT, w, h);
        if chat.caret {
            push_rect(
                mesh,
                end + 1.0,
                rect.y + 12.0,
                2.0,
                rect.h - 24.0,
                ACCENT,
                w,
                h,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_long_text() {
        let lines = wrap_text("halo sayang apa kabar hari ini", 80.0, 1.0);
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|line| text_width(line, 1.0) <= 80.0));
    }

    #[test]
    fn menu_hit_test_matches_layout() {
        let anchor = Vec2::new(20.0, 30.0);
        let rect = menu_rect(anchor, 640, 640);
        let item = menu_item_at(rect.x + 20.0, rect.y + MENU_PAD + 10.0, anchor, 640, 640);
        assert_eq!(item, Some(MenuItem::Chat));
    }

    #[test]
    fn settings_hit_test_reaches_vision_autostart_and_close() {
        let rect = settings_rect(640, 640);
        let vision_y = rect.y + SETTINGS_HEADER + 3.0 * SETTINGS_ROW + 10.0;
        assert_eq!(
            settings_item_at(rect.x + 20.0, vision_y, 640, 640),
            Some(SettingsItem::Vision)
        );
        let autostart_y = rect.y + SETTINGS_HEADER + 4.0 * SETTINGS_ROW + 10.0;
        assert_eq!(
            settings_item_at(rect.x + 20.0, autostart_y, 640, 640),
            Some(SettingsItem::Autostart)
        );
        let close_y = rect.y + SETTINGS_HEADER + 5.0 * SETTINGS_ROW + 10.0;
        assert_eq!(
            settings_item_at(rect.x + 20.0, close_y, 640, 640),
            Some(SettingsItem::Close)
        );
    }

    #[test]
    fn chat_bar_stays_inside_small_windows() {
        let rect = chat_rect(320, 240);
        assert!(rect.x >= 0.0);
        assert!(rect.x + rect.w <= 320.0);
        assert!(rect.y + rect.h <= 240.0);
    }

    #[test]
    fn long_chat_text_keeps_the_end_visible() {
        let text = "Hari ini aku capek banget tapi masih banyak kerjaan";
        let visible = visible_tail(text, 120.0, 1.0);
        assert!(visible.len() < text.len());
        assert!(text.ends_with(visible));
        assert!(text_width(visible, 1.0) <= 120.0);
    }
}
