//! Handwriting annotation model and tool state machine.
//!
//! Contains the GUI-independent logic of the drawing tools: pen, highlighter,
//! object eraser and lasso (select / move / delete), undo/redo and hit
//! testing. Geometry is expressed in page coordinates (PDF points, origin at
//! the top-left of the page). The desktop shell feeds pointer events into
//! [`InkCanvas`] and paints the resulting [`Stroke`]s.

pub mod canvas;
pub mod geometry;
pub mod highlight;
pub mod image;
pub mod outline;
pub mod ribbon;
pub mod shapes;
pub mod smoothing;
pub mod stroke;

pub use canvas::{
    ERASER_RADIUS_PT, EraserMode, InkCanvas, LASSO_MIN_STEP_PT, MAX_HIGHLIGHTER_ALPHA, MAX_UNDO,
    MIN_HIGHLIGHTER_ALPHA, MIN_POINT_DISTANCE_PT, SELECTION_HIT_TOLERANCE_PT, Tool, palettes,
};
pub use geometry::InkPoint;
pub use highlight::{HIGHLIGHT_LINE_PAD_PT, snap_highlighter_to_lines};
pub use image::{ImageElement, ImageFormat};
pub use outline::{Outline, stroke_fill_path, stroke_outline};
pub use shapes::{MIN_SHAPE_SIZE_PT, ShapeKind, shape_points};
pub use smoothing::{CATCH_UP_DISTANCE_PT, DEFAULT_STABILIZER_STRENGTH, Stabilizer, smooth_stroke};
pub use stroke::{Rgba8, Stroke, StrokeId, StrokeKind, StrokeSize, StrokeStyle};
