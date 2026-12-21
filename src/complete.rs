use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompletionKind {
    #[default]
    Command,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    pub insert: String,
    pub display: String,
    pub description: String,
    pub is_dir: bool,
}

#[derive(Debug, Default)]
pub struct CompletionState {
    pub active: bool,
    pub kind: CompletionKind,
    pub token_start_col: usize,
    pub query: String,
    pub items: Vec<CompletionItem>,
    pub selected: usize,
    pub dismissed_token: Option<(usize, String)>,
}

impl CompletionState {
    pub fn clear(&mut self) {
        self.active = false;
        self.items.clear();
        self.selected = 0;
        self.query.clear();
    }

    pub fn dismiss(&mut self) {
        let prefix = match self.kind {
            CompletionKind::Command => "/",
            CompletionKind::File => "@",
        };
        self.dismissed_token = Some((self.token_start_col, format!("{prefix}{}", self.query)));
        self.clear();
    }

    pub fn move_up(&mut self) {
        if self.items.is_empty() {
            self.selected = 0;
        } else if self.selected == 0 {
            self.selected = self.items.len() - 1;
        } else {
            self.selected -= 1;
        }
    }

    pub fn move_down(&mut self) {
        if self.items.is_empty() {
            self.selected = 0;
        } else {
            self.selected = (self.selected + 1) % self.items.len();
        }
    }

    pub fn current(&self) -> Option<&CompletionItem> {
        self.items.get(self.selected)
    }
}

/// Detect whether the cursor is currently inside a `/` command (at row 0, col 0) or `@` file token.
/// `cursor_col` and returned `token_start_col` are UTF-8 character indices.
pub fn detect_token_at_cursor(
    line: &str,
    cursor_col: usize,
    row: usize,
) -> Option<(CompletionKind, usize, String)> {
    let chars: Vec<char> = line.chars().collect();
    let cur = cursor_col.min(chars.len());
    if cur == 0 {
        return None;
    }

    let mut start = cur;
    while start > 0 && !chars[start - 1].is_whitespace() {
        start -= 1;
    }

    let token: String = chars[start..cur].iter().collect();
    if row == 0 && start == 0 && token.starts_with('/') {
        let query: String = chars[start + 1..cur].iter().collect();
        return Some((CompletionKind::Command, 0, query));
    }
    if token.starts_with('@') {
        let query: String = chars[start + 1..cur].iter().collect();
        return Some((CompletionKind::File, start, query));
    }
    if row == 0 && chars[0] == '/' {
        let prefix: String = chars[..cur].iter().collect();
        if (prefix.starts_with("/orch ")
            || prefix.starts_with("/mode ")
            || prefix.starts_with("/img ")
            || prefix.starts_with("/theme ")
            || prefix.starts_with("/send-mode ")
            || prefix.starts_with("/project-config "))
            && prefix.matches(' ').count() == 1
        {
            let query: String = chars[1..cur].iter().collect();
            return Some((CompletionKind::Command, 0, query));
        }
    }
    None
}

