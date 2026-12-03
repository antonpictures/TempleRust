//! Built-in frame presets and a tiny native game (Rust, no-float).

use crate::console;

/// A small TempleOS-style wireframe cube, drawn from kernel code.
#[no_mangle]
pub extern "sysv64" fn cube_frame(_host_table: *const usize, _tick: u64) -> i64 {
    static mut ANGLE: i32 = 0;
    console::clear_canvas();
    let angle = unsafe { ANGLE = (ANGLE + 3) & 255; ANGLE };
    let (sa, ca) = sin_cos_q8(angle);
    let (sb, cb) = sin_cos_q8((angle + 64) & 255); // 90deg offset for Y rotation variety

    // 8 cube vertices in Q8.8 (-256..256)
    let verts: [[i32;3];8] = [
        [-128,-128,-128],[128,-128,-128],[128,128,-128],[-128,128,-128],
        [-128,-128,128],[128,-128,128],[128,128,128],[-128,128,128],
    ];
    let mut px=[0isize;8]; let mut py=[0isize;8];
    for i in 0..8 {
        let mut x=verts[i][0]; let y=verts[i][1]; let mut z=verts[i][2];
        // rotate Y by angle
        let nx = (x*ca - z*sa) >> 8;
        let nz = (x*sa + z*ca) >> 8;
        x=nx; z=nz;
        // rotate X by angle/2
        let a2 = (angle/2) & 255;
        let (sa2,ca2)=sin_cos_q8(a2);
        let ny = (y*ca2 - z*sa2) >> 8;
        let nz2 = (y*sa2 + z*ca2) >> 8;
        let y=ny; let z=nz2;
        // perspective
        let zoff = z + 512;
        let sx = 320 + ((x * 256) / zoff.max(1)) as isize;
        let sy = 360 + ((y * 256) / zoff.max(1)) as isize;
        px[i]=sx; py[i]=sy;
    }
    let edges=[(0,1),(1,2),(2,3),(3,0),(4,5),(5,6),(6,7),(7,4),(0,4),(1,5),(2,6),(3,7)];
    for (i,(a,b)) in edges.iter().enumerate() {
        let c = if i<4 {14} else if i<8 {11} else {10};
        draw_line(px[*a],py[*a],px[*b],py[*b],c);
    }
    let _ = (sb,cb);
    0
}

fn sin_cos_q8(angle: i32) -> (i32,i32) {
    // reuse jit sin table via host? easier to duplicate small table
    const S: [i16;256] = [
        0,6,13,19,25,31,38,44,50,56,62,68,74,80,86,92,
        98,104,109,115,121,126,132,137,142,147,152,157,162,167,172,177,
        181,185,190,194,198,202,206,209,213,216,220,223,226,229,231,234,
        237,239,241,243,245,247,248,250,251,252,253,254,255,255,256,256,
        256,256,256,255,255,254,253,252,251,250,248,247,245,243,241,239,
        237,234,231,229,226,223,220,216,213,209,206,202,198,194,190,185,
        181,177,172,167,162,157,152,147,142,137,132,126,121,115,109,104,
        98,92,86,80,74,68,62,56,50,44,38,31,25,19,13,6,
        0,-6,-13,-19,-25,-31,-38,-44,-50,-56,-62,-68,-74,-80,-86,-92,
        -98,-104,-109,-115,-121,-126,-132,-137,-142,-147,-152,-157,-162,-167,-172,-177,
        -181,-185,-190,-194,-198,-202,-206,-209,-213,-216,-220,-223,-226,-229,-231,-234,
        -237,-239,-241,-243,-245,-247,-248,-250,-251,-252,-253,-254,-255,-255,-256,-256,
        -256,-256,-256,-255,-255,-254,-253,-252,-251,-250,-248,-247,-245,-243,-241,-239,
        -237,-234,-231,-229,-226,-223,-220,-216,-213,-209,-206,-202,-198,-194,-190,-185,
        -181,-177,-172,-167,-162,-157,-152,-147,-142,-137,-132,-126,-121,-115,-109,-104,
        -98,-92,-86,-80,-74,-68,-62,-56,-50,-44,-38,-31,-25,-19,-13,-6,
    ];
    let a = (angle.rem_euclid(256)) as usize;
    (S[a] as i32, S[(a+64)&255] as i32)
}

fn draw_line(x0:isize,y0:isize,x1:isize,y1:isize,color:u8) {
    let mut x=x0; let mut y=y0;
    let dx=(x1-x0).abs(); let sx=if x0<x1{1}else{-1};
    let dy=-(y1-y0).abs(); let sy=if y0<y1{1}else{-1};
    let mut err=dx+dy;
    loop {
        console::plot(x,y,color);
        if x==x1 && y==y1 { break; }
        let e2=2*err;
        if e2>=dy { err+=dy; x+=sx; }
        if e2<=dx { err+=dx; y+=sy; }
    }
}

// ---- TEMPLE MAZE: a tiny native raycaster homage -----------------------
// This is NOT TOOM/DOOM. It is a small fixed-point first-person maze written
// in Ring-0 Rust so the toy kernel has a playable program of its own.
// 1 cell = 256 Q8 units; angles are Q8 (256 = full circle).

