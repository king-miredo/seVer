//! Breakout sample app.
//!
//! Bricks, the paddle, the ball and the score use fill, line and text draw
//! ops, with no full-screen bitmap. The millisecond clock drives motion in
//! fixed-point steps, and each frame waits on the host frame clock (`frame_ms`)
//! for the next draw window or an earlier event. The game opens on the game
//! over screen with all bricks
//! in place. Move the paddle with Left/Right, A/D or the mouse. Space or Enter
//! starts a new game from the start screen or after a win or a loss. P pauses
//! and resumes a game.

#![no_std]
#![no_main]

use sver_sdk::abi::draw::rgb;
use sver_sdk::abi::input::{
    event_character, event_code, event_flags, key_code, key_flag, mouse_button,
};
use sver_sdk::abi::syscall;
use sver_sdk::{DrawList, Event, LIST_WORDS, StaticCell, Window, entry};

entry!();

const WIN_W: i32 = 400;
const WIN_H: i32 = 280;
const HUD_H: i32 = 24;
const MAX_DT_MS: u64 = 32;
/// Fractional bits for positions and speeds. One pixel is `1 << Q`, and a
/// speed is in pixels per millisecond scaled by the same factor.
const Q: i32 = 16;

const PADDLE_W: i32 = 64;
const PADDLE_H: i32 = 8;
const PADDLE_Y: i32 = WIN_H - 24;
const PADDLE_SPEED: i32 = 22_000;

const BALL_R: i32 = 4;
const BALL_SPEED: i32 = 13_000;
const BALL_SERVE_VX: i32 = 7_000;

const BRICK_COLS: usize = 8;
const BRICK_ROWS: usize = 5;
const BRICKS: usize = BRICK_COLS * BRICK_ROWS;
const BRICK_W: i32 = 44;
const BRICK_H: i32 = 12;
const BRICK_GAP: i32 = 4;
const BRICK_X0: i32 =
    (WIN_W - (BRICK_COLS as i32 * BRICK_W + (BRICK_COLS as i32 - 1) * BRICK_GAP)) / 2;
const BRICK_Y0: i32 = 42;
const START_LIVES: u32 = 3;

const COL_BG: u32 = rgb(12, 16, 28);
const COL_BORDER: u32 = rgb(72, 94, 138);
const COL_TEXT: u32 = rgb(230, 232, 240);
const COL_PADDLE: u32 = rgb(240, 240, 240);
const COL_BALL: u32 = rgb(255, 236, 120);
const COL_MESSAGE: u32 = rgb(255, 214, 96);
const BRICK_COLORS: [u32; BRICK_ROWS] = [
    rgb(255, 92, 92),
    rgb(255, 160, 64),
    rgb(250, 220, 72),
    rgb(96, 216, 112),
    rgb(80, 176, 255),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Playing,
    Won,
    Lost,
}

#[derive(Clone, Copy)]
struct Game {
    state: State,
    paused: bool,
    paddle_x: i32,
    ball_x: i32,
    ball_y: i32,
    vx: i32,
    vy: i32,
    bricks: [bool; BRICKS],
    elapsed_ms: u32,
    lives: u32,
    serve_dir: i32,
    left: bool,
    right: bool,
    mouse_prev: u32,
}

static LIST_BUF: StaticCell<[u32; LIST_WORDS]> = StaticCell::new([0; LIST_WORDS]);

/// Floor of the square root of a non-negative number, using the restoring
/// bit method. The 15-step loop keeps a bounce within one frame; a linear
/// search takes about 12,800 steps for a center paddle hit.
fn isqrt(n: i32) -> i32 {
    let mut num = if n > 0 { n as u32 } else { 0 };
    let mut res = 0u32;
    let mut bit = 1u32 << 30;
    while bit > num {
        bit >>= 2;
    }
    while bit != 0 {
        if num >= res + bit {
            num -= res + bit;
            res = (res >> 1) + bit;
        } else {
            res >>= 1;
        }
        bit >>= 2;
    }
    res as i32
}

/// Place the ball just above the paddle and serve it upward.
fn place_ball(game: &mut Game) {
    game.ball_x = game.paddle_x + (PADDLE_W / 2) * (1 << Q);
    game.ball_y = (PADDLE_Y - BALL_R - 1) << Q;
    game.vx = game.serve_dir * BALL_SERVE_VX;
    game.vy = -isqrt(BALL_SPEED * BALL_SPEED - BALL_SERVE_VX * BALL_SERVE_VX);
    game.serve_dir = -game.serve_dir;
}

