use crate::app::state::{App, ScrollState};
use ratatui::layout::Rect;

impl ScrollState {
    pub(in crate::app) fn scroll_up(&mut self, lines: usize, smooth: bool) {
        if self.max == 0 || lines == 0 {
            return;
        }
        if !smooth {
            self.anim_target = None;
            self.anim_pos = None;
            let cur = self.anchor_top.unwrap_or(self.max).min(self.max);
            let next = cur.saturating_sub(lines);
            if next < self.max {
                self.anchor_top = Some(next);
            }
            return;
        }
        let cur_visual = self.anchor_top.unwrap_or(self.max).min(self.max);
        let base_target = self.anim_target.unwrap_or(cur_visual).min(self.max);
        let next_target = base_target.saturating_sub(lines);
        if self.anim_pos.is_none() {
            self.anim_pos = Some(cur_visual as f64);
        }
        self.anim_target = Some(next_target);
        self.step_smooth();
    }

    pub(in crate::app) fn scroll_down(&mut self, lines: usize, smooth: bool) {
        if self.anchor_top.is_none() && self.anim_target.is_none() {
            return;
        }
        if !smooth {
            self.anim_target = None;
            self.anim_pos = None;
            if let Some(cur) = self.anchor_top {
                let next = cur.min(self.max).saturating_add(lines);
                if next >= self.max {
                    self.anchor_top = None;
                } else {
                    self.anchor_top = Some(next);
                }
            }
            return;
        }
        let cur_visual = self.anchor_top.unwrap_or(self.max).min(self.max);
        let base_target = self.anim_target.unwrap_or(cur_visual).min(self.max);
        let next_target = base_target.saturating_add(lines).min(self.max);
        if self.anim_pos.is_none() {
            self.anim_pos = Some(cur_visual as f64);
        }
        self.anim_target = Some(next_target);
        self.step_smooth();
    }

    pub(in crate::app) fn step_smooth(&mut self) -> bool {
        if self.max == 0 {
            self.anim_target = None;
            self.anim_pos = None;
            self.anchor_top = None;
            return true;
        }
        let Some(raw_target) = self.anim_target else {
            self.anim_pos = None;
            return false;
        };
        let target = raw_target.min(self.max);
        let cur_pos = self
            .anim_pos
            .unwrap_or_else(|| self.anchor_top.unwrap_or(self.max).min(self.max) as f64);
        let diff = (target as f64) - cur_pos;
        if diff.abs() <= 0.35 {
            self.anim_target = None;
            self.anim_pos = None;
            self.anchor_top = if target >= self.max {
                None
            } else {
                Some(target)
            };
            return true;
        }
        let min_step = 0.55_f64.min(diff.abs());
        let step = if diff > 0.0 {
            (diff * 0.32).max(min_step).min(diff)
        } else {
            (diff * 0.32).min(-min_step).max(diff)
        };
        let next_pos = cur_pos + step;
        self.anim_pos = Some(next_pos);
        let snapped = next_pos.round().clamp(0.0, self.max as f64) as usize;
        let prev = self.anchor_top;
        if (next_pos - target as f64).abs() <= 0.35 {
            self.anim_target = None;
            self.anim_pos = None;
            self.anchor_top = if target >= self.max {
                None
            } else {
                Some(target)
            };
        } else {
            self.anchor_top = if snapped >= self.max && target >= self.max {
                None
            } else {
                Some(snapped.min(self.max.saturating_sub(1)))
            };
        }
        prev != self.anchor_top || self.anim_target.is_none()
    }

    pub(in crate::app) fn scroll_to_bottom(&mut self) {
        self.anchor_top = None;
        self.anim_target = None;
        self.anim_pos = None;
    }

    pub(in crate::app) fn is_scrolled_up(&self) -> bool {
        self.anchor_top.is_some_and(|top| top < self.max)
    }

    pub(in crate::app) fn sync_after_render(
        &mut self,
        max_scroll: usize,
        bottom_bar: Option<Rect>,
    ) {
        self.max = max_scroll;
        self.bottom_bar = bottom_bar;
        if self.anim_target.is_none() && self.anchor_top.is_some_and(|top| top >= self.max) {
            self.anchor_top = None;
        }
    }
}

impl App {
    pub(in crate::app) fn scroll_up(&mut self, lines: usize) {
        self.scroll.scroll_up(lines, self.config.smooth_scroll);
    }

    pub(in crate::app) fn scroll_down(&mut self, lines: usize) {
        self.scroll.scroll_down(lines, self.config.smooth_scroll);
    }

    pub(in crate::app) fn step_smooth_scroll(&mut self) -> bool {
        self.scroll.step_smooth()
    }

    pub(in crate::app) fn scroll_to_bottom(&mut self) {
        self.scroll.scroll_to_bottom();
    }

    pub(in crate::app) fn is_scrolled_up(&self) -> bool {
        self.scroll.is_scrolled_up()
    }
}