const MAZE: [[u8; 16]; 16] = [
    [1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],
    [1,0,0,0,0,0,1,0,0,0,0,0,0,0,0,1],
    [1,0,1,1,1,0,1,0,1,1,1,1,1,1,0,1],
    [1,0,1,0,0,0,0,0,0,0,0,0,1,1,0,1],
    [1,0,1,0,1,1,1,1,1,1,1,0,1,0,0,1],
    [1,0,0,0,1,0,0,0,0,0,1,0,1,0,1,1],
    [1,1,1,0,1,0,1,1,1,0,1,0,0,0,0,1],
    [1,0,0,0,1,0,0,0,1,0,0,0,1,1,0,1],
    [1,0,1,1,1,1,1,0,1,1,1,1,1,0,0,1],
    [1,0,0,0,0,0,1,0,0,0,0,0,1,0,1,1],
    [1,1,1,1,1,0,1,1,1,1,1,0,1,0,0,1],
    [1,0,0,0,0,0,0,0,0,0,1,0,0,0,1,1],
    [1,0,1,1,1,1,1,1,1,0,1,1,1,1,0,1],
    [1,0,0,0,0,0,0,0,1,0,0,0,0,0,0,1],
    [1,0,1,1,1,1,1,0,0,0,1,1,1,1,0,1],
    [1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1],
];

static mut MAZE_X: i64 = 384;   // 1.5 cells
static mut MAZE_Y: i64 = 384;
static mut MAZE_A: i64 = 0;     // Q8 angle, +x at 0

fn wall_at(cx: i64, cy: i64) -> bool {
    if cx < 0 || cy < 0 || cx >= 16 || cy >= 16 { return true; }
    unsafe { MAZE[cy as usize][cx as usize] != 0 }
}

/// One fixed-point DDA raycast frame. No floating point, no arrays of rays.
fn maze_render() {
    console::clear_canvas();
    let (px, py, pa) = unsafe { (MAZE_X, MAZE_Y, MAZE_A) };

    // Ceiling band and floor band give the corridor a horizon.
    let mut x = 8isize;
    while x < 632 {
        console::plot(x, 8, 5);
        console::plot(x, 704, 6);
        x += 4;
    }

    let mut sx = 12isize;
    while sx < 628 {
        // Q8 field of view ~= 64 degrees: +-32 Q8 units across the pane.
        let offset = (((sx - 320) as i64 * 64) / 308);
        let a = (pa + offset).rem_euclid(256);
        let (s, c) = sin_cos_q8(a as i32);
        let (sa, ca) = (s as i64, c as i64); // Q8 unit vector
        let dx = ca;
        let dy = sa;

        let delta_x = if dx == 0 { 1 << 24 } else { 65536 / dx.abs() };
        let delta_y = if dy == 0 { 1 << 24 } else { 65536 / dy.abs() };
        let (mut side_x, step_x) = if dx < 0 {
            (((px & 255) * delta_x) / 256, -1i64)
        } else {
            ((((256 - (px & 255)) & 255) * delta_x) / 256, 1i64)
        };
        let (mut side_y, step_y) = if dy < 0 {
            (((py & 255) * delta_y) / 256, -1i64)
        } else {
            ((((256 - (py & 255)) & 255) * delta_y) / 256, 1i64)
        };

        let mut mx = px >> 8;
        let mut my = py >> 8;
        let mut side = 0i32;
        let mut hit = false;
        let mut steps = 0usize;
        while steps < 64 {
            if side_x < side_y {
                side_x += delta_x; mx += step_x; side = 0;
            } else {
                side_y += delta_y; my += step_y; side = 1;
            }
            if wall_at(mx, my) { hit = true; break; }
            steps += 1;
        }

        if hit {
            let dist = if side == 0 { side_x - delta_x } else { side_y - delta_y };
            if dist > 0 {
                let half = (360i64 * 256 / dist.max(1)).clamp(4, 340);
                let y0 = (360 - half) as isize;
                let y1 = (360 + half) as isize;
                let mut base: u8 = if side == 0 { 12 } else { 10 };
                if dist > 640 { base = if side == 0 { 8 } else { 3 }; }
                if ((mx + my) & 2) != 0 && dist <= 640 { base = 14; }
                let mut y = y0;
                while y <= y1 {
                    console::plot(sx, y, base);
                    console::plot(sx + 1, y, base);
                    y += 2;
                }
            }
        }
        sx += 4;
    }
}

/// Blocking game loop. `w/s` move, `a/d` turn, `q` quits back to the shell.
pub fn maze_loop() {
    unsafe { MAZE_X = 384; MAZE_Y = 384; MAZE_A = 0; }
    console::puts("TEMPLE MAZE - w/s move, a/d turn, q quit\n");
    loop {
        if let Some(ch) = crate::keyboard::poll_char() {
            match ch {
                b'q' | b'Q' => break,
                b'a' | b'A' => unsafe { MAZE_A = (MAZE_A - 8).rem_euclid(256) },
                b'd' | b'D' => unsafe { MAZE_A = (MAZE_A + 8).rem_euclid(256) },
                b'w' | b'W' | b's' | b'S' => {
                    let (s, c) = sin_cos_q8(unsafe { MAZE_A } as i32);
                    let (sa, ca) = (s as i64, c as i64);
                    let sign: i64 = if ch == b'w' || ch == b'W' { 1 } else { -1 };
                    let nx = unsafe { MAZE_X } + ((ca * sign * 20) / 256);
                    let ny = unsafe { MAZE_Y } + ((sa * sign * 20) / 256);
                    if !wall_at(nx >> 8, unsafe { MAZE_Y } >> 8) { unsafe { MAZE_X = nx; } }
                    if !wall_at(unsafe { MAZE_X } >> 8, ny >> 8) { unsafe { MAZE_Y = ny; } }
                }
                _ => {}
            }
        }
        maze_render();
    }
    console::clear_canvas();
    console::puts("maze exited\n");
}