fn reset_game(game: &mut Game) {
    game.state = State::Playing;
    game.paused = false;
    game.bricks = [true; BRICKS];
    game.elapsed_ms = 0;
    game.lives = START_LIVES;
    game.paddle_x = ((WIN_W - PADDLE_W) / 2) << Q;
    game.serve_dir = 1;
    place_ball(game);
}

fn new_game() -> Game {
    Game {
        state: State::Lost,
        paused: false,
        paddle_x: ((WIN_W - PADDLE_W) / 2) << Q,
        ball_x: 0,
        ball_y: 0,
        vx: 0,
        vy: 0,
        bricks: [true; BRICKS],
        elapsed_ms: 0,
        lives: 0,
        serve_dir: 1,
        left: false,
        right: false,
        mouse_prev: 0,
    }
}

fn handle_key(game: &mut Game, event: u32) {
    let released = event_flags(event) & key_flag::RELEASED != 0;
    let code = event_code(event);
    let character = event_character(event);
    if code == key_code::LEFT || character == b'a' as u32 || character == b'A' as u32 {
        game.left = !released;
        return;
    }
    if code == key_code::RIGHT || character == b'd' as u32 || character == b'D' as u32 {
        game.right = !released;
        return;
    }
    if released {
        return;
    }
    if (character == b'p' as u32 || character == b'P' as u32) && game.state == State::Playing {
        game.paused = !game.paused;
        return;
    }
    if (code == key_code::ENTER || character == b' ' as u32) && game.state != State::Playing {
        reset_game(game);
    }
}

fn handle_mouse(game: &mut Game, x: i32, buttons: u32) {
    let left_now = buttons & mouse_button::LEFT != 0;
    let left_before = game.mouse_prev & mouse_button::LEFT != 0;
    game.mouse_prev = buttons;
    if game.state == State::Playing && !game.paused {
        let max_x = WIN_W - PADDLE_W;
        game.paddle_x = (x - PADDLE_W / 2).clamp(0, max_x) << Q;
    }
    if left_now && !left_before && game.state != State::Playing {
        reset_game(game);
    }
}

