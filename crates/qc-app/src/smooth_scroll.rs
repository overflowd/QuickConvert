//! Lightweight exponential-decay smooth scrolling wrapper for `iced::widget::Scrollable`.
//!
//! Intercepts discrete mouse-wheel `ScrollDelta::Lines` events and eases them into
//! frame-rate-independent `ScrollDelta::Pixels` steps across `RedrawRequested` frames,
//! returning to 0% idle CPU as soon as the glide settles. Precision touchpad `Pixels`
//! events and Ctrl+wheel interactions pass straight through unmodified.

use iced::advanced::layout::{self, Layout};
use iced::advanced::mouse;
use iced::advanced::overlay;
use iced::advanced::renderer;
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{Clipboard, Shell};
use iced::{keyboard, window, Element, Event, Length, Rectangle, Size, Vector};
use std::time::Instant;

/// Target pixels per reported mouse-wheel line (~150 px per standard 3-line Windows notch).
const PIXELS_PER_LINE: f32 = 50.0;
/// Exponential decay rate (1/s): ~90% settled in ~95 ms for crisp, responsive gliding.
const SMOOTH_DECAY_RATE: f32 = 24.0;
/// Snap remaining sub-pixel glide to zero below this threshold so redraws stop cleanly.
const STOP_EPSILON: f32 = 0.5;
/// Cap per-frame delta time to avoid jumps after stalls.
const MAX_DT_SECS: f32 = 0.05;
/// Nominal first-frame step so the initial wheel notch begins gliding with zero frame delay.
const INITIAL_STEP_DT_SECS: f32 = 1.0 / 60.0;
/// Cap accumulated wheel momentum so rapid spinning stays responsive.
const MAX_REMAINING_PX: f32 = 2400.0;

#[derive(Debug, Default)]
struct State {
    remaining_x: f32,
    remaining_y: f32,
    last_frame: Option<Instant>,
    modifiers: keyboard::Modifiers,
}

impl State {
    fn has_pending(&self) -> bool {
        self.remaining_x != 0.0 || self.remaining_y != 0.0
    }

    fn clear(&mut self) {
        self.remaining_x = 0.0;
        self.remaining_y = 0.0;
        self.last_frame = None;
    }

    fn add_impulse(&mut self, dx: f32, dy: f32) {
        if dx != 0.0 {
            if self.remaining_x.signum() != dx.signum() && self.remaining_x != 0.0 {
                self.remaining_x = 0.0;
            }
            self.remaining_x = (self.remaining_x + dx).clamp(-MAX_REMAINING_PX, MAX_REMAINING_PX);
        }
        if dy != 0.0 {
            if self.remaining_y.signum() != dy.signum() && self.remaining_y != 0.0 {
                self.remaining_y = 0.0;
            }
            self.remaining_y = (self.remaining_y + dy).clamp(-MAX_REMAINING_PX, MAX_REMAINING_PX);
        }
    }

    fn advance(&mut self, now: Instant) -> Option<(f32, f32)> {
        if !self.has_pending() {
            return None;
        }
        if self.last_frame == Some(now) {
            return None;
        }

        let dt = match self.last_frame {
            Some(prev) => now
                .saturating_duration_since(prev)
                .as_secs_f32()
                .clamp(0.001, MAX_DT_SECS),
            None => INITIAL_STEP_DT_SECS,
        };
        self.last_frame = Some(now);

        let alpha = 1.0 - (-SMOOTH_DECAY_RATE * dt).exp();
        let step_x = take_axis_step(&mut self.remaining_x, alpha);
        let step_y = take_axis_step(&mut self.remaining_y, alpha);

        if !self.has_pending() {
            self.last_frame = None;
        }

        Some((step_x, step_y))
    }
}

fn take_axis_step(remaining: &mut f32, alpha: f32) -> f32 {
    if *remaining == 0.0 {
        return 0.0;
    }
    if remaining.abs() <= STOP_EPSILON {
        let step = *remaining;
        *remaining = 0.0;
        return step;
    }
    let step = *remaining * alpha;
    *remaining -= step;
    if remaining.abs() <= STOP_EPSILON {
        let final_step = step + *remaining;
        *remaining = 0.0;
        final_step
    } else {
        step
    }
}

/// Wraps a `scrollable` element to smooth discrete mouse-wheel line jumps.
pub fn smooth_scroll<'a, Message, Theme, Renderer>(
    inner: impl Into<Element<'a, Message, Theme, Renderer>>,
) -> Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: iced::advanced::Renderer + 'a,
{
    Element::new(SmoothScroll {
        inner: inner.into(),
    })
}

