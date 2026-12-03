//! Milestone 3: In-kernel DolDoc Parser & Left Canvas Renderer
//! Renders DolDoc text and formatting directly onto the 832-pixel left canvas.

use crate::console::{self, Color};

pub const MAX_NODES: usize = 128;

pub const REDSEA_DD_SAMPLE: &str = r#"$WW,1$$FG,5$$TX+CX,"RedSea File System"$$FG$

The RedSea file system is a simple, 64-bit, file system which is similar to FAT32, but with absolute block addresses instead of clus, fixed-sized 64-byte directory entries and no FAT table, just an allocation bitmap.  A clus is just one 512 byte sector.  Files are stored in contiguous blocks and cannot grow in size.

$HL,1$#define CDIR_FILENAME_LEN	38 //Must include terminator zero

The following bit field shows valid 8-Bit ASCII filename characters.

U32 char_bmp_filename[8]=
{0x0000000, 0x03FF73FB, 0xEFFFFFFF, 0x2FFFFFFF, 0xFFFFFFFF, 0xFFFFFFFF, 0xFFFFFFFF, 0xFFFFFFFF};

public class CDirEntry //64-byte fixed-size
{
  U16 attr;	//See $LK,"RS_ATTR_DIR",A="MN:RS_ATTR_DIR"$.  I would like to change these.
  U8 name[CDIR_FILENAME_LEN]; //See $LK,"char_bmp_filename",A="MN:char_bmp_filename"$, $LK,"FileNameChk",A="MN:FileNameChk"$
  I64 clus; (blk) //One sector per clus.
  I64 size;	//In bytes
  CDate datetime; //See  $LK,"DateTime",A="::/Doc/TimeDate.DD"$, $LK,"Implementation of DateTime",A="FI:::/Kernel/KDate.HC"$
};
$HL,0$"#;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DocColor {
    Black = 0,
    Blue = 1,
    Green = 2,
    Cyan = 3,
    Red = 4,
    Purple = 5,
    Brown = 6,
    LightGray = 7,
    DarkGray = 8,
    LightBlue = 9,
    LightGreen = 10,
    LightCyan = 11,
    LightRed = 12,
    LightPurple = 13,
    Yellow = 14,
    White = 15,
}

impl DocColor {
    pub fn to_console_color(self) -> Color {
        match self {
            DocColor::Black => console::BLACK,
            DocColor::Blue => console::BLUE,
            DocColor::Green => console::GREEN,
            DocColor::Cyan => console::CYAN,
            DocColor::Red => console::RED,
            DocColor::Purple => console::MAGENTA,
            DocColor::Brown => console::BROWN,
            DocColor::LightGray => console::LIGHT_GRAY,
            DocColor::DarkGray => console::DARK_GRAY,
            DocColor::LightBlue => console::LIGHT_BLUE,
            DocColor::LightGreen => console::LIGHT_GREEN,
            DocColor::LightCyan => console::LIGHT_CYAN,
            DocColor::LightRed => console::LIGHT_RED,
            DocColor::LightPurple => console::LIGHT_MAGENTA,
            DocColor::Yellow => console::YELLOW,
            DocColor::White => console::WHITE,
        }
    }

    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(DocColor::Black),
            1 => Some(DocColor::Blue),
            2 => Some(DocColor::Green),
            3 => Some(DocColor::Cyan),
            4 => Some(DocColor::Red),
            5 => Some(DocColor::Purple),
            6 => Some(DocColor::Brown),
            7 => Some(DocColor::LightGray),
            8 => Some(DocColor::DarkGray),
            9 => Some(DocColor::LightBlue),
            10 => Some(DocColor::LightGreen),
            11 => Some(DocColor::LightCyan),
            12 => Some(DocColor::LightRed),
            13 => Some(DocColor::LightPurple),
            14 => Some(DocColor::Yellow),
            15 => Some(DocColor::White),
            _ => None,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DocNode<'a> {
    Text(&'a str),
    SetFg(Option<DocColor>),
    SetBg(Option<DocColor>),
    WordWrap(bool),
    Highlight(bool),
    Link { tag: &'a str, aux: &'a str },
    Tree { title: &'a str },
    Indent(i32),
    NewLine,
}

pub struct DocParser<'a> {
    input: &'a str,
}

impl<'a> DocParser<'a> {
    pub fn new(input: &'a str) -> Self {
        Self { input }
    }