fn step(game: &mut Game, dt_ms: u64) {
    if game.state != State::Playing || game.paused {
        return;
    }
    let dt = dt_ms.min(MAX_DT_MS) as i64;
    game.elapsed_ms = game.elapsed_ms.saturating_add(dt as u32);
    if game.left != game.right {
        let dir = if game.left { -1i64 } else { 1i64 };
        let max_x = i64::from((WIN_W - PADDLE_W) << Q);
        game.paddle_x =
            (i64::from(game.paddle_x) + dir * i64::from(PADDLE_SPEED) * dt).clamp(0, max_x) as i32;
    }

    game.ball_x += (i64::from(game.vx) * dt) as i32;
    game.ball_y += (i64::from(game.vy) * dt) as i32;

    let xmin = (1 + BALL_R) << Q;
    let xmax = (WIN_W - 1 - BALL_R) << Q;
    if game.ball_x < xmin {
        game.ball_x = xmin;
        game.vx = game.vx.abs();
    } else if game.ball_x > xmax {
        game.ball_x = xmax;
        game.vx = -game.vx.abs();
    }
    let ymin = (HUD_H + BALL_R) << Q;
    if game.ball_y < ymin {
        game.ball_y = ymin;
        game.vy = game.vy.abs();
    }

    let paddle_px = game.paddle_x >> Q;
    let bx = game.ball_x >> Q;
    let by = game.ball_y >> Q;
    if game.vy > 0
        && by + BALL_R >= PADDLE_Y
        && by - BALL_R <= PADDLE_Y + PADDLE_H
        && bx + BALL_R >= paddle_px
        && bx - BALL_R <= paddle_px + PADDLE_W
    {
        game.ball_y = (PADDLE_Y - BALL_R) << Q;
        let offset = bx - (paddle_px + PADDLE_W / 2);
        let mut vx = offset * 300;
        if vx.abs() < 2_000 {
            vx = if game.vx >= 0 { 2_000 } else { -2_000 };
        }
        vx = vx.clamp(-10_800, 10_800);
        game.vx = vx;
        game.vy = -isqrt(BALL_SPEED * BALL_SPEED - vx * vx);
    }

    let bx = game.ball_x >> Q;
    let by = game.ball_y >> Q;
    let left = bx - BALL_R;
    let right = bx + BALL_R;
    let top = by - BALL_R;
    let bottom = by + BALL_R;
    let mut hit = None;
    for row in 0..BRICK_ROWS {
        let brick_y = BRICK_Y0 + row as i32 * (BRICK_H + BRICK_GAP);
        if bottom <= brick_y || top >= brick_y + BRICK_H {
            continue;
        }
        for col in 0..BRICK_COLS {
            let index = row * BRICK_COLS + col;
            if !game.bricks[index] {
                continue;
            }
            let brick_x = BRICK_X0 + col as i32 * (BRICK_W + BRICK_GAP);
            if right <= brick_x || left >= brick_x + BRICK_W {
                continue;
            }
            hit = Some((row, col, brick_x, brick_y));
            break;
        }
        if hit.is_some() {
            break;
        }
    }
    if let Some((row, col, brick_x, brick_y)) = hit {
        let index = row * BRICK_COLS + col;
        game.bricks[index] = false;
        let pen_left = right - brick_x;
        let pen_right = brick_x + BRICK_W - left;
        let pen_top = bottom - brick_y;
        let pen_bottom = brick_y + BRICK_H - top;
        if pen_left < pen_right && pen_left <= pen_top && pen_left <= pen_bottom {
            game.ball_x -= pen_left << Q;
            game.vx = -game.vx.abs();
        } else if pen_right <= pen_top && pen_right <= pen_bottom {
            game.ball_x += pen_right << Q;
            game.vx = game.vx.abs();
        } else if pen_top <= pen_bottom {
            game.ball_y -= pen_top << Q;
            game.vy = -game.vy.abs();
        } else {
            game.ball_y += pen_bottom << Q;
            game.vy = game.vy.abs();
        }
        if !game.bricks.iter().any(|&alive| alive) {
            game.state = State::Won;
            game.vx = 0;
            game.vy = 0;
            return;
        }
    }

    if (game.ball_y >> Q) + BALL_R >= WIN_H {
        game.lives -= 1;
        if game.lives == 0 {
            game.state = State::Lost;
            game.vx = 0;
            game.vy = 0;
        } else {
            place_ball(game);
        }
    }
}

