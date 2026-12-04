//! Runtime bitmap font atlas generated from Segoe UI 18 px.
//! Regenerate the atlas and these metrics when the glyph set changes.

pub const ATLAS_WIDTH: u32 = 1288;
pub const ATLAS_HEIGHT: u32 = 32;
pub const BASELINE: f32 = 23.0;

pub struct Glyph {
    pub x: u16,
    pub width: u16,
    pub advance: f32,
}

/// ASCII 32..126 followed by the heart glyph.
pub const GLYPHS: [Glyph; 96] = [
    Glyph {
        x: 0,
        width: 9,
        advance: 5.00,
    }, //
    Glyph {
        x: 9,
        width: 9,
        advance: 5.00,
    }, // !
    Glyph {
        x: 18,
        width: 11,
        advance: 7.00,
    }, // "
    Glyph {
        x: 29,
        width: 15,
        advance: 11.00,
    }, // #
    Glyph {
        x: 44,
        width: 14,
        advance: 10.00,
    }, // $
    Glyph {
        x: 58,
        width: 19,
        advance: 15.00,
    }, // %
    Glyph {
        x: 77,
        width: 19,
        advance: 14.00,
    }, // &
    Glyph {
        x: 96,
        width: 8,
        advance: 4.00,
    }, // '
    Glyph {
        x: 104,
        width: 10,
        advance: 5.00,
    }, // (
    Glyph {
        x: 114,
        width: 9,
        advance: 5.00,
    }, // )
    Glyph {
        x: 123,
        width: 12,
        advance: 8.00,
    }, // *
    Glyph {
        x: 135,
        width: 16,
        advance: 12.00,
    }, // +
    Glyph {
        x: 151,
        width: 8,
        advance: 4.00,
    }, // ,
    Glyph {
        x: 159,
        width: 11,
        advance: 7.00,
    }, // -
    Glyph {
        x: 170,
        width: 8,
        advance: 4.00,
    }, // .
    Glyph {
        x: 178,
        width: 13,
        advance: 7.00,
    }, // /
    Glyph {
        x: 191,
        width: 14,
        advance: 10.00,
    }, // 0
    Glyph {
        x: 205,
        width: 14,
        advance: 10.00,
    }, // 1
    Glyph {
        x: 219,
        width: 14,
        advance: 10.00,
    }, // 2
    Glyph {
        x: 233,
        width: 14,
        advance: 10.00,
    }, // 3
    Glyph {
        x: 247,
        width: 14,
        advance: 10.00,
    }, // 4
    Glyph {
        x: 261,
        width: 14,
        advance: 10.00,
    }, // 5
    Glyph {
        x: 275,
        width: 14,
        advance: 10.00,
    }, // 6
    Glyph {
        x: 289,
        width: 14,
        advance: 10.00,
    }, // 7
    Glyph {
        x: 303,
        width: 14,
        advance: 10.00,
    }, // 8
    Glyph {
        x: 317,
        width: 14,
        advance: 10.00,
    }, // 9
    Glyph {
        x: 331,
        width: 8,
        advance: 4.00,
    }, // :
    Glyph {
        x: 339,
        width: 8,
        advance: 4.00,
    }, // ;
    Glyph {
        x: 347,
        width: 16,
        advance: 12.00,
    }, // <
    Glyph {
        x: 363,
        width: 16,
        advance: 12.00,
    }, // =
    Glyph {
        x: 379,
        width: 16,
        advance: 12.00,
    }, // >
    Glyph {
        x: 395,
        width: 12,
        advance: 8.00,
    }, // ?
    Glyph {
        x: 407,
        width: 21,
        advance: 17.00,
    }, // @
    Glyph {
        x: 428,
        width: 16,
        advance: 12.00,
    }, // A
    Glyph {
        x: 444,
        width: 14,
        advance: 10.00,
    }, // B
    Glyph {
        x: 458,
        width: 15,
        advance: 11.00,
    }, // C
    Glyph {
        x: 473,
        width: 17,
        advance: 13.00,
    }, // D
    Glyph {
        x: 490,
        width: 13,
        advance: 9.00,
    }, // E
    Glyph {
        x: 503,
        width: 13,
        advance: 9.00,
    }, // F
    Glyph {
        x: 516,
        width: 16,
        advance: 12.00,
    }, // G
    Glyph {
        x: 532,
        width: 17,
        advance: 13.00,
    }, // H
    Glyph {
        x: 549,
        width: 9,
        advance: 5.00,
    }, // I
    Glyph {
        x: 558,
        width: 10,
        advance: 6.00,
    }, // J
    Glyph {
        x: 568,
        width: 15,
        advance: 10.00,
    }, // K
    Glyph {
        x: 583,
        width: 13,
        advance: 8.00,
    }, // L
    Glyph {
        x: 596,
        width: 20,
        advance: 16.00,
    }, // M
    Glyph {
        x: 616,
        width: 17,
        advance: 13.00,
    }, // N
    Glyph {
        x: 633,
        width: 18,
        advance: 14.00,
    }, // O
    Glyph {
        x: 651,
        width: 14,
        advance: 10.00,
    }, // P
    Glyph {
        x: 665,
        width: 18,
        advance: 14.00,
    }, // Q
    Glyph {
        x: 683,
        width: 15,
        advance: 11.00,
    }, // R
    Glyph {
        x: 698,
        width: 14,
        advance: 10.00,
    }, // S
    Glyph {
        x: 712,
        width: 14,
        advance: 9.00,
    }, // T
    Glyph {
        x: 726,
        width: 16,
        advance: 12.00,
    }, // U
    Glyph {
        x: 742,
        width: 16,
        advance: 11.00,
    }, // V
    Glyph {
        x: 758,
        width: 21,
        advance: 17.00,
    }, // W
    Glyph {
        x: 779,
        width: 15,
        advance: 11.00,
    }, // X
    Glyph {
        x: 794,
        width: 14,
        advance: 10.00,
    }, // Y
    Glyph {
        x: 808,
        width: 14,
        advance: 10.00,
    }, // Z
    Glyph {
        x: 822,
        width: 9,
        advance: 5.00,
    }, // [
    Glyph {
        x: 831,
        width: 13,
        advance: 7.00,
    }, // \
    Glyph {
        x: 844,
        width: 9,
        advance: 5.00,
    }, // ]
    Glyph {
        x: 853,
        width: 16,
        advance: 12.00,
    }, // ^
    Glyph {
        x: 869,
        width: 12,
        advance: 7.00,
    }, // _
    Glyph {
        x: 881,
        width: 9,
        advance: 5.00,
    }, // `
    Glyph {
        x: 890,
        width: 13,
        advance: 9.00,
    }, // a
    Glyph {
        x: 903,
        width: 15,
        advance: 11.00,
    }, // b
    Glyph {
        x: 918,
        width: 12,
        advance: 8.00,
    }, // c
    Glyph {
        x: 930,
        width: 15,
        advance: 11.00,
    }, // d
    Glyph {
        x: 945,
        width: 13,
        advance: 9.00,
    }, // e
    Glyph {
        x: 958,
        width: 10,
        advance: 6.00,
    }, // f
    Glyph {
        x: 968,
        width: 15,
        advance: 11.00,
    }, // g
    Glyph {
        x: 983,
        width: 14,
        advance: 10.00,
    }, // h
    Glyph {
        x: 997,
        width: 8,
        advance: 4.00,
    }, // i
    Glyph {
        x: 1005,
        width: 10,
        advance: 4.00,
    }, // j
    Glyph {
        x: 1015,
        width: 13,
        advance: 9.00,
    }, // k
    Glyph {
        x: 1028,
        width: 8,
        advance: 4.00,
    }, // l
    Glyph {
        x: 1036,
        width: 20,
        advance: 16.00,
    }, // m
    Glyph {
        x: 1056,
        width: 14,
        advance: 10.00,
    }, // n
    Glyph {
        x: 1070,
        width: 15,
        advance: 11.00,
    }, // o
    Glyph {
        x: 1085,
        width: 15,
        advance: 11.00,
    }, // p
    Glyph {
        x: 1100,
        width: 15,
        advance: 11.00,
    }, // q
    Glyph {
        x: 1115,
        width: 11,
        advance: 6.00,
    }, // r
    Glyph {
        x: 1126,
        width: 12,
        advance: 8.00,
    }, // s
    Glyph {
        x: 1138,
        width: 10,
        advance: 6.00,
    }, // t
    Glyph {
        x: 1148,
        width: 14,
        advance: 10.00,
    }, // u
    Glyph {
        x: 1162,
        width: 13,
        advance: 9.00,
    }, // v
    Glyph {
        x: 1175,
        width: 17,
        advance: 13.00,
    }, // w
    Glyph {
        x: 1192,
        width: 13,
        advance: 8.00,
    }, // x
    Glyph {
        x: 1205,
        width: 13,
        advance: 9.00,
    }, // y
    Glyph {
        x: 1218,
        width: 12,
        advance: 8.00,
    }, // z
    Glyph {
        x: 1230,
        width: 9,
        advance: 5.00,
    }, // {
    Glyph {
        x: 1239,
        width: 8,
        advance: 4.00,
    }, // |
    Glyph {
        x: 1247,
        width: 9,
        advance: 5.00,
    }, // }
    Glyph {
        x: 1256,
        width: 16,
        advance: 12.00,
    }, // ~
    Glyph {
        x: 1272,
        width: 16,
        advance: 12.00,
    }, // ♥
];

pub fn glyph(c: char) -> &'static Glyph {
    match c {
        '♥' => &GLYPHS[95],
        ' '..='~' => &GLYPHS[(c as usize) - 32],
        _ => &GLYPHS[('?' as usize) - 32],
    }
}
