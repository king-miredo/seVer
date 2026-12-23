//! Bouncing balls demo app.
//!
//! Draws colored balls that bounce off the window edges. The millisecond clock
//! drives the motion, and each frame waits for an event or the next 16 ms
//! frame with the `window_wait_event` timeout. Physics uses the real elapsed
//! time, so the balls move at the same speed on a fast or slow host.

#![no_std]
#![no_main]

use sver_sdk::abi::draw::rgb;
use sver_sdk::abi::syscall;
use sver_sdk::{DrawList, Event, LIST_WORDS, StaticCell, Window, entry};

entry!();

const WIN_W: i32 = 400;
const WIN_H: i32 = 240;
const FRAME_MS: u64 = 16;
const MAX_DT_MS: u64 = 100;
const BALLS: usize = 8;
/// Fractional bits for ball positions and speeds. One pixel is `1 << 16`, and
/// a speed is in pixels per millisecond scaled by the same factor.
const Q: i32 = 16;

const COLORS: [u32; BALLS] = [
    rgb(255, 72, 72),
    rgb(255, 160, 40),
    rgb(250, 224, 64),
    rgb(96, 220, 96),
    rgb(64, 200, 255),
    rgb(96, 128, 255),
    rgb(200, 96, 255),
    rgb(255, 96, 190),
];

#[derive(Clone, Copy)]
struct Ball {
    x: i32,
    y: i32,
    vx: i32,
    vy: i32,
    r: i32,
    color: u32,
}

static LIST_BUF: StaticCell<[u32; LIST_WORDS]> = StaticCell::new([0; LIST_WORDS]);

fn next_rand(seed: &mut u32) -> u32 {
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    *seed >> 8
}

fn init_balls() -> [Ball; BALLS] {
    let mut seed = 0x1234_5678u32;
    let mut balls = [Ball {
        x: 0,
        y: 0,
        vx: 0,
        vy: 0,
        r: 1,
        color: 0,
    }; BALLS];
    for (index, ball) in balls.iter_mut().enumerate() {
        let r = 10 + (index % 4) as i32 * 2;
        let xmin = r << Q;
        let xmax = (WIN_W - r) << Q;
        let ymin = r << Q;
        let ymax = (WIN_H - r) << Q;
        ball.r = r;
        ball.color = COLORS[index];
        ball.x = xmin + (next_rand(&mut seed) as i32 % (xmax - xmin));
        ball.y = ymin + (next_rand(&mut seed) as i32 % (ymax - ymin));
        let speed = 2_600 + (next_rand(&mut seed) % 3_000) as i32;
        ball.vx = if next_rand(&mut seed) & 1 == 0 {
            speed
        } else {
            -speed
        };
        ball.vy = if next_rand(&mut seed) & 1 == 0 {
            speed
        } else {
            -speed
        };
    }
    balls
}

/// Move every ball by the real elapsed time `dt_ms` and bounce it off the
/// window edges.
fn step(balls: &mut [Ball; BALLS], dt_ms: u64) {
    let dt = dt_ms.min(MAX_DT_MS) as i64;
    for ball in balls.iter_mut() {
        ball.x += (i64::from(ball.vx) * dt) as i32;
        ball.y += (i64::from(ball.vy) * dt) as i32;
        let xmin = ball.r << Q;
        let xmax = (WIN_W - ball.r) << Q;
        if ball.x < xmin {
            ball.x = xmin;
            ball.vx = ball.vx.abs();
        } else if ball.x > xmax {
            ball.x = xmax;
            ball.vx = -ball.vx.abs();
        }
        let ymin = ball.r << Q;
        let ymax = (WIN_H - ball.r) << Q;
        if ball.y < ymin {
            ball.y = ymin;
            ball.vy = ball.vy.abs();
        } else if ball.y > ymax {
            ball.y = ymax;
            ball.vy = -ball.vy.abs();
        }
    }
}

/// Floor of the square root of a small non-negative number.
fn isqrt(n: i32) -> i32 {
    let mut x = 0;
    while (x + 1) * (x + 1) <= n {
        x += 1;
    }
    x
}

/// Draw one ball as horizontal 2 px rows.
fn draw_ball(list: &mut DrawList, ball: &Ball) {
    let cx = ball.x >> Q;
    let cy = ball.y >> Q;
    let r = ball.r;
    for row in 0..r {
        let dy = row * 2 + 1 - r;
        let half = isqrt(r * r - dy * dy);
        if half > 0 {
            list.fill(cx - half, cy - r + row * 2, (half * 2) as u32, 2, ball.color);
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn sver_main() -> ! {
    let window = match Window::create(WIN_W as u16, WIN_H as u16, b"Bouncing Balls") {
        Ok(window) => window,
        Err(_) => syscall::exit(1),
    };
    let handle = window.handle();
    let list_buf = unsafe { &mut *LIST_BUF.get() };
    let mut list = DrawList::new(list_buf);
    let mut balls = init_balls();
    let mut last = match syscall::clock_millis() {
        Ok(now) => now,
        Err(_) => syscall::exit(1),
    };
    let mut next_frame = last + FRAME_MS;

    loop {
        loop {
            match window.next_event() {
                Ok(Some(Event::Close)) => syscall::exit(0),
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
            step(&mut balls, dt);
        }

        list.begin(handle);
        list.fill(0, 0, WIN_W as u32, WIN_H as u32, rgb(16, 20, 36));
        for ball in &balls {
            draw_ball(&mut list, ball);
        }
        if list.submit().is_err() || window.present().is_err() {
            syscall::exit(1);
        }

        let now = match syscall::clock_millis() {
            Ok(now) => now,
            Err(_) => syscall::exit(1),
        };
        let wait = next_frame.saturating_sub(now);
        if wait > 0 && window.wait_event_timeout(wait as u32).is_err() {
            syscall::exit(1);
        }

        let now = match syscall::clock_millis() {
            Ok(now) => now,
            Err(_) => syscall::exit(1),
        };
        while next_frame <= now {
            next_frame += FRAME_MS;
        }
    }
}
