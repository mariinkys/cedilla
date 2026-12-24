// SPDX-License-Identifier: GPL-3.0

//! Scrolls while text is being selected past the edges of the visible area.

use cosmic::iced::Rectangle;
use cosmic::iced::advanced::{Shell, mouse};
use cosmic::iced::time::{Duration, Instant};

/// Points per second for each point the mouse is outside the visible area, so
/// moving it further away scrolls faster.
const SPEED: f32 = 10.0;
/// Time between two steps.
const INTERVAL: Duration = Duration::from_millis(16);

#[derive(Debug, Default)]
pub(crate) struct AutoScroll {
    last_step: Option<Instant>,
}

impl AutoScroll {
    /// Call this on every redraw. If the mouse is above or below `viewport` and
    /// there is something left to scroll, returns the distance to scroll now and
    /// asks for another redraw to take the next step.
    pub(crate) fn step<Message>(
        &mut self,
        is_dragging: bool,
        bounds: Rectangle,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        now: Instant,
        shell: &mut Shell<'_, Message>,
    ) -> Option<f32> {
        let last_step = self.last_step.take();
        if !is_dragging {
            return None;
        }

        let point = cursor.land().position()?;
        let outside = distance_outside(point.y, viewport.y, viewport.height);
        // How much is left to scroll in each direction
        let up = (viewport.y - bounds.y).max(0.0);
        let down = (bounds.y + bounds.height - viewport.y - viewport.height).max(0.0);
        if (outside <= 0.0 || down < 1.0) && (outside >= 0.0 || up < 1.0) {
            return None;
        }

        // A late redraw shouldn't make the text jump
        let elapsed = last_step.map_or(INTERVAL, |last| {
            now.saturating_duration_since(last).min(INTERVAL * 3)
        });

        self.last_step = Some(now);
        shell.request_redraw_at(now + INTERVAL);
        Some((outside * SPEED * elapsed.as_secs_f32()).clamp(-up, down))
    }
}

/// How far `value` is from the segment that starts at `start`: negative before
/// it, positive after it and 0 inside.
pub(crate) fn distance_outside(value: f32, start: f32, length: f32) -> f32 {
    (value - start).min(0.0) + (value - start - length).max(0.0)
}
