use crate::app::state::App;

impl App {
    pub(in crate::app) fn scroll_up(&mut self, lines: usize) {
        if self.scroll.max == 0 || lines == 0 {
            return;
        }
        if !self.config.smooth_scroll {
            self.scroll.anim_target = None;
            self.scroll.anim_pos = None;
            let cur = self
                .scroll
                .anchor_top
                .unwrap_or(self.scroll.max)
                .min(self.scroll.max);
            let next = cur.saturating_sub(lines);
            if next < self.scroll.max {
                self.scroll.anchor_top = Some(next);
            }
            return;
        }
        let cur_visual = self
            .scroll
            .anchor_top
            .unwrap_or(self.scroll.max)
            .min(self.scroll.max);
        let base_target = self
            .scroll
            .anim_target
            .unwrap_or(cur_visual)
            .min(self.scroll.max);
        let next_target = base_target.saturating_sub(lines);
        if self.scroll.anim_pos.is_none() {
            self.scroll.anim_pos = Some(cur_visual as f64);
        }
        self.scroll.anim_target = Some(next_target);
        self.step_smooth_scroll();
    }

    pub(in crate::app) fn scroll_down(&mut self, lines: usize) {
        if self.scroll.anchor_top.is_none() && self.scroll.anim_target.is_none() {
            return;
        }
        if !self.config.smooth_scroll {
            self.scroll.anim_target = None;
            self.scroll.anim_pos = None;
            if let Some(cur) = self.scroll.anchor_top {
                let next = cur.min(self.scroll.max).saturating_add(lines);
                if next >= self.scroll.max {
                    self.scroll.anchor_top = None;
                } else {
                    self.scroll.anchor_top = Some(next);
                }
            }
            return;
        }
        let cur_visual = self
            .scroll
            .anchor_top
            .unwrap_or(self.scroll.max)
            .min(self.scroll.max);
        let base_target = self
            .scroll
            .anim_target
            .unwrap_or(cur_visual)
            .min(self.scroll.max);
        let next_target = base_target.saturating_add(lines).min(self.scroll.max);
        if self.scroll.anim_pos.is_none() {
            self.scroll.anim_pos = Some(cur_visual as f64);
        }
        self.scroll.anim_target = Some(next_target);
        self.step_smooth_scroll();
    }

    pub(in crate::app) fn step_smooth_scroll(&mut self) -> bool {
        if self.scroll.max == 0 {
            self.scroll.anim_target = None;
            self.scroll.anim_pos = None;
            self.scroll.anchor_top = None;
            return true;
        }
        let Some(raw_target) = self.scroll.anim_target else {
            self.scroll.anim_pos = None;
            return false;
        };
        let target = raw_target.min(self.scroll.max);
        let cur_pos = self.scroll.anim_pos.unwrap_or_else(|| {
            self.scroll
                .anchor_top
                .unwrap_or(self.scroll.max)
                .min(self.scroll.max) as f64
        });
        let diff = (target as f64) - cur_pos;
        if diff.abs() <= 0.35 {
            self.scroll.anim_target = None;
            self.scroll.anim_pos = None;
            self.scroll.anchor_top = if target >= self.scroll.max {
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
        self.scroll.anim_pos = Some(next_pos);
        let snapped = next_pos.round().clamp(0.0, self.scroll.max as f64) as usize;
        let prev = self.scroll.anchor_top;
        if (next_pos - target as f64).abs() <= 0.35 {
            self.scroll.anim_target = None;
            self.scroll.anim_pos = None;
            self.scroll.anchor_top = if target >= self.scroll.max {
                None
            } else {
                Some(target)
            };
        } else {
            self.scroll.anchor_top = if snapped >= self.scroll.max && target >= self.scroll.max {
                None
            } else {
                Some(snapped.min(self.scroll.max.saturating_sub(1)))
            };
        }
        prev != self.scroll.anchor_top || self.scroll.anim_target.is_none()
    }

    pub(in crate::app) fn scroll_to_bottom(&mut self) {
        self.scroll.anchor_top = None;
        self.scroll.anim_target = None;
        self.scroll.anim_pos = None;
    }

    pub(in crate::app) fn is_scrolled_up(&self) -> bool {
        self.scroll
            .anchor_top
            .is_some_and(|top| top < self.scroll.max)
    }
}
