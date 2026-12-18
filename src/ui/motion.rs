//! Motion toolkit: damped springs for the bars, plus a few presets.
//!
//! A spring keeps its position and velocity in egui's memory and chases a
//! target every frame, so bars slide in with a little overshoot and
//! settle, and the palette opens and closes without a jump. A spring
//! that was not asked for last frame starts over from its `from` value,
//! so a bar that was hidden slides in afresh when it comes back.

use egui::{Context, Id};

#[derive(Clone, Copy)]
struct SpringState {
    pos: f32,
    vel: f32,
    last_pass: u64,
}

/// Step a damped spring toward `target` and return its position.
pub fn spring(ctx: &Context, key: Id, from: f32, target: f32, stiffness: f32, damping: f32) -> f32 {
    let pass = ctx.cumulative_pass_nr();
    let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.05);
    let saved = ctx.data_mut(|d| d.get_temp::<SpringState>(key));
    let mut st = match saved {
        Some(s) if pass <= s.last_pass + 1 => s,
        _ => SpringState {
            pos: from,
            vel: 0.0,
            last_pass: pass,
        },
    };
    let steps = 4;
    let h = dt / steps as f32;
    for _ in 0..steps {
        let accel = -stiffness * (st.pos - target) - damping * st.vel;
        st.vel += accel * h;
        st.pos += st.vel * h;
    }
    st.last_pass = pass;
    if (st.pos - target).abs() > 0.0005 || st.vel.abs() > 0.005 {
        ctx.request_repaint();
    } else {
        st.pos = target;
        st.vel = 0.0;
    }
    ctx.data_mut(|d| d.insert_temp(key, st));
    st.pos
}

/// A bar arriving: 0 → 1 with a lively overshoot. Use `(1 - t)` as the
/// distance still to travel and `t` (clamped) as the opacity.
pub fn slide_in(ctx: &Context, name: &str, from: f32) -> f32 {
    spring(ctx, Id::unique(("slide-in", name)), from, 1.0, 320.0, 21.0)
}

/// A bar that comes and goes: springs toward 1 while `shown`, toward 0 while
/// hidden, with the same lively overshoot as [`slide_in`].
pub fn present(ctx: &Context, name: &str, shown: bool) -> f32 {
    let target = if shown { 1.0 } else { 0.0 };
    spring(ctx, Id::unique(("present", name)), 0.0, target, 320.0, 21.0)
}

/// A panel opening (`open`) or closing: 0 → 1 without overshoot.
pub fn reveal(ctx: &Context, name: &str, open: bool) -> f32 {
    let target = if open { 1.0 } else { 0.0 };
    spring(ctx, Id::unique(("reveal", name)), 0.0, target, 380.0, 39.0)
}

/// A drawer sliding open (`open`) or shut: quick and without overshoot, so a
/// palette feels attached to the button that opens it. The ink ledge sizes
/// its frame from this one value, so the bar and everything on it move in
/// the same frame.
pub fn drawer(ctx: &Context, name: &str, open: bool) -> f32 {
    let target = if open { 1.0 } else { 0.0 };
    spring(ctx, Id::unique(("drawer", name)), 0.0, target, 560.0, 46.0)
}
