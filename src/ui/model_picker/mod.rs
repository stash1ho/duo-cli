use crate::config::AppConfig;
use crate::store::{
    compose_agy_model_id, default_agy_role_effort, is_agy_orchestrator_model,
    resolve_agy_orchestrator_acp_id, split_agy_model_effort,
};
use crate::theme::Theme;
use crate::types::{truncate_chars, AgentKind, ModelOption};
use crate::ui::chat_list::centered_rect;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, List, ListItem, ListState, Paragraph};
use ratatui::Frame;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OrchPickerField {
    #[default]
    PlannerModel,
    PlannerEffort,
    ExecutorModel,
    ExecutorEffort,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgyModelSelection {
    Single {
        model_id: String,
        effort: String,
    },
    Orchestrator {
        acp_model_id: String,
        planner_base: String,
        planner_effort: String,
        executor_base: String,
        executor_effort: String,
    },
}

#[derive(Debug)]
pub struct ModelPickerState {
    pub open: bool,
    pub active_tab: AgentKind,
    pub agy_models: Vec<ModelOption>,
    pub codex_models: Vec<ModelOption>,
    pub agy_idx: usize,
    pub codex_idx: usize,
    pub agy_effort_idx: usize,
    pub codex_effort_idx: usize,
    pub orch_focus: OrchPickerField,
    pub orch_planner_idx: usize,
    pub orch_planner_effort_idx: usize,
    pub orch_executor_idx: usize,
    pub orch_executor_effort_idx: usize,
}

impl Default for ModelPickerState {
    fn default() -> Self {
        Self {
            open: false,
            active_tab: AgentKind::Gemini,
            agy_models: Vec::new(),
            codex_models: Vec::new(),
            agy_idx: 0,
            codex_idx: 0,
            agy_effort_idx: 0,
            codex_effort_idx: 2,
            orch_focus: OrchPickerField::PlannerModel,
            orch_planner_idx: 0,
            orch_planner_effort_idx: 0,
            orch_executor_idx: 0,
            orch_executor_effort_idx: 0,
        }
    }
}

impl ModelPickerState {
    pub fn agy_role_models(&self) -> Vec<&ModelOption> {
        self.agy_models
            .iter()
            .filter(|m| !is_agy_orchestrator_model(&m.id))
            .collect()
    }

    pub fn is_agy_orchestrator_selected(&self) -> bool {
        self.active_tab == AgentKind::Gemini
            && self
                .agy_models
                .get(self.agy_idx)
                .is_some_and(|m| is_agy_orchestrator_model(&m.id))
    }

    pub fn sync_from_config(&mut self, cfg: &AppConfig) {
        let (base_agy, suffix_eff) = split_agy_model_effort(&cfg.agy_model);
        let effective_agy_eff = suffix_eff.as_deref().unwrap_or(&cfg.agy_effort);

        if is_agy_orchestrator_model(&cfg.agy_model) {
            if let Some(pos) = self
                .agy_models
                .iter()
                .position(|m| is_agy_orchestrator_model(&m.id))
            {
                self.agy_idx = pos;
            }
        } else if let Some(pos) = self
            .agy_models
            .iter()
            .position(|m| m.id == base_agy || m.id == cfg.agy_model)
        {
            self.agy_idx = pos;
        }
        self.clamp_effort_idx(AgentKind::Gemini, Some(effective_agy_eff));

        let (p_idx, p_eidx, e_idx, e_eidx) = {
            let roles = self.agy_role_models();
            if roles.is_empty() {
                (0, 0, 0, 0)
            } else {
                let p_base = split_agy_model_effort(&cfg.agy_orch_planner_model).0;
                let p_i = roles
                    .iter()
                    .position(|m| m.id == p_base)
                    .or_else(|| roles.iter().position(|m| m.id == "gemini-4-neon"))
                    .unwrap_or(0);
                let p_ei = resolve_role_effort_idx(roles[p_i], Some(&cfg.agy_orch_planner_effort));

                let e_base = split_agy_model_effort(&cfg.agy_orch_executor_model).0;
                let e_i = roles
                    .iter()
                    .position(|m| m.id == e_base)
                    .or_else(|| roles.iter().position(|m| m.id == "gemini-4-hydrogen"))
                    .unwrap_or(0);
                let e_ei = resolve_role_effort_idx(roles[e_i], Some(&cfg.agy_orch_executor_effort));
                (p_i, p_ei, e_i, e_ei)
            }
        };
        self.orch_planner_idx = p_idx;
        self.orch_planner_effort_idx = p_eidx;
        self.orch_executor_idx = e_idx;
        self.orch_executor_effort_idx = e_eidx;
        self.orch_focus = OrchPickerField::PlannerModel;

        if let Some(pos) = self
            .codex_models
            .iter()
            .position(|m| m.id == cfg.codex_model)
        {
            self.codex_idx = pos;
        }
        self.clamp_effort_idx(AgentKind::Gpt, Some(&cfg.codex_effort));
    }

    fn clamp_effort_idx(&mut self, agent: AgentKind, preferred: Option<&str>) {
        let (models, idx, eidx) = match agent {
            AgentKind::Gemini => (&self.agy_models, self.agy_idx, &mut self.agy_effort_idx),
            AgentKind::Gpt => (
                &self.codex_models,
                self.codex_idx,
                &mut self.codex_effort_idx,
            ),
        };
        let Some(m) = models.get(idx) else {
            *eidx = 0;
            return;
        };
        if m.efforts.is_empty() {
            *eidx = 0;
            return;
        }
        if let Some(pref) = preferred {
            if let Some(p) = m.efforts.iter().position(|e| e == pref) {
                *eidx = p;
                return;
            }
        }
        if *eidx >= m.efforts.len() {
            *eidx = m
                .efforts
                .iter()
                .position(|e| e == &m.default_effort)
                .unwrap_or(0);
        }
    }

    pub fn move_up(&mut self) {
        match self.active_tab {
            AgentKind::Gemini => {
                let len = self.agy_models.len();
                if len > 0 {
                    self.agy_idx = if self.agy_idx == 0 {
                        len - 1
                    } else {
                        self.agy_idx - 1
                    };
                    let pref = self
                        .agy_models
                        .get(self.agy_idx)
                        .map(|m| m.default_effort.clone());
                    self.clamp_effort_idx(AgentKind::Gemini, pref.as_deref());
                    if self.is_agy_orchestrator_selected() {
                        self.orch_focus = OrchPickerField::PlannerModel;
                    }
                }
            }
            AgentKind::Gpt => {
                let len = self.codex_models.len();
                if len > 0 {
                    self.codex_idx = if self.codex_idx == 0 {
                        len - 1
                    } else {
                        self.codex_idx - 1
                    };
                    self.clamp_effort_idx(AgentKind::Gpt, None);
                }
            }
        }
    }

    pub fn move_down(&mut self) {
        match self.active_tab {
            AgentKind::Gemini => {
                let len = self.agy_models.len();
                if len > 0 {
                    self.agy_idx = (self.agy_idx + 1) % len;
                    let pref = self
                        .agy_models
                        .get(self.agy_idx)
                        .map(|m| m.default_effort.clone());
                    self.clamp_effort_idx(AgentKind::Gemini, pref.as_deref());
                    if self.is_agy_orchestrator_selected() {
                        self.orch_focus = OrchPickerField::PlannerModel;
                    }
                }
            }
            AgentKind::Gpt => {
                let len = self.codex_models.len();
                if len > 0 {
                    self.codex_idx = (self.codex_idx + 1) % len;
                    self.clamp_effort_idx(AgentKind::Gpt, None);
                }
            }
        }
    }

    pub fn orch_next_field(&mut self) {
        let (p_has_eff, e_has_eff) = self.role_has_efforts();
        self.orch_focus = match self.orch_focus {
            OrchPickerField::PlannerModel => {
                if p_has_eff {
                    OrchPickerField::PlannerEffort
                } else {
                    OrchPickerField::ExecutorModel
                }
            }
            OrchPickerField::PlannerEffort => OrchPickerField::ExecutorModel,
            OrchPickerField::ExecutorModel => {
                if e_has_eff {
                    OrchPickerField::ExecutorEffort
                } else {
                    OrchPickerField::PlannerModel
                }
            }
            OrchPickerField::ExecutorEffort => OrchPickerField::PlannerModel,
        };
    }

    pub fn orch_prev_field(&mut self) {
        let (p_has_eff, e_has_eff) = self.role_has_efforts();
        self.orch_focus = match self.orch_focus {
            OrchPickerField::PlannerModel => {
                if e_has_eff {
                    OrchPickerField::ExecutorEffort
                } else {
                    OrchPickerField::ExecutorModel
                }
            }
            OrchPickerField::PlannerEffort => OrchPickerField::PlannerModel,
            OrchPickerField::ExecutorModel => {
                if p_has_eff {
                    OrchPickerField::PlannerEffort
                } else {
                    OrchPickerField::PlannerModel
                }
            }
            OrchPickerField::ExecutorEffort => OrchPickerField::ExecutorModel,
        };
    }

    fn role_has_efforts(&self) -> (bool, bool) {
        let roles = self.agy_role_models();
        let p = roles
            .get(self.orch_planner_idx)
            .is_some_and(|m| !m.efforts.is_empty());
        let e = roles
            .get(self.orch_executor_idx)
            .is_some_and(|m| !m.efforts.is_empty());
        (p, e)
    }

    pub fn cycle_focused_orchestrator(&mut self, forward: bool) {
        let role_info: Vec<(Vec<String>, String)> = self
            .agy_role_models()
            .into_iter()
            .map(|m| (m.efforts.clone(), default_agy_role_effort(&m.efforts)))
            .collect();
        if role_info.is_empty() {
            return;
        }
        let n = role_info.len();
        match self.orch_focus {
            OrchPickerField::PlannerModel => {
                self.orch_planner_idx = cycle_index(self.orch_planner_idx, n, forward);
                let (ref effs, ref def) = role_info[self.orch_planner_idx];
                self.orch_planner_effort_idx = effs.iter().position(|e| e == def).unwrap_or(0);
            }
            OrchPickerField::PlannerEffort => {
                let idx = self.orch_planner_idx.min(n - 1);
                let elen = role_info[idx].0.len();
                if elen > 0 {
                    self.orch_planner_effort_idx =
                        cycle_index(self.orch_planner_effort_idx, elen, forward);
                }
            }
            OrchPickerField::ExecutorModel => {
                self.orch_executor_idx = cycle_index(self.orch_executor_idx, n, forward);
                let (ref effs, ref def) = role_info[self.orch_executor_idx];
                self.orch_executor_effort_idx = effs.iter().position(|e| e == def).unwrap_or(0);
            }
            OrchPickerField::ExecutorEffort => {
                let idx = self.orch_executor_idx.min(n - 1);
                let elen = role_info[idx].0.len();
                if elen > 0 {
                    self.orch_executor_effort_idx =
                        cycle_index(self.orch_executor_effort_idx, elen, forward);
                }
            }
        }
    }

    pub fn selected_agy_orchestrator(&self) -> Option<(String, String, String, String)> {
        let roles = self.agy_role_models();
        if roles.is_empty() {
            return None;
        }
        let pm = roles[self.orch_planner_idx.min(roles.len() - 1)];
        let pe = pm
            .efforts
            .get(
                self.orch_planner_effort_idx
                    .min(pm.efforts.len().saturating_sub(1)),
            )
            .cloned()
            .unwrap_or_default();
        let em = roles[self.orch_executor_idx.min(roles.len() - 1)];
        let ee = em
            .efforts
            .get(
                self.orch_executor_effort_idx
                    .min(em.efforts.len().saturating_sub(1)),
            )
            .cloned()
            .unwrap_or_default();
        Some((pm.id.clone(), pe, em.id.clone(), ee))
    }

    pub fn selected_agy_selection(&self) -> Option<AgyModelSelection> {
        let m = self.agy_models.get(self.agy_idx)?;
        if is_agy_orchestrator_model(&m.id) {
            let (p_base, p_eff, e_base, e_eff) = self.selected_agy_orchestrator()?;
            if p_base == e_base && p_eff == e_eff {
                let model_id = compose_agy_model_id(&p_base, &p_eff, !p_eff.is_empty());
                Some(AgyModelSelection::Single {
                    model_id,
                    effort: p_eff,
                })
            } else {
                Some(AgyModelSelection::Orchestrator {
                    acp_model_id: resolve_agy_orchestrator_acp_id(&p_base).to_string(),
                    planner_base: p_base,
                    planner_effort: p_eff,
                    executor_base: e_base,
                    executor_effort: e_eff,
                })
            }
        } else {
            let effort = m
                .efforts
                .get(self.agy_effort_idx)
                .cloned()
                .unwrap_or_else(|| m.default_effort.clone());
            let model_id = compose_agy_model_id(&m.id, &effort, !m.efforts.is_empty());
            Some(AgyModelSelection::Single { model_id, effort })
        }
    }

    pub fn cycle_effort(&mut self, forward: bool) {
        let (models, idx, eidx) = match self.active_tab {
            AgentKind::Gemini => (&self.agy_models, self.agy_idx, &mut self.agy_effort_idx),
            AgentKind::Gpt => (
                &self.codex_models,
                self.codex_idx,
                &mut self.codex_effort_idx,
            ),
        };
        if let Some(m) = models.get(idx) {
            let len = m.efforts.len();
            if len > 0 {
                if forward {
                    *eidx = (*eidx + 1) % len;
                } else {
                    *eidx = if *eidx == 0 { len - 1 } else { *eidx - 1 };
                }
            }
        }
    }

    pub fn selected_pair(&self, agent: AgentKind) -> Option<(String, String)> {
        let (models, idx, eidx) = match agent {
            AgentKind::Gemini => (&self.agy_models, self.agy_idx, self.agy_effort_idx),
            AgentKind::Gpt => (&self.codex_models, self.codex_idx, self.codex_effort_idx),
        };
        let m = models.get(idx)?;
        let effort = m
            .efforts
            .get(eidx)
            .cloned()
            .unwrap_or_else(|| m.default_effort.clone());
        match agent {
            AgentKind::Gemini => {
                let full_id = compose_agy_model_id(&m.id, &effort, !m.efforts.is_empty());
                Some((full_id, effort))
            }
            AgentKind::Gpt => Some((m.id.clone(), effort)),
        }
    }
}

fn cycle_index(cur: usize, len: usize, forward: bool) -> usize {
    if len == 0 {
        return 0;
    }
    let cur = cur % len;
    if forward {
        (cur + 1) % len
    } else if cur == 0 {
        len - 1
    } else {
        cur - 1
    }
}

fn resolve_role_effort_idx(m: &ModelOption, preferred: Option<&str>) -> usize {
    if m.efforts.is_empty() {
        return 0;
    }
    if let Some(pref) = preferred {
        if let Some(p) = m.efforts.iter().position(|e| e == pref) {
            return p;
        }
    }
    let def = default_agy_role_effort(&m.efforts);
    m.efforts.iter().position(|e| e == &def).unwrap_or(0)
}

pub fn compact_agy_role_short(base_id: &str, effort: &str) -> String {
    let short_base = base_id
        .trim_start_matches("gemini-")
        .trim_start_matches("claude-");
    if effort.trim().is_empty() {
        short_base.to_string()
    } else {
        format!("{short_base}·{effort}")
    }
}

mod render;
pub use render::render_model_picker_modal;

#[cfg(test)]
mod tests;