const BUILTIN_COMMANDS: &[(&str, &str)] = &[
    ("/palette", "Открыть палитру всех команд (Ctrl+P / Alt+P)"),
    (
        "/chats",
        "Открыть единый список чатов [AGY/GPT/MIX] (Ctrl+R)",
    ),
    ("/model", "Выбрать модели и уровень effort (Alt+M / F2)"),
    ("/gemini", "Переключиться на Gemini (agy)"),
    ("/gpt", "Переключиться на GPT (codex)"),
    ("/orch", "Включить режим оркестратора"),
    ("/orch gemini", "Оркестратор: Gemini → GPT"),
    ("/orch gpt", "Оркестратор: GPT → Gemini"),
    ("/mode plan", "Режим защиты: только чтение/план (Alt+S)"),
    ("/mode safe", "Режим защиты: безопасные правки (Alt+S)"),
    ("/mode auto", "Режим защиты: автопилот в папке (Alt+S)"),
    (
        "/immediate",
        "Отправка во время ответа: Send Immediately (сразу)",
    ),
    ("/queue", "Отправка во время ответа: Queue (в очередь)"),
    ("/send-mode", "Переключить Send Immediately / Queue (Alt+I)"),
    ("/send-mode queue", "Ставить сообщения в очередь"),
    ("/send-mode immediate", "Отправлять сообщения сразу (steer)"),
    ("/plan-confirm", "Вкл/выкл подтверждение плана оркестратора"),
    ("/usage", "Лимиты 5ч и 7д для ChatGPT и Gemini (Alt+U)"),
    ("/bash", "Режим BASH (!) — запуск shell-команд"),
    ("/img", "Прикрепить фото (буфер или путь) (Ctrl+V)"),
    ("/img clear", "Очистить прикреплённые изображения"),
    ("/find", "Поиск текста по текущему чату (Ctrl+F / Ctrl+/)"),
    ("/export", "Экспорт переписки в Markdown [путь]"),
    ("/fork", "Создать ответвление текущего чата [имя]"),
    ("/diff", "Просмотр цветного diff правок (Ctrl+D / Alt+V)"),
    (
        "/project-config",
        "Создать/обновить .duo.toml в папке проекта",
    ),
    ("/project-config init", "Создать шаблон .duo.toml"),
    ("/project-config reload", "Перечитать .duo.toml"),
    ("/project-config status", "Показать статус .duo.toml"),
    ("/keys", "Клавиши, профили и справка (F1 / ?)"),
    (
        "/tools",
        "Показать/свернуть детали вызовов инструментов (Ctrl+T)",
    ),
    ("/compact", "Компактный режим (скрыть панели) (Alt+Z / F8)"),
    (
        "/settings",
        "Открыть настройки duo (~/.config/duo/config.toml) (F4)",
    ),
    ("/theme", "Открыть кастомизацию темы и интерфейса (Alt+T)"),
    ("/theme codex", "Применить тему Codex"),
    ("/theme agy", "Применить тему AGY"),
    ("/theme midnight", "Применить тему Midnight"),
    ("/theme reload", "Перезагрузить ~/.config/duo/theme.toml"),
    ("/tasks", "Показать/свернуть панель шагов (tasks) (Ctrl+G)"),
    ("/new", "Создать новый чат"),
    ("/clear", "Очистить экран текущего чата"),
    ("/help", "Показать справку по командам"),
    ("/quit", "Выйти из duo"),
];

fn extract_skill_description(skill_md: &Path) -> String {
    let Ok(raw) = fs::read_to_string(skill_md) else {
        return "[skill]".to_string();
    };
    let trimmed = raw.trim_start();
    if let Some(after_open) = trimmed.strip_prefix("---") {
        if let Some(end) = after_open.find("\n---") {
            for line in after_open[..end].lines() {
                if let Some((k, v)) = line.split_once(':') {
                    if k.trim() == "description" {
                        let desc = v.trim().trim_matches('"').trim_matches('\'').trim();
                        if !desc.is_empty() {
                            return crate::types::truncate_chars(desc, 48);
                        }
                    }
                }
            }
        }
    }
    "[skill]".to_string()
}

fn scan_skills_root(root: &Path, seen: &mut HashSet<String>, skills: &mut Vec<(String, String)>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let skill_md = p.join("SKILL.md");
        if !skill_md.exists() {
            continue;
        }
        if seen.insert(name.to_string()) {
            let desc = extract_skill_description(&skill_md);
            skills.push((format!("/{name}"), desc));
        }
    }
}

/// Discover installed global, plugin, and project-local skills containing `SKILL.md`.
pub fn discover_local_skills(workspace: &str) -> Vec<(String, String)> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let ws = Path::new(workspace);
    roots.push(ws.join(".agents/skills"));
    roots.push(ws.join(".codex/skills"));
    roots.push(ws.join(".gemini/skills"));

    if let Some(home) = dirs::home_dir() {
        let plugins_dir = home.join(".gemini/config/plugins");
        if let Ok(plugins) = fs::read_dir(plugins_dir) {
            for plugin in plugins.flatten() {
                let p = plugin.path().join("skills");
                if p.is_dir() {
                    roots.push(p);
                }
            }
        }
        roots.push(home.join(".codex/skills"));
        roots.push(home.join(".gemini/config/skills"));
        roots.push(home.join(".agents/skills"));
    }

    let mut seen = HashSet::new();
    let mut skills = Vec::new();
    for root in &roots {
        scan_skills_root(root, &mut seen, &mut skills);
    }
    skills.sort_by(|a, b| a.0.cmp(&b.0));
    skills
}

