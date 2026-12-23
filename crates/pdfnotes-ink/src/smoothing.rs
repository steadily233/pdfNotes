//! Input stabilization and curve smoothing for strokes.
//!
//! * [`Stabilizer`] reduces hand jitter while drawing: each raw pointer sample
//!   is pulled toward an exponentially smoothed position, which introduces a
//!   small, bounded lag in exchange for much calmer strokes.
//! * [`smooth_stroke`] refines the sampled polyline into a smooth curve when a
//!   stroke is committed (Chaikin corner cutting, endpoints preserved).

use crate::geometry::InkPoint;

/// Stabilizer strength used unless configured otherwise (0 = off, 0.9 = heavy).
///
/// The default is a gentle GoodNotes-like filter: hand jitter is damped, the
/// pen follows with a barely noticeable lag, and fast flicks catch up
/// immediately (see [`CATCH_UP_DISTANCE_PT`]). Users can change it in the
/// settings.
pub const DEFAULT_STABILIZER_STRENGTH: f32 = 0.35;
/// Distance (in points) between the raw pointer and the smoothed position above
/// which the stabilizer snaps to the raw position, so fast flicks stay
/// responsive instead of lagging behind.
pub const CATCH_UP_DISTANCE_PT: f32 = 14.0;
/// Upper bound for the stabilizer strength.
pub const MAX_STABILIZER_STRENGTH: f32 = 0.9;
/// Number of Chaikin refinement passes applied by [`smooth_stroke`].
pub const SMOOTHING_ITERATIONS: usize = 3;

/// Exponential input filter that turns jittery pointer samples into a calm
/// stroke. Strength 0 passes points through unchanged; higher values smooth
/// more but lag further behind the pointer.
#[derive(Debug, Clone, PartialEq)]
pub struct Stabilizer {
    strength: f32,
    current: Option<InkPoint>,
}

impl Stabilizer {
    /// Creates a stabilizer with the given strength, clamped to
    /// `0.0..=MAX_STABILIZER_STRENGTH`. Non-finite values fall back to the default.
    pub fn new(strength: f32) -> Self {
        let strength = if strength.is_finite() {
            strength.clamp(0.0, MAX_STABILIZER_STRENGTH)
        } else {
            DEFAULT_STABILIZER_STRENGTH
        };
        Self {
            strength,
            current: None,
        }
    }

    /// Effective strength.
    pub fn strength(&self) -> f32 {
        self.strength
    }

    /// Forgets the current smoothed position; the next sample passes through.
    pub fn reset(&mut self) {
        self.current = None;
    }

    /// Feeds one raw pointer sample and returns the stabilized position.
    ///
    /// A small exponential filter (`strength`) removes hand jitter; when the
    /// pointer jumps further than [`CATCH_UP_DISTANCE_PT`] away from the
    /// smoothed position (a fast flick), it snaps to the raw position so the
    /// stroke never lags noticeably behind the pen.
    pub fn push(&mut self, raw: InkPoint) -> InkPoint {
        let alpha = 1.0 - self.strength;
        let next = match self.current {
            None => raw,
            Some(previous) => {
                if previous.distance_to(raw) > CATCH_UP_DISTANCE_PT {
                    raw
                } else {
                    InkPoint::new(
                        previous.x + (raw.x - previous.x) * alpha,
                        previous.y + (raw.y - previous.y) * alpha,
                    )
                }
            }
        };
        self.current = Some(next);
        next
    }
}

/// Refines a sampled polyline into a smooth curve using Chaikin corner
/// cutting. Endpoints are preserved, strokes with fewer than three points are
/// returned unchanged, and all resulting points stay within the input's
/// bounding box. Each pass doubles the point count.
pub fn smooth_stroke(points: &[InkPoint]) -> Vec<InkPoint> {
    let mut result = points.to_vec();
    if result.len() < 3 {
        return result;
    }
    for _ in 0..SMOOTHING_ITERATIONS {
        let mut next = Vec::with_capacity(result.len() * 2);
        next.push(result[0]);
        for pair in result.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            next.push(InkPoint::new(
                a.x * 0.75 + b.x * 0.25,
                a.y * 0.75 + b.y * 0.25,
            ));
            next.push(InkPoint::new(
                a.x * 0.25 + b.x * 0.75,
                a.y * 0.25 + b.y * 0.75,
            ));
        }
        next.push(result[result.len() - 1]);
        result = next;
    }
    result
}

/// Applies the same Chaikin interpolation as [`smooth_stroke`] to a sequence of
/// scalar values (e.g. pressures), so that it stays aligned with the smoothed
/// points (same length, same endpoints).
pub fn smooth_scalars(values: &[f32]) -> Vec<f32> {
    let mut result = values.to_vec();
    if result.len() < 3 {
        return result;
    }
    for _ in 0..SMOOTHING_ITERATIONS {
        let mut next = Vec::with_capacity(result.len() * 2);
        next.push(result[0]);
        for pair in result.windows(2) {
            next.push(pair[0] * 0.75 + pair[1] * 0.25);
            next.push(pair[0] * 0.25 + pair[1] * 0.75);
        }
        next.push(result[result.len() - 1]);
        result = next;
    }
    result
}