fn push_decimal(buf: &mut [u8; 32], mut len: usize, mut value: u32) -> usize {
    let mut digits = [0u8; 10];
    let mut count = 0usize;
    loop {
        digits[count] = b'0' + (value % 10) as u8;
        count += 1;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    for index in (0..count).rev() {
        buf[len] = digits[index];
        len += 1;
    }
    len
}

fn push_bytes(buf: &mut [u8; 32], mut len: usize, bytes: &[u8]) -> usize {
    for &byte in bytes {
        buf[len] = byte;
        len += 1;
    }
    len
}

/// Append a time like `12.3s` (tenths of a second).
fn push_time(buf: &mut [u8; 32], mut len: usize, elapsed_ms: u32) -> usize {
    let tenths = elapsed_ms / 100;
    len = push_decimal(buf, len, tenths / 10);
    buf[len] = b'.';
    buf[len + 1] = b'0' + (tenths % 10) as u8;
    buf[len + 2] = b's';
    len + 3
}

/// Build a line of the form `<prefix><time>`, for example `TIME 12.3s`.
fn time_line(prefix: &[u8], elapsed_ms: u32) -> ([u8; 32], usize) {
    let mut buf = [0u8; 32];
    let mut len = push_bytes(&mut buf, 0, prefix);
    len = push_time(&mut buf, len, elapsed_ms);
    (buf, len)
}

fn draw_message(list: &mut DrawList, line1: &[u8], line2: &[u8]) {
    let x = (WIN_W - line1.len() as i32 * 8) / 2;
    list.text(x, 142, COL_MESSAGE, line1, 1);
    let x = (WIN_W - line2.len() as i32 * 8) / 2;
    list.text(x, 164, COL_MESSAGE, line2, 1);
}

fn draw(list: &mut DrawList, handle: u32, game: &Game) {
    list.begin(handle);
    list.fill(0, 0, WIN_W as u32, WIN_H as u32, COL_BG);

    list.line(1, HUD_H, WIN_W - 2, HUD_H, COL_BORDER);
    list.line(1, HUD_H, 1, WIN_H - 2, COL_BORDER);
    list.line(WIN_W - 2, HUD_H, WIN_W - 2, WIN_H - 2, COL_BORDER);
    list.line(1, WIN_H - 2, WIN_W - 2, WIN_H - 2, COL_BORDER);

    for row in 0..BRICK_ROWS {
        let brick_y = BRICK_Y0 + row as i32 * (BRICK_H + BRICK_GAP);
        for col in 0..BRICK_COLS {
            let index = row * BRICK_COLS + col;
            if game.bricks[index] {
                let brick_x = BRICK_X0 + col as i32 * (BRICK_W + BRICK_GAP);
                list.fill(
                    brick_x,
                    brick_y,
                    BRICK_W as u32,
                    BRICK_H as u32,
                    BRICK_COLORS[row],
                );
            }
        }
    }

    let paddle_px = game.paddle_x >> Q;
    list.fill(
        paddle_px,
        PADDLE_Y,
        PADDLE_W as u32,
        PADDLE_H as u32,
        COL_PADDLE,
    );
    if game.state == State::Playing {
        let bx = (game.ball_x >> Q) - BALL_R;
        let by = (game.ball_y >> Q) - BALL_R;
        list.fill(bx, by, (BALL_R * 2) as u32, (BALL_R * 2) as u32, COL_BALL);
    }

    let (buf, len) = time_line(b"TIME ", game.elapsed_ms);
    list.text(8, 4, COL_TEXT, &buf[..len], 1);

    let mut lives = [0u8; 32];
    let mut lives_len = push_bytes(&mut lives, 0, b"LIVES ");
    lives_len = push_decimal(&mut lives, lives_len, game.lives);
    let x = WIN_W - 8 - lives_len as i32 * 8;
    list.text(x, 4, COL_TEXT, &lives[..lives_len], 1);

    match game.state {
        State::Playing if game.paused => draw_message(list, b"PAUSED", b"P TO RESUME"),
        State::Playing => {}
        State::Won => {
            let (buf, len) = time_line(b"CLEAR TIME ", game.elapsed_ms);
            draw_message(list, b"YOU WIN!", &buf[..len]);
            list.text(
                (WIN_W - 16 * 8) / 2,
                186,
                COL_MESSAGE,
                b"SPACE TO RESTART",
                1,
            );
        }
        State::Lost => draw_message(list, b"GAME OVER", b"SPACE TO RESTART"),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let window = match Window::create(WIN_W as u16, WIN_H as u16, b"Breakout") {
        Ok(window) => window,
        Err(_) => syscall::exit(1),
    };
    let handle = window.handle();
    let list_buf = unsafe { &mut *LIST_BUF.get() };
    let mut list = DrawList::new(list_buf);
    let mut game = new_game();
    let mut last = match syscall::clock_millis() {
        Ok(now) => now,
        Err(_) => syscall::exit(1),
    };

    // Draw the first frame at once; later frames wait on the host frame clock.
    let mut first_frame = true;
    loop {
        if first_frame {
            first_frame = false;
        } else {
            let wait = match syscall::frame_ms() {
                Ok(wait) => wait,
                Err(_) => syscall::exit(1),
            };
            if wait > 0 && window.wait_event_timeout(wait).is_err() {
                syscall::exit(1);
            }
        }

        loop {
            match window.next_event() {
                Ok(Some(Event::Close)) => syscall::exit(0),
                Ok(Some(Event::Key(event))) => handle_key(&mut game, event),
                Ok(Some(Event::Mouse { x, buttons, .. })) => handle_mouse(&mut game, x, buttons),
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => syscall::exit(1),
            }
        }

        let now = match syscall::clock_millis() {
            Ok(now) => now,
            Err(_) => syscall::exit(1),
        };
        let dt = now.saturating_sub(last);
        last = now;
        if dt > 0 {
            step(&mut game, dt);
        }

        draw(&mut list, handle, &game);
        if list.submit().is_err() || window.present().is_err() {
            syscall::exit(1);
        }
    }
}
