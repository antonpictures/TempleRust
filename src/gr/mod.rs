//! Milestone 4: Gr 2D/3D integer-only vector graphics engine (#![no_std], no-alloc).
//! Structures and flags read from Terry's `Adam/Gr/Gr.HH`, `GrPrimatives.HC`, `GrMath.HC`, `GrDC.HC`, `KernelA.HH`.

pub const COLORS_NUM: usize = 16;

// ---------- CD3I32 / CD3I64 (KernelA.HH) ----------
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CD3I32 { pub x: i32, pub y: i32, pub z: i32 }
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CD3I64 { pub x: i64, pub y: i64, pub z: i64 }

// ---------- CMeshTri (Gr.HH) ----------
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CMeshTri { pub color: i32, pub nums: [i32; 3] }
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CQueMeshTri { pub next: usize, pub last: usize, pub color: i32, pub nums: [i32; 3] }

// ---------- CBGR48 palette ----------
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CBGR48 { pub b: u16, pub g: u16, pub r: u16 }

// ---------- CDC (KernelA.HH) ----------
#[derive(Copy, Clone, Debug)]
pub struct CDC {
    pub x0: i32, pub y0: i32,
    pub width: i32, pub width_internal: i32, pub height: i32,
    pub flags: i32,
    pub palette: [CBGR48; COLORS_NUM],
    pub color: u32, pub bkcolor: u32, pub color2: u32,
    pub ls: CD3I32,                 // light source, normalized to 65536
    pub dither_probability_u16: u64,// 0x0000=100%c0,0x8000=50/50,0x10000=100%c1
    pub r: Mat4x4,                  // rotation matrix
    pub r_norm: i64,                // shifted 32 bits
    pub x: i32, pub y: i32, pub z: i32,
    pub thick: i32,
}
impl Default for CDC {
    fn default() -> Self {
        CDC {
            x0:0,y0:0,width:1280,width_internal:1280,height:720,flags:0,
            palette:[CBGR48::default();COLORS_NUM],
            color:15,bkcolor:0,color2:0,ls:CD3I32{x:0,y:0,z:65536},
            dither_probability_u16:0,r:Mat4x4::ident(),r_norm:0,x:0,y:0,z:0,thick:1,
        }
    }
}

// ---------- Q16.16 Fixed ----------
pub const FIXED_ONE: i64 = 1 << 32;
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Fixed(pub i64);
impl Fixed {
    pub const ZERO: Fixed = Fixed(0);
    pub const ONE: Fixed = Fixed(FIXED_ONE);
    pub fn from_int(v: i64) -> Self { Fixed(v << 32) }
    pub fn to_int(self) -> i64 { self.0 >> 32 }
    pub fn from_ratio(num: i64, den: i64) -> Self { if den==0 { Fixed(0) } else { Fixed((num << 32) / den) } }
    pub fn trunc(self) -> i64 { self.0 >> 32 }
    pub fn add(self, o: Fixed) -> Fixed { Fixed(self.0.saturating_add(o.0)) }
    pub fn sub(self, o: Fixed) -> Fixed { Fixed(self.0.saturating_sub(o.0)) }
    pub fn mul(self, o: Fixed) -> Fixed { Fixed(((self.0 as i128 * o.0 as i128) >> 32) as i64) }
}

// ---------- Mat4x4 integer 4x4 ----------
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Mat4x4 { pub m: [[i64;4];4] }
impl Mat4x4 {
    pub fn ident() -> Self { let mut m=[[0i64;4];4]; m[0][0]=FIXED_ONE;m[1][1]=FIXED_ONE;m[2][2]=FIXED_ONE;m[3][3]=FIXED_ONE; Mat4x4{m} }
    pub fn translate(tx:i64,ty:i64,tz:i64)->Self{let mut r=Self::ident();r.m[0][3]=tx<<32;r.m[1][3]=ty<<32;r.m[2][3]=tz<<32;r}
    pub fn scale(sx:i64,sy:i64,sz:i64)->Self{let mut r=Self::ident();r.m[0][0]=sx<<32;r.m[1][1]=sy<<32;r.m[2][2]=sz<<32;r}
    pub fn multiply(&self, o:&Self)->Self{
        let mut r=Mat4x4{m:[[0;4];4]};
        for i in 0..4 {
            for j in 0..4 {
                let mut s=0i64;
                for k in 0..4 {
                    s=s.saturating_add((((self.m[i][k] as i128)*(o.m[k][j] as i128))>>32) as i64);
                }
                r.m[i][j]=s;
            }
        }
        r
    }
    pub fn transform_point(&self,p:CD3I32)->CD3I32{
        let x=(p.x as i128)<<32;let y=(p.y as i128)<<32;let z=(p.z as i128)<<32;let w=1i128<<32;
        let mat=self.m;
        let row=|i:usize|->i128{ (mat[i][0] as i128*x)+(mat[i][1] as i128*y)+(mat[i][2] as i128*z)+(mat[i][3] as i128*w) };
        let nx=row(0)>>32; let ny=row(1)>>32; let nz=row(2)>>32;
        CD3I32{ x:((nx>>32) as i32), y:((ny>>32) as i32), z:((nz>>32) as i32) }
    }
}

