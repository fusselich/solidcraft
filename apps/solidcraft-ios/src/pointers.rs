//! The window's touches from winit's iOS backend, for the app's raw pointer stream
//! (`solidcraft_ui_egui::input_sources`, docs/input-sources.md). egui-winit makes egui's own touch
//! events from the same window events; this keeps what they drop: whether a contact is the Apple
//! Pencil or a finger, its force and the Pencil's altitude.
//!
//! The source comes from the platform: winit's iOS backend gives a touch an altitude angle only
//! when UIKit reports its `UITouch.type` as `.pencil`, so a touch with one is the Pencil's.

use std::time::Instant;

use egui::Pos2;
use solidcraft_ui_egui::input_sources::{MAX_CONTACTS, Phase, PointerEvent, PointerFrame, Source, Tilt};
use winit::event::{Force, TouchPhase, WindowEvent};

/// The window's touches since the last frame.
pub struct Pointers {
    frame: PointerFrame,
    start: Instant,
    /// The touches down now, first first: the first is the primary one.
    touches: Vec<u64>,
}

impl Default for Pointers {
    fn default() -> Self {
        Self { frame: PointerFrame::default(), start: Instant::now(), touches: Vec::new() }
    }
}

/// A position in physical pixels, in points; `None` if it is not a usable number.
fn points(x: f64, y: f64, pixels_per_point: f32) -> Option<Pos2> {
    let scale = f64::from(pixels_per_point);
    if !(scale.is_finite() && scale > 0.0) {
        return None;
    }
    let pos = Pos2::new((x / scale) as f32, (y / scale) as f32);
    pos.is_finite().then_some(pos)
}

impl Pointers {
    /// Note one window event of the main window.
    pub fn note(&mut self, event: &WindowEvent, pixels_per_point: f32) {
        let time = self.start.elapsed().as_secs_f64();
        match event {
            WindowEvent::Touch(touch) => {
                let Some(pos) = points(touch.location.x, touch.location.y, pixels_per_point) else { return };
                let phase = match touch.phase {
                    TouchPhase::Started => Phase::Down,
                    TouchPhase::Moved => Phase::Move,
                    TouchPhase::Ended => Phase::Up,
                    TouchPhase::Cancelled => Phase::Cancel,
                };
                if phase == Phase::Down && !self.touches.contains(&touch.id) && self.touches.len() < MAX_CONTACTS {
                    self.touches.push(touch.id);
                }
                let is_primary = self.touches.first() == Some(&touch.id);
                if matches!(phase, Phase::Up | Phase::Cancel) {
                    self.touches.retain(|t| *t != touch.id);
                }
                let altitude = match touch.force {
                    Some(Force::Calibrated { altitude_angle: Some(a), .. }) => Some(a),
                    _ => None,
                };
                let source = if altitude.is_some() { Source::Pen } else { Source::Touch };
                // The same bits, so every winit id stays its own (ids past i64::MAX turn negative).
                let id = i64::from_ne_bytes(touch.id.to_ne_bytes());
                let mut e = PointerEvent::new(source, id, phase, pos, time);
                e.is_primary = is_primary;
                e.buttons = u16::from(matches!(phase, Phase::Down | Phase::Move));
                e.button = matches!(phase, Phase::Down | Phase::Up).then_some(0);
                e.sample.pressure = touch.force.map(|f| f.normalized() as f32);
                if let Some(a) = altitude {
                    e.sample.tilt = Tilt { altitude: Some(a as f32), ..Tilt::default() };
                }
                self.frame.push(e);
                // egui-winit gives the same touch egui's id from winit's.
                self.frame.note_touch_source(egui::TouchId::from(touch.id), source);
            }
            WindowEvent::Focused(false) => {
                self.touches.clear();
                self.frame.lost = true;
            }
            _ => {}
        }
    }

    /// The events since the last frame, once.
    pub fn take(&mut self) -> PointerFrame {
        std::mem::take(&mut self.frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceId, Touch};

    fn touch(id: u64, phase: TouchPhase, force: Option<Force>) -> WindowEvent {
        WindowEvent::Touch(Touch { device_id: DeviceId::dummy(), phase, location: PhysicalPosition::new(20.0, 10.0), force, id })
    }

    #[test]
    fn a_touch_with_an_altitude_is_the_pencil_and_one_without_a_finger() {
        let mut p = Pointers::default();
        let pencil = Force::Calibrated { force: 1.0, max_possible_force: 4.0, altitude_angle: Some(1.2) };
        p.note(&touch(1, TouchPhase::Started, Some(pencil)), 2.0);
        p.note(&touch(2, TouchPhase::Started, Some(Force::Calibrated { force: 0.0, max_possible_force: 0.0, altitude_angle: None })), 2.0);
        let f = p.take();
        assert_eq!(f.events[0].source, Source::Pen);
        assert_eq!(f.events[1].source, Source::Touch);
        assert_eq!(f.events[0].sample.pos, egui::pos2(10.0, 5.0));
        assert!(f.events[0].is_primary && !f.events[1].is_primary);
        assert_eq!(f.touch_sources, vec![(egui::TouchId::from(1u64), Source::Pen), (egui::TouchId::from(2u64), Source::Touch)]);
        assert!(p.take().is_empty());
    }
}