struct SmoothScroll<'a, Message, Theme, Renderer> {
    inner: Element<'a, Message, Theme, Renderer>,
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for SmoothScroll<'_, Message, Theme, Renderer>
where
    Renderer: iced::advanced::Renderer,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.inner)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.inner));
    }

    fn size(&self) -> Size<Length> {
        self.inner.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.inner.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.inner
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.inner
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();

        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                state.modifiers = *modifiers;
            }
            Event::Mouse(mouse::Event::ButtonPressed(_)) | Event::Touch(_) => {
                state.clear();
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if cursor.is_over(layout.bounds()) && !state.modifiers.control() {
                    match *delta {
                        mouse::ScrollDelta::Lines { x, y } => {
                            let (dx, dy) = if state.modifiers.shift() {
                                (y, x)
                            } else {
                                (x, y)
                            };
                            state.add_impulse(dx * PIXELS_PER_LINE, dy * PIXELS_PER_LINE);
                            shell.capture_event();
                            shell.request_redraw();
                            return;
                        }
                        mouse::ScrollDelta::Pixels { .. } => {
                            state.clear();
                        }
                    }
                }
            }
            Event::Window(window::Event::RedrawRequested(now)) if state.has_pending() => {
                if let Some((step_x, step_y)) = state.advance(*now) {
                    let synthetic_event = Event::Mouse(mouse::Event::WheelScrolled {
                        delta: mouse::ScrollDelta::Pixels {
                            x: step_x,
                            y: step_y,
                        },
                    });
                    let mut synthetic_messages = Vec::new();
                    let mut synthetic_shell = Shell::new(&mut synthetic_messages);

                    self.inner.as_widget_mut().update(
                        &mut tree.children[0],
                        &synthetic_event,
                        layout,
                        mouse::Cursor::Available(layout.bounds().center()),
                        renderer,
                        clipboard,
                        &mut synthetic_shell,
                        viewport,
                    );

                    let scrolled_or_active = synthetic_shell.is_event_captured();
                    let layout_invalid = synthetic_shell.is_layout_invalid();
                    let widgets_invalid = synthetic_shell.are_widgets_invalid();
                    let redraw_req = synthetic_shell.redraw_request();
                    drop(synthetic_shell);

                    for msg in synthetic_messages {
                        shell.publish(msg);
                    }
                    if layout_invalid {
                        shell.invalidate_layout();
                    }
                    if widgets_invalid {
                        shell.invalidate_widgets();
                    }
                    shell.request_redraw_at(redraw_req);

                    if !scrolled_or_active {
                        state.clear();
                    } else if state.has_pending() {
                        shell.request_redraw();
                    }
                } else if state.has_pending() {
                    shell.request_redraw();
                }
            }
            _ => {}
        }

        self.inner.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.inner.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.inner.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'a, Message, Theme, Renderer>> {
        self.inner.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn wheel_impulse_eases_smoothly_and_converges_to_exact_total() {
        let mut state = State::default();
        let target = -3.0 * PIXELS_PER_LINE;
        state.add_impulse(0.0, target);

        let mut now = Instant::now();
        let mut total_y = 0.0;
        let mut frames = 0;

        while state.has_pending() && frames < 120 {
            let (sx, sy) = state.advance(now).expect("pending glide must emit step");
            assert_eq!(sx, 0.0);
            assert!(sy < 0.0);
            total_y += sy;
            frames += 1;
            now += Duration::from_micros(16_667);
        }

        assert!(!state.has_pending(), "glide must settle cleanly");
        assert!(
            (4..=30).contains(&frames),
            "expected smooth multi-frame glide, got {frames}"
        );
        assert!((total_y - target).abs() < 1e-3, "total {total_y} != target {target}");
    }

    #[test]
    fn reversing_direction_cancels_opposing_momentum() {
        let mut state = State::default();
        state.add_impulse(0.0, -200.0);
        state.add_impulse(0.0, 114.0);
        assert_eq!(state.remaining_y, 114.0);
    }

    #[test]
    fn rapid_same_direction_impulses_clamp_to_max() {
        let mut state = State::default();
        for _ in 0..50 {
            state.add_impulse(0.0, -114.0);
        }
        assert_eq!(state.remaining_y, -MAX_REMAINING_PX);
    }

    #[test]
    fn duplicate_frame_timestamp_does_not_double_step() {
        let mut state = State::default();
        state.add_impulse(0.0, -114.0);
        let t0 = Instant::now();
        assert!(state.advance(t0).is_some());
        assert!(state.advance(t0).is_none());
    }

    #[test]
    fn smoothing_is_frame_rate_independent() {
        let run_for_150ms = |step_us: u64| {
            let mut state = State::default();
            state.add_impulse(0.0, -114.0);
            let mut now = Instant::now();
            let mut moved = 0.0;
            // First tick initializes last_frame at t=0 with nominal 16.67ms step;
            // instead test pure dt progression after an initial zero-elapsed anchor.
            state.last_frame = Some(now);
            let mut elapsed = 0u64;
            while elapsed < 150_000 && state.has_pending() {
                now += Duration::from_micros(step_us);
                elapsed += step_us;
                if let Some((_, sy)) = state.advance(now) {
                    moved += sy;
                }
            }
            moved
        };

        let at_60hz = run_for_150ms(16_667);
        let at_144hz = run_for_150ms(6_944);
        assert!(
            (at_60hz - at_144hz).abs() < 3.0,
            "60Hz ({at_60hz}) and 144Hz ({at_144hz}) should match closely"
        );
    }
}