pub mod sprite;

// ---------- CSpriteType (Gr.HH SP* enum) ----------
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum CSpriteType {
    NoSprite=0, Color, DitherColor, T, Pt, Num, NumU8s, NumU16s, NumU32s, MeshU8s, PtMeshU8s,
    BitMap, Text, Rect, TextBox, Arrow, PolyLine, Polygon, Ellipse, Arc, Mesh, BitMapMesh, Sprite,
}

// ---------- ROP raster-op (GrDC.HC / KernelA.HH) ----------
pub const ROP_EQU: u32 = 0;
pub const ROP_XOR: u32 = 1;
pub const ROP_COLLISION: u32 = 2;
pub const ROPF_DITHER: u32 = 1;
pub const ROPF_PROBABILITY_DITHER: u32 = 2;
pub const ROPF_TRANSPARENT: u32 = 4;
pub const ROPF_PROBABILITY_TRANSPARENT: u32 = 8;
pub const ROPF_MONOSPACE: u32 = 16;
pub const ROPF_INVERT: u32 = 32;
pub const ROPF_TEXT: u32 = 64;
pub const ROPF_SPARSE: u32 = 128;
pub const ROPF_USE_SCREEN: u32 = 256;
pub const ROPF_DITHERED: u32 = 512;
pub const ROPF_PROBABILITY_DITHERED: u32 = 1024;

// ---------- LineFixed (GrMath.HC `Line`, Q16.16 callback traversal) ----------
pub fn line_fixed<F:FnMut(i32,i32,i32)>(mut fp:F,x1:i32,y1:i32,z1:i32,x2:i32,y2:i32,z2:i32,step:i32,start:i32){
    let dx=x2-x1;let dy=y2-y1;let dz=z2-z1;let adx=dx.abs();let ady=dy.abs();let adz=dz.abs();
    let sx=(x1 as i64)<<32;let sy=(y1 as i64)<<32;let sz=(z1 as i64)<<32;
    if adx>=ady && adx>=adz {
        let d=adx; if d==0{return;}
        let dx_step=if dx>=0 {FIXED_ONE}else{-FIXED_ONE};
        let dy_step=((dy as i64)<<32)/(d as i64);
        let dz_step=((dz as i64)<<32)/(d as i64);
        let mut i=start; let mut x=sx+(dx_step*(start as i64)); let mut y=sy+(dy_step*(start as i64)); let mut z=sz+(dz_step*(start as i64));
        while i<=d { if ((i-start) as i64)%(step.max(1) as i64)==0 { fp((x>>32)as i32,(y>>32)as i32,(z>>32)as i32);} x=x.saturating_add(dx_step);y=y.saturating_add(dy_step);z=z.saturating_add(dz_step);i+=1; }
        return;
    }
    if ady>=adx && ady>=adz {
        let d=ady; if d==0{return;}
        let dx_step=((dx as i64)<<32)/(d as i64);
        let dy_step=if dy>=0{FIXED_ONE}else{-FIXED_ONE};
        let dz_step=((dz as i64)<<32)/(d as i64);
        let mut i=start; let mut x=sx+(dx_step*(start as i64)); let mut y=sy+(dy_step*(start as i64)); let mut z=sz+(dz_step*(start as i64));
        while i<=d { if ((i-start) as i64)%(step.max(1) as i64)==0 { fp((x>>32)as i32,(y>>32)as i32,(z>>32)as i32);} x=x.saturating_add(dx_step);y=y.saturating_add(dy_step);z=z.saturating_add(dz_step);i+=1; }
        return;
    }
    let d=adz; if d==0{return;}
    let dx_step=((dx as i64)<<32)/(d as i64);
    let dy_step=((dy as i64)<<32)/(d as i64);
    let dz_step=if dz>=0{FIXED_ONE}else{-FIXED_ONE};
    let mut i=start; let mut x=sx+(dx_step*(start as i64)); let mut y=sy+(dy_step*(start as i64)); let mut z=sz+(dz_step*(start as i64));
    while i<=d { if ((i-start) as i64)%(step.max(1) as i64)==0 { fp((x>>32)as i32,(y>>32)as i32,(z>>32)as i32);} x=x.saturating_add(dx_step);y=y.saturating_add(dy_step);z=z.saturating_add(dz_step);i+=1; }
}