/// Complete built-in `/` commands and installed skills, ranking prefix matches first.
pub fn complete_commands(query: &str, skills: &[(String, String)]) -> Vec<CompletionItem> {
    let q = query.trim().to_ascii_lowercase();
    let mut scored: Vec<(u8, CompletionItem)> = Vec::new();

    for (cmd, desc) in BUILTIN_COMMANDS {
        let name = cmd.trim_start_matches('/').to_ascii_lowercase();
        let rank = if q.is_empty() || name.starts_with(&q) {
            0
        } else if name.contains(&q) {
            1
        } else {
            continue;
        };
        scored.push((
            rank,
            CompletionItem {
                insert: (*cmd).to_string(),
                display: (*cmd).to_string(),
                description: (*desc).to_string(),
                is_dir: false,
            },
        ));
    }

    for (cmd, desc) in skills {
        let name = cmd.trim_start_matches('/').to_ascii_lowercase();
        let rank = if q.is_empty() || name.starts_with(&q) {
            0
        } else if name.contains(&q) {
            1
        } else {
            continue;
        };
        scored.push((
            rank,
            CompletionItem {
                insert: cmd.clone(),
                display: cmd.clone(),
                description: desc.clone(),
                is_dir: false,
            },
        ));
    }

    scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.display.cmp(&b.1.display)));
    scored.into_iter().take(25).map(|(_, item)| item).collect()
}

const SKIP_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".venv",
    "venv",
    "__pycache__",
    ".cache",
    ".cargo",
    ".local",
    ".mozilla",
    ".gradle",
    ".npm",
    ".android",
    ".BurpSuite",
    ".icons",
    "dist",
    "build",
    "GOG Games",
];

fn should_skip_dir(name: &str) -> bool {
    SKIP_DIRS.contains(&name)
}

/// Fast bounded workspace file and directory completion for `@` references.
pub fn complete_files(workspace: &str, query: &str) -> Vec<CompletionItem> {
    let ws = Path::new(workspace);
    if !ws.exists() {
        return Vec::new();
    }

    let q_norm = query.trim_start_matches("./").replace('\\', "/");
    let q_lower = q_norm.to_ascii_lowercase();
    let mut candidates: Vec<(String, bool)> = Vec::new();

    if let Some(slash_pos) = q_norm.rfind('/') {
        // Fast direct lookup inside the specified subdirectory
        let dir_part = &q_norm[..slash_pos];
        let target_dir = if dir_part.is_empty() {
            ws.to_path_buf()
        } else {
            ws.join(dir_part)
        };
        if target_dir.is_dir() {
            collect_dir_direct(&target_dir, dir_part, &mut candidates);
        }
    } else {
        // Bounded BFS shallow walk (max depth 4, max 1500 visited entries)
        let mut queue: VecDeque<(PathBuf, String, usize)> = VecDeque::new();
        queue.push_back((ws.to_path_buf(), String::new(), 0));
        let mut visited = 0usize;

        while let Some((dir, rel_prefix, depth)) = queue.pop_front() {
            if visited >= 1500 {
                break;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                if visited >= 1500 {
                    break;
                }
                visited += 1;
                let path = entry.path();
                let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if name.starts_with('.') && q_lower.is_empty() {
                    continue;
                }
                if name == "." || name == ".." {
                    continue;
                }
                let is_dir = path.is_dir();
                if is_dir && should_skip_dir(name) && !q_lower.starts_with(name) {
                    continue;
                }
                let rel = if rel_prefix.is_empty() {
                    name.to_string()
                } else {
                    format!("{rel_prefix}/{name}")
                };
                candidates.push((
                    if is_dir {
                        format!("{rel}/")
                    } else {
                        rel.clone()
                    },
                    is_dir,
                ));
                if is_dir && depth < 3 {
                    queue.push_back((path, rel, depth + 1));
                }
            }
        }
    }

    let mut scored: Vec<(u8, usize, CompletionItem)> = Vec::new();
    for (rel_disp, is_dir) in candidates {
        let rel_lower = rel_disp.to_ascii_lowercase();
        let file_name_lower = rel_disp
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(&rel_lower)
            .to_ascii_lowercase();

        let score = if q_lower.is_empty() {
            // Prioritize top-level entries when query is empty
            if !rel_disp.trim_end_matches('/').contains('/') {
                0
            } else {
                2
            }
        } else if file_name_lower.starts_with(&q_lower) {
            0
        } else if rel_lower.starts_with(&q_lower) {
            1
        } else if file_name_lower.contains(&q_lower) {
            2
        } else if rel_lower.contains(&q_lower) {
            3
        } else {
            continue;
        };

        let desc = if is_dir { "папка" } else { "файл" }.to_string();
        scored.push((
            score,
            rel_disp.len(),
            CompletionItem {
                insert: format!("@{rel_disp}"),
                display: format!("@{rel_disp}"),
                description: desc,
                is_dir,
            },
        ));
    }

    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.display.cmp(&b.2.display))
    });
    scored.into_iter().take(25).map(|(_, _, it)| it).collect()
}