    pub fn parse_all(&mut self, nodes: &mut [DocNode<'a>; MAX_NODES]) -> usize {
        let mut count = 0usize;
        let bytes = self.input.as_bytes();
        let len = bytes.len();
        let mut i = 0usize;
        let mut text_start = 0usize;

        while i < len && count < MAX_NODES {
            if bytes[i] == b'$' {
                // Escape: '$$' => literal '$'
                if i + 1 < len && bytes[i + 1] == b'$' {
                    if text_start < i {
                        let s = &self.input[text_start..i];
                        if !s.is_empty() {
                            nodes[count] = DocNode::Text(s);
                            count += 1;
                            if count >= MAX_NODES { break; }
                        }
                    }
                    nodes[count] = DocNode::Text("$");
                    count += 1;
                    i += 2;
                    text_start = i;
                    continue;
                }

                // Scan closing '$'
                let mut j = i + 1;
                while j < len && bytes[j] != b'$' {
                    j += 1;
                }

                if j < len {
                    let body = &self.input[i + 1..j];
                    if text_start < i {
                        let s = &self.input[text_start..i];
                        if !s.is_empty() {
                            nodes[count] = DocNode::Text(s);
                            count += 1;
                            if count >= MAX_NODES { break; }
                        }
                    }

                    if let Some(node) = parse_command(body) {
                        nodes[count] = node;
                        count += 1;
                    }
                    i = j + 1;
                    text_start = i;
                    continue;
                } else {
                    break;
                }
            }

            if bytes[i] == b'\n' {
                if text_start < i {
                    let s = &self.input[text_start..i];
                    if !s.is_empty() {
                        nodes[count] = DocNode::Text(s);
                        count += 1;
                        if count >= MAX_NODES { break; }
                    }
                }
                nodes[count] = DocNode::NewLine;
                count += 1;
                i += 1;
                text_start = i;
                continue;
            }

            i += 1;
        }

        if count < MAX_NODES && text_start < len {
            let s = &self.input[text_start..len];
            if !s.is_empty() {
                nodes[count] = DocNode::Text(s);
                count += 1;
            }
        }

        count
    }
}

fn parse_command<'a>(cmd: &'a str) -> Option<DocNode<'a>> {
    let bytes = cmd.as_bytes();
    if bytes.len() < 2 { return None; }
    let code = &cmd[0..2];

    match code {
        "FG" => {
            if bytes.len() == 2 {
                Some(DocNode::SetFg(None))
            } else if bytes.get(2) == Some(&b',') {
                let val_str = cmd[3..].trim();
                let c = parse_color(val_str);
                Some(DocNode::SetFg(c))
            } else {
                None
            }
        }
        "BG" => {
            if bytes.len() == 2 {
                Some(DocNode::SetBg(None))
            } else if bytes.get(2) == Some(&b',') {
                let val_str = cmd[3..].trim();
                let c = parse_color(val_str);
                Some(DocNode::SetBg(c))
            } else {
                None
            }
        }
        "WW" => {
            let b = bytes.get(3).copied().unwrap_or(b'0');
            Some(DocNode::WordWrap(b == b'1'))
        }
        "HL" => {
            let b = bytes.get(3).copied().unwrap_or(b'0');
            Some(DocNode::Highlight(b == b'1'))
        }
        "TX" => {
            if let Some(quote_start) = cmd.find('"') {
                if let Some(quote_end) = cmd[quote_start + 1..].rfind('"') {
                    let text = &cmd[quote_start + 1..quote_start + 1 + quote_end];
                    return Some(DocNode::Text(text));
                }
            }
            None
        }
        "LK" => {
            let mut tag = "";
            let mut aux = "";
            let rest = &cmd[2..];
            if let Some(first_quote) = rest.find('"') {
                if let Some(second_quote) = rest[first_quote + 1..].find('"') {
                    tag = &rest[first_quote + 1..first_quote + 1 + second_quote];
                }
            }
            if let Some(aux_pos) = rest.find("A=\"") {
                let aux_start = aux_pos + 3;
                if let Some(aux_end) = rest[aux_start..].find('"') {
                    aux = &rest[aux_start..aux_start + aux_end];
                }
            }
            Some(DocNode::Link { tag, aux })
        }
        "TR" => {
            let mut title = "";
            if let Some(q1) = cmd.find('"') {
                if let Some(q2) = cmd[q1 + 1..].find('"') {
                    title = &cmd[q1 + 1..q1 + 1 + q2];
                }
            }
            Some(DocNode::Tree { title })
        }
        "ID" => {
            let val = cmd.get(3..).and_then(parse_i32).unwrap_or(0);
            Some(DocNode::Indent(val))
        }
        _ => None,
    }
}