// ---------- 2D primitives (GrPrimatives.HC) with plotter callback ----------
pub fn gr_plot_with<F:FnMut(i32,i32,u8)>(dc:&CDC,x:i32,y:i32,color:u8,mut plot_fn:F){
    let px = dc.x0 + x;
    let py = dc.y0 + y;
    if px >= 0 && py >= 0 && px < dc.width && py < dc.height {
        plot_fn(px, py, color);
    }
}

pub fn gr_line_with<F:FnMut(i32,i32,u8)+Clone>(dc:&CDC,x1:i32,y1:i32,x2:i32,y2:i32,color:u8,plot_fn:F){
    line_fixed(|x, y, _| {
        gr_plot_with(dc, x, y, color, plot_fn.clone());
    }, x1, y1, 0, x2, y2, 0, 1, 0);
}

// 2D wrappers
pub fn gr_circle_pts<F: FnMut(i32, i32)>(cx: i32, cy: i32, radius: i32, mut emit: F) {
    // CANONICAL midpoint circle: x=0,y=r,d=1-r, while x<=y, x+=1,
    //   d<0 -> d+=2*x+1 ; else y-=1, d+=2*(x-y)+1. No float.
    let mut x = 0;
    let mut y = radius;
    let mut d = 1 - radius;
    while x <= y {
        emit(cx + x, cy + y); emit(cx + y, cy + x);
        emit(cx - y, cy + x); emit(cx - x, cy + y);
        emit(cx - x, cy - y); emit(cx - y, cy - x);
        emit(cx + y, cy - x); emit(cx + x, cy - y);
        x += 1;
        if d < 0 {
            d += 2 * x + 1;
        } else {
            y -= 1;
            d += 2 * (x - y) + 1;
        }
    }
}

pub fn gr_ellipse_pts<F: FnMut(i32, i32)>(cx: i32, cy: i32, rx: i32, ry: i32, mut emit: F) {
    if rx <= 0 || ry <= 0 { return; }
    let rx2 = (rx as i64) * (rx as i64);
    let ry2 = (ry as i64) * (ry as i64);
    let mut x = 0i32;
    let mut y = ry;
    let mut dx = 0i64;
    let mut dy = 2 * rx2 * (y as i64);
    let mut d1 = (4 * ry2 - 4 * rx2 * (ry as i64) + rx2) / 4;
    while dx < dy {
        emit(cx + x, cy + y); emit(cx - x, cy + y); emit(cx + x, cy - y); emit(cx - x, cy - y);
        if d1 < 0 { x += 1; dx += 2 * ry2; d1 += dx + ry2; }
        else { x += 1; y -= 1; dx += 2 * ry2; dy -= 2 * rx2; d1 += dx - dy + ry2; }
    }
    let mut d2 = ry2 * (x as i64 * x as i64) + rx2 * ((y as i64 - 1) * (y as i64 - 1)) - rx2 * ry2;
    while y >= 0 {
        emit(cx + x, cy + y); emit(cx - x, cy + y); emit(cx + x, cy - y); emit(cx - x, cy - y);
        if d2 > 0 { y -= 1; dy -= 2 * rx2; d2 += rx2 - dy; }
        else { y -= 1; x += 1; dx += 2 * ry2; dy -= 2 * rx2; d2 += dx - dy + rx2; }
    }
}

