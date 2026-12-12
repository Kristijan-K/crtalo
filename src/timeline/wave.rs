//! How far a threads-style track sways sideways at a height, fading out at bends so
//! curves still meet their dots. Moved mechanically from timeline.rs; fnv,
//! nearest_bend and wave_from stay private to this module.

use super::{Layout, Timeline, WAVE_AMPLITUDE, WAVE_BLEND, WAVE_PERIOD};

/// A hash of a track's id (FNV-1a), which gives each thread its own phase.
fn fnv(text: &str) -> u32 {
    text.bytes().fold(0x811c_9dc5u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

/// How far a thread sways sideways at a height. It is full strength away from bends and fades to
/// nothing at them, so curves still meet their dots.
pub(super) fn wave_offset(id: &str, y: f32, bends: &[(f32, f32)]) -> f32 {
    wave_from(id, y, nearest_bend(bends, y))
}

/// How far a height is from the nearest bend: infinitely far when there are no bends.
fn nearest_bend(bends: &[(f32, f32)], y: f32) -> f32 {
    bends
        .iter()
        .map(|&(lo, hi)| {
            if y < lo {
                lo - y
            } else if y > hi {
                y - hi
            } else {
                0.0
            }
        })
        .fold(f32::INFINITY, f32::min)
}

/// The sway of a thread with this id, at a height that is `nearest` units from a bend.
fn wave_from(id: &str, y: f32, nearest: f32) -> f32 {
    let weight = (nearest / WAVE_BLEND).min(1.0);
    let phase = (fnv(id) % 6283) as f32 / 1000.0;
    WAVE_AMPLITUDE * (std::f32::consts::TAU * y / WAVE_PERIOD + phase).sin() * weight
}

/// The sway of a track's line at a height. While the track walks with another, both sway with the
/// partner's thread and the bends of both, so they move together and do not tangle.
pub(super) fn sway(lay: &Layout, tl: &Timeline, track: usize, y: f32) -> f32 {
    match lay.walking_with(track, y) {
        Some(with) => {
            let near = nearest_bend(&lay.bends[with], y).min(nearest_bend(&lay.bends[track], y));
            wave_from(&tl.tracks[with].id, y, near)
        }
        None => wave_offset(&tl.tracks[track].id, y, &lay.bends[track]),
    }
}