fn parse_color(s: &str) -> Option<DocColor> {
    if let Some(n) = parse_u8(s) {
        return DocColor::from_u8(n);
    }
    match s {
        "BLACK" => Some(DocColor::Black),
        "BLUE" => Some(DocColor::Blue),
        "GREEN" => Some(DocColor::Green),
        "CYAN" => Some(DocColor::Cyan),
        "RED" => Some(DocColor::Red),
        "PURPLE" => Some(DocColor::Purple),
        "BROWN" => Some(DocColor::Brown),
        "LTGRAY" => Some(DocColor::LightGray),
        "DKGRAY" => Some(DocColor::DarkGray),
        "LTBLUE" => Some(DocColor::LightBlue),
        "LTGREEN" => Some(DocColor::LightGreen),
        "LTCYAN" => Some(DocColor::LightCyan),
        "LTRED" => Some(DocColor::LightRed),
        "LTPURPLE" => Some(DocColor::LightPurple),
        "YELLOW" => Some(DocColor::Yellow),
        "WHITE" => Some(DocColor::White),
        _ => None,
    }
}

fn parse_u8(s: &str) -> Option<u8> {
    let mut val: u8 = 0;
    for &b in s.as_bytes() {
        if !b.is_ascii_digit() { return None; }
        val = val.checked_mul(10)?.checked_add(b - b'0')?;
    }
    Some(val)
}

fn parse_i32(s: &str) -> Option<i32> {
    let bytes = s.trim().as_bytes();
    if bytes.is_empty() { return None; }
    let (neg, digits) = if bytes[0] == b'-' {
        (true, &bytes[1..])
    } else if bytes[0] == b'+' {
        (false, &bytes[1..])
    } else {
        (false, bytes)
    };
    let mut val: i32 = 0;
    for &b in digits {
        if !b.is_ascii_digit() { return None; }
        val = val.checked_mul(10)?.checked_add((b - b'0') as i32)?;
    }
    Some(if neg { -val } else { val })
}

#[derive(Clone, Copy)]
pub struct LkHit {
    pub x: u16, pub y: u16, pub w: u16, pub h: u16,
    pub tag: [u8; 48], pub tag_len: u8,
    pub aux: [u8; 48], pub aux_len: u8,
}
const LK_CAP: usize = 16;
static mut LK_HITS: [LkHit; LK_CAP] = [LkHit { x:0,y:0,w:0,h:0, tag:[0;48], tag_len:0, aux:[0;48], aux_len:0 }; LK_CAP];
static mut LK_LEN: usize = 0;

pub fn clear_lk_hits() { unsafe { LK_LEN = 0; } }
pub fn lk_hit_count() -> usize { unsafe { LK_LEN } }

fn push_lk_hit(x: u16, y: u16, w: u16, h: u16, tag: &str, aux: &str) {
    unsafe {
        if LK_LEN >= LK_CAP { return; }
        let mut h = LkHit { x, y, w, h, tag:[0;48], tag_len:0, aux:[0;48], aux_len:0 };
        let tb = tag.as_bytes(); let n = tb.len().min(48);
        h.tag[..n].copy_from_slice(&tb[..n]); h.tag_len = n as u8;
        let ab = aux.as_bytes(); let n = ab.len().min(48);
        h.aux[..n].copy_from_slice(&ab[..n]); h.aux_len = n as u8;
        LK_HITS[LK_LEN] = h;
        LK_LEN += 1;
    }
}

pub fn lk_hit_test(px: i32, py: i32) -> Option<(&'static [u8], &'static [u8])> {
    unsafe {
        let mut i = 0usize;
        while i < LK_LEN {
            let h = &LK_HITS[i];
            let x0 = h.x as i32; let y0 = h.y as i32;
            let x1 = x0 + h.w as i32; let y1 = y0 + h.h as i32;
            if px >= x0 && px < x1 && py >= y0 && py < y1 {
                let t = core::slice::from_raw_parts(h.tag.as_ptr(), h.tag_len as usize);
                let a = core::slice::from_raw_parts(h.aux.as_ptr(), h.aux_len as usize);
                return Some((t, a));
            }
            i += 1;
        }
        None
    }
}