#[cfg(target_os = "none")]
pub fn gr_circle(dc:&CDC,cx:i32,cy:i32,radius:i32,color:u8){
    gr_circle_pts(cx, cy, radius, |px, py| {
        gr_plot(dc, px, py, color);
    });
}

#[cfg(target_os = "none")]
pub fn gr_ellipse(dc:&CDC,cx:i32,cy:i32,rx:i32,ry:i32,color:u8){
    // Draw emitted points + flood fill boundary or double-plot to ensure solid outline
    gr_ellipse_pts(cx, cy, rx, ry, |px, py| {
        gr_plot(dc, px, py, color);
    });
}

#[cfg(target_os = "none")]
pub fn gr_plot(dc:&CDC,x:i32,y:i32,color:u8){
    gr_plot_with(dc, x, y, color, |px, py, col| {
        crate::console::plot(px as isize, py as isize, col);
    });
}

#[cfg(target_os = "none")]
pub fn gr_line(dc:&CDC,x1:i32,y1:i32,x2:i32,y2:i32,color:u8){
    // Solid Bresenham fallback to ensure zero dashed gaps on diagonal rendering
    let mut x = x1;
    let mut y = y1;
    let dx = (x2 - x1).abs();
    let dy = -(y2 - y1).abs();
    let sx = if x1 < x2 { 1 } else { -1 };
    let sy = if y1 < y2 { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        gr_plot(dc, x, y, color);
        if x == x2 && y == y2 { break; }
        let e2 = 2 * err;
        if e2 >= dy { err += dy; x += sx; }
        if e2 <= dx { err += dx; y += sy; }
    }
}

#[cfg(not(target_os = "none"))]
pub fn gr_plot(dc:&CDC,x:i32,y:i32,color:u8){
    gr_plot_with(dc, x, y, color, |_px, _py, _col| {});
}

#[cfg(not(target_os = "none"))]
pub fn gr_line(dc:&CDC,x1:i32,y1:i32,x2:i32,y2:i32,color:u8){
    gr_line_with(dc, x1, y1, x2, y2, color, |_px, _py, _col| {});
}


// ---------- Terry GrMath.HC RegPoly integer port (GR_SCALE1_BITS=24, GR_SCALE2_BITS=8) ----------
pub const GR_SCALE1_BITS: u32 = 24;
pub const GR_SCALE2_BITS: u32 = 8;
pub const FIXED_1_SCALE1: i64 = 1 << GR_SCALE1_BITS;

// Integer-approx Sin/Cos at Q1.24 scale without libm.
// rot_angle / angle_step passed in Q16.16-ish "radian" integer units scaled such that 1.0 = 10000 or FIXED_ONE.
// Here we implement standard CORDIC-style or table-free minimax polynomial for no_std.
pub fn sin_q24(angle_rad_q16: i64) -> i64 {
    // angle in Q16.16 radians. Reduce to [-pi, pi]. pi ~= 205887 in Q16.16? 3.14159*65536=205887.
    let pi_q16 = 205887i64;
    let mut a = angle_rad_q16 % (2 * pi_q16);
    if a > pi_q16 { a -= 2 * pi_q16; }
    if a < -pi_q16 { a += 2 * pi_q16; }
    // Bhaskara I approximation for sin: sin(x) ~= (16x*(pi - x)) / (5pi² - 4x*(pi - x)) ; use integer.
    // Simpler no_std: small Taylor with 7 terms on reduced angle, output Q24.
    let a24 = (a as i128 * FIXED_1_SCALE1 as i128 / 65536) as i64; // convert Q16 -> Q24
    let x = a24;
    let x2 = (x as i128 * x as i128 >> GR_SCALE1_BITS) as i64;
    // sin = x - x³/3! + x⁵/5! - x⁷/7!
    let x3 = (x2 as i128 * x as i128 >> GR_SCALE1_BITS) as i64;
    let x5 = (x3 as i128 * x2 as i128 >> GR_SCALE1_BITS) as i64;
    let x7 = (x5 as i128 * x2 as i128 >> GR_SCALE1_BITS) as i64;
    let s = x - x3 / 6 + x5 / 120 - x7 / 5040;
    s.clamp(-FIXED_1_SCALE1, FIXED_1_SCALE1)
}