fn collect_dir_direct(dir: &Path, dir_part: &str, out: &mut Vec<(String, bool)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten().take(300) {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let is_dir = path.is_dir();
        let rel = if dir_part.is_empty() {
            name.to_string()
        } else {
            format!("{dir_part}/{name}")
        };
        out.push((if is_dir { format!("{rel}/") } else { rel }, is_dir));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_slash_and_at_tokens_utf8() {
        assert_eq!(
            detect_token_at_cursor("/mo", 3, 0),
            Some((CompletionKind::Command, 0, "mo".to_string()))
        );
        assert_eq!(detect_token_at_cursor("/mo", 3, 1), None);

        // Multi-byte Russian prefix before @token
        let line = "посмотри @src/ap";
        let cursor_chars = line.chars().count();
        assert_eq!(
            detect_token_at_cursor(line, cursor_chars, 0),
            Some((CompletionKind::File, 9, "src/ap".to_string()))
        );
        assert_eq!(detect_token_at_cursor("просто текст", 12, 0), None);
    }

    #[test]
    fn test_command_completion_ranking() {
        let skills = vec![("/socratic-tutor".to_string(), "[skill]".to_string())];
        let res = complete_commands("mo", &skills);
        assert!(!res.is_empty());
        assert!(res[0].display.starts_with("/mo"));
        let sk = complete_commands("soc", &skills);
        assert_eq!(sk.len(), 1);
        assert_eq!(sk[0].display, "/socratic-tutor");
    }

    #[test]
    fn test_file_completion_in_temp_dir() {
        let base = std::env::temp_dir().join(format!("duo_test_{}", uuid::Uuid::new_v4()));
        let sub = base.join("src/ui");
        fs::create_dir_all(&sub).expect("create temp dirs");
        fs::write(base.join("Cargo.toml"), "").expect("write file");
        fs::write(sub.join("mod.rs"), "").expect("write file");
        fs::write(sub.join("markdown.rs"), "").expect("write file");

        let ws = base.to_string_lossy().to_string();
        let top = complete_files(&ws, "car");
        assert!(top.iter().any(|i| i.display == "@Cargo.toml" && !i.is_dir));

        let nested = complete_files(&ws, "src/ui/ma");
        assert_eq!(nested.len(), 1);
        assert_eq!(nested[0].insert, "@src/ui/markdown.rs");

        let dir_match = complete_files(&ws, "sr");
        assert!(dir_match.iter().any(|i| i.display == "@src/" && i.is_dir));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_multiword_slash_completion_and_project_skill_discovery() {
        assert_eq!(
            detect_token_at_cursor("/mode sa", 8, 0),
            Some((CompletionKind::Command, 0, "mode sa".to_string()))
        );
        assert_eq!(
            detect_token_at_cursor("/orch ge", 8, 0),
            Some((CompletionKind::Command, 0, "orch ge".to_string()))
        );
        let cmd_matches = complete_commands("mode sa", &[]);
        assert_eq!(cmd_matches.len(), 1);
        assert_eq!(cmd_matches[0].insert, "/mode safe");

        assert_eq!(
            detect_token_at_cursor("/send-mode im", 13, 0),
            Some((CompletionKind::Command, 0, "send-mode im".to_string()))
        );
        assert_eq!(
            detect_token_at_cursor("/project-config re", 18, 0),
            Some((CompletionKind::Command, 0, "project-config re".to_string()))
        );
        assert_eq!(
            complete_commands("send-mode im", &[])[0].insert,
            "/send-mode immediate"
        );
        assert_eq!(
            complete_commands("project-config re", &[])[0].insert,
            "/project-config reload"
        );

        let base = std::env::temp_dir().join(format!("duo_skill_test_{}", uuid::Uuid::new_v4()));
        let skill_dir = base.join(".agents/skills/demo-proj-skill");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: demo-proj-skill\ndescription: Project helper skill\n---\nbody\n",
        )
        .unwrap();

        let skills = discover_local_skills(&base.to_string_lossy());
        assert!(skills
            .iter()
            .any(|(cmd, desc)| cmd == "/demo-proj-skill" && desc == "Project helper skill"));

        let _ = fs::remove_dir_all(&base);
    }
}