/// Renders parsed DolDoc nodes to the left canvas area (width = 832, height = 720).
pub fn render_doldoc(doc_str: &str) {
    let mut nodes = [DocNode::Text(""); MAX_NODES];
    let mut parser = DocParser::new(doc_str);
    let count = parser.parse_all(&mut nodes);

    // Clear left canvas
    console::clear_canvas();
    clear_lk_hits();

    // Canvas boundary parameters
    let margin_x: usize = 16;
    let margin_y: usize = 16;
    let max_x: usize = 816;
    let max_y: usize = 700;
    let line_height: usize = 20;
    let cell_w: usize = 16; // 8 * GLYPH_SCALE(2)

    let mut cursor_x = margin_x;
    let mut cursor_y = margin_y;
    let mut cur_color = console::WHITE;

    for i in 0..count {
        if cursor_y + line_height > max_y {
            break; // Screenful limit
        }

        match nodes[i] {
            DocNode::Text(s) => {
                for b in s.bytes() {
                    match b {
                        b'\t' => {
                            let tab_stop = 4 * cell_w;
                            let rel_x = cursor_x - margin_x;
                            cursor_x = margin_x + ((rel_x / tab_stop) + 1) * tab_stop;
                            if cursor_x + cell_w > max_x {
                                cursor_x = margin_x;
                                cursor_y += line_height;
                            }
                        }
                        0x20..=0x7e => {
                            if cursor_x + cell_w > max_x {
                                cursor_x = margin_x;
                                cursor_y += line_height;
                                if cursor_y + line_height > max_y { break; }
                            }
                            let ch_buf = [b];
                            if let Ok(ch_str) = core::str::from_utf8(&ch_buf) {
                                console::draw_text(cursor_x, cursor_y, ch_str, cur_color);
                            }
                            cursor_x += cell_w;
                        }
                        _ => {}
                    }
                }
            }
            DocNode::NewLine => {
                cursor_x = margin_x;
                cursor_y += line_height;
            }
            DocNode::SetFg(opt_c) => {
                cur_color = match opt_c {
                    Some(c) => c.to_console_color(),
                    None => console::WHITE,
                };
            }
            DocNode::Link { tag, aux } => {
                // Render link text passively in distinct color (LIGHT_CYAN) and record hitbox.
                let link_color = console::LIGHT_CYAN;
                let start_x = cursor_x;
                let start_y = cursor_y;
                let mut chars: u16 = 0;
                for b in tag.bytes() {
                    if cursor_x + cell_w > max_x {
                        if chars > 0 {
                            push_lk_hit(start_x as u16, start_y as u16, chars.saturating_mul(cell_w as u16), line_height as u16, tag, aux);
                        }
                        cursor_x = margin_x;
                        cursor_y += line_height;
                        chars = 0;
                        if cursor_y + line_height > max_y { break; }
                    }
                    let ch_buf = [b];
                    if let Ok(ch_str) = core::str::from_utf8(&ch_buf) {
                        console::draw_text(cursor_x, cursor_y, ch_str, link_color);
                    }
                    cursor_x += cell_w;
                    chars += 1;
                }
                if chars > 0 && cursor_y + line_height <= max_y {
                    // If we wrapped, start_x/start_y may be stale; handle simple same-line case.
                    let hx = if chars as usize * cell_w <= cursor_x - margin_x { cursor_x - (chars as usize * cell_w) } else { start_x };
                    let hy = cursor_y;
                    push_lk_hit(hx as u16, hy as u16, chars.saturating_mul(cell_w as u16), line_height as u16, tag, aux);
                }
            }
            DocNode::Highlight(on) => {
                if on {
                    cur_color = console::YELLOW;
                } else {
                    cur_color = console::WHITE;
                }
            }
            DocNode::Indent(amt) => {
                let shift = (amt * cell_w as i32) as isize;
                let new_x = (cursor_x as isize + shift).max(margin_x as isize) as usize;
                cursor_x = new_x.min(max_x);
            }
            _ => {}
        }
    }
}