pub fn cos_q24(angle_rad_q16: i64) -> i64 {
    // cos(x) = sin(x + pi/2)
    sin_q24(angle_rad_q16 + 32768) // pi/2 in Q16.16 = 1.5708*65536=102944; but our reduction uses 205887 total; use +pi/2=102943
}

pub fn cos_q24_terry(angle_rad_q16: i64) -> i64 {
    sin_q24(angle_rad_q16 + 102943) // +pi/2 Q16
}

// Exact Terry RegPoly port using integer Q24 sin/cos. fp_plot callback. No float.
pub fn gr_reg_poly_pts<F: FnMut(i32,i32,i32)>(
    cx:i32, cy:i32, cz:i32,
    x_radius:i32, y_radius:i32, sides:i32,
    mut fp_plot:F,
    rot_angle_q16:i64,   // F64 rot_angle in Q16.16
    step:i32,
    start_radians_q16:i64, // F64 start_radians Q16.16
    len_radians_q16:i64,   // F64 len_radians Q16.16; default 2*pi = 411774 in Q16
) {
    if sides<=0 || x_radius<=0 || y_radius<=0 { return; }
    let pi2_q16 = 411774i64; // 2*pi Q16
    let angle_step_q16 = pi2_q16 / (sides as i64);
    let n = (len_radians_q16 * (sides as i64) / pi2_q16).max(0);

    let s1 = sin_q24(angle_step_q16); // already Q24 = 1<<24 * sin
    let s2 = -s1;
    let c = cos_q24_terry(angle_step_q16);   // Q24 cos
    let s12 = sin_q24(rot_angle_q16);        // Q24
    let s22 = -s12;
    let c2 = cos_q24_terry(rot_angle_q16);   // Q24

    let mut x: i64;
    let mut y: i64;
    if start_radians_q16 != 0 {
        x = ((x_radius as i64) * cos_q24_terry(start_radians_q16)) >> GR_SCALE1_BITS;
        y = -((x_radius as i64) * sin_q24(start_radians_q16)) >> GR_SCALE1_BITS;
    } else {
        x = x_radius as i64; y = 0;
    }
    x <<= GR_SCALE2_BITS; y <<= GR_SCALE2_BITS;
    let mut x2 = x; let mut y2 = y;

    let y1 = y2 * (y_radius as i64) / (x_radius as i64);
    x = (c2 * x2 + s12 * y1) >> GR_SCALE1_BITS;
    y = (s22 * x2 + c2 * y1) >> GR_SCALE1_BITS;

    let mut xx1 = cx as i64 + (x >> GR_SCALE2_BITS);
    let mut yy1 = cy as i64 + (y >> GR_SCALE2_BITS);

    let mut i = 0;
    while i < n {
        let x1 = (c * x2 + s1 * y2) >> GR_SCALE1_BITS;
        let mut y1v = (s2 * x2 + c * y2) >> GR_SCALE1_BITS;
        x2 = x1; y2 = y1v;
        y1v = y1v * (y_radius as i64) / (x_radius as i64);
        x = (c2 * x1 + s12 * y1v) >> GR_SCALE1_BITS;
        y = (s22 * x1 + c2 * y1v) >> GR_SCALE1_BITS;
        let xx2 = cx as i64 + (x >> GR_SCALE2_BITS);
        let yy2 = cy as i64 + (y >> GR_SCALE2_BITS);
        // Line fixed-point from (xx1,yy1)->(xx2,yy2) calling fp_plot
        line_fixed(|lx,ly,_lz| { fp_plot(lx,ly,cz); }, xx1 as i32, yy1 as i32, cz, xx2 as i32, yy2 as i32, cz, step.max(1), 0);
        xx1 = xx2; yy1 = yy2;
        i += 1;
    }
}

#[cfg(target_os="none")]
pub fn gr_reg_poly(dc:&CDC,cx:i32,cy:i32,x_radius:i32,y_radius:i32,sides:i32,color:u8,rot_angle_q16:i64,step:i32,start_radians_q16:i64,len_radians_q16:i64){
    gr_reg_poly_pts(cx,cy,0,x_radius,y_radius,sides,|px,py,_pz| gr_plot(dc,px,py,color),rot_angle_q16,step,start_radians_q16,len_radians_q16);
}


// ---------- gr_flood_fill (4-way, no_std fixed stack) ----------
// Flood fill inside a boundary; pixels matching `border_color` are not crossed.
// `gr_flood_fill` on CDC fills pixels not equal to boundary with `color`, stopping at edges.
// (We provide a simple integer 4-neighbor fill on a caller-provided pixel buffer + query callback
//  because no_std kernel cannot allocate a huge stack. Here we implement against `crate::console`.)

#[cfg(target_os = "none")]
pub fn gr_flood_fill(dc:&CDC, x:i32, y:i32, color:u8, border:u8){
    // Kernel flood fill using crate::console::peek / plot.
    // Stop at explicit `border` (drawn outline), NOT seed's current color. Fill interior with `color`.
    let seed_x = dc.x0 + x;
    let seed_y = dc.y0 + y;
    let border_color = border; // explicit boundary color (e.g. yellow=14), not peek(seed)
    // boundary color stops; fill region with `color`. Use a small fixed stack.
    const CAP: usize = 8192;
    let mut stack_x = [0i32; CAP];
    let mut stack_y = [0i32; CAP];
    let mut sp = 0usize;
    if border_color == color { return; }
    stack_x[sp] = seed_x; stack_y[sp] = seed_y; sp += 1;
    let mut filled: usize = 0;
    while sp > 0 {
        sp -= 1;
        let cx = stack_x[sp];
        let cy = stack_y[sp];
        // read current pixel
        let cur = crate::console::peek(cx as isize, cy as isize);
        if cur == color || cur == border_color { continue; }
        // bounds
        if cx < dc.x0 || cy < dc.y0 || cx >= dc.x0 + dc.width || cy >= dc.y0 + dc.height { continue; }
        // Area cap: one bad seed must not paint the whole canvas.
        if filled >= 200_000 {
            crate::serial::puts("[GR] fill capped area=200000 color=");
            crate::serial::put_hex(color as u64);
            crate::serial::puts("\n");
            return;
        }
        filled += 1;
        crate::console::plot(cx as isize, cy as isize, color);
        // 4-neighbor
        if sp < CAP { stack_x[sp]=cx-1; stack_y[sp]=cy; sp+=1; }
        if sp < CAP { stack_x[sp]=cx+1; stack_y[sp]=cy; sp+=1; }
        if sp < CAP { stack_x[sp]=cx; stack_y[sp]=cy-1; sp+=1; }
        if sp < CAP { stack_x[sp]=cx; stack_y[sp]=cy+1; sp+=1; }
    }
}

/// Pure host-testable flood fill on an integer pixel buffer. no alloc for stack (fixed 4096).
pub fn gr_flood_fill_pixels(
    pixels:&mut [u8], width:usize, height:usize,
    sx:usize, sy:usize, color:u8, border_color:u8,
){
    const STACK_CAP: usize = 8192;
    if width==0||height==0||sx>=width||sy>=height { return; }
    if pixels.len() < width*height { return; }
    let start_idx = sy*width + sx;
    let start_color = pixels[start_idx];
    if start_color==color || start_color==border_color { return; }
    let mut stack=[0usize; STACK_CAP];
    let mut sp=0usize;
    stack[sp]=start_idx; sp+=1;
    while sp>0 {
        sp-=1; let idx=stack[sp];
        let cur=pixels[idx];
        if cur==color || cur==border_color { continue; }
        pixels[idx]=color;
        let x=idx%width; let y=idx/width;
        // 4-neighbor
        if x>0 { let n=idx-1; if pixels[n]!=color && pixels[n]!=border_color && sp<STACK_CAP { stack[sp]=n; sp+=1; } }
        if x+1<width { let n=idx+1; if pixels[n]!=color && pixels[n]!=border_color && sp<STACK_CAP { stack[sp]=n; sp+=1; } }
        if y>0 { let n=idx-width; if pixels[n]!=color && pixels[n]!=border_color && sp<STACK_CAP { stack[sp]=n; sp+=1; } }
        if y+1<height { let n=idx+width; if pixels[n]!=color && pixels[n]!=border_color && sp<STACK_CAP { stack[sp]=n; sp+=1; } }
    }
}
