//! 上下文状态机（`-A`/`-B`/`-C`）：前导窗口、尾随窗口、组合并/分隔、`-m` 交互。
//!
//! 全部语义以 GNU grep 3.11 实测为准（探测记录见 docs/COMPATIBILITY.md
//! 「上下文」节与 docs/PROGRESS.md 历史）：
//!
//! - 未选中记录进入前导窗口（保留最近 `before` 条）；
//! - 选中记录 → 组事件：先判分隔（见下），再发前导窗口记录（按行号去重），
//!   再发匹配行；
//! - 分隔规则：本输入首组且此前任何输入发过上下文行 → 分隔（文件边界，
//!   实测 `mid mend` → `--`）；否则起始行 `s = line - before`，`s > 上次
//!   已发+1` → 分隔（有间隙），相邻/重叠组合并（T13、P8 相邻实测）；
//! - 尾随窗口（匹配行后 `after` 行）内未选中记录直接作上下文发出；
//! - 尾随窗口内出现选中记录且未达 `-m` 上限 → 触发新组事件（组自动合并，
//!   实测 `-C1` 于 "x x y" → x,x,y 无分隔）；
//! - 达 `-m` 上限后：窗口内记录**无论是否选中**一律作上下文发出（实测
//!   分隔符为 '-'，如 "2-x"），窗口耗尽即停读该输入；窗口不因选中行延长
//!   （实测 `-m1 -A2` 于 "x a x y z" → 止于第 3 行）；
//! - 上下文行与匹配行的分隔符差异（'-' vs ':'）由 format 层按行类型处理。

/// 前导窗口中保存的记录快照（发射上下文时需要原始字节与偏移）。
#[derive(Debug, Clone)]
pub struct PendingRec {
    pub line: u64,
    pub offset: u64,
    pub bytes: Vec<u8>,
}

/// 状态机对一条记录做出的决定（由 runner 映射为实际输出）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// 组分隔行（是否渲染由 GroupSep 设置决定）。
    Separator,
    /// 上下文行（前导或尾随）。前导数据经 `pending_record` 取；
    /// 尾随即当前记录（runner 以 `line == 当前行号` 区分）。
    Context { line: u64 },
    /// 匹配行。
    Match { line: u64 },
}

pub struct ContextEngine {
    before: u64,
    after: u64,
    max_count: Option<u64>,
    pending: Vec<PendingRec>,
    last_emitted: Option<u64>,
    match_count: u64,
    trailing_until: Option<u64>,
    limit_reached: bool,
    stopped: bool,
}

impl ContextEngine {
    pub fn new(before: u64, after: u64, max_count: Option<u64>) -> Self {
        Self {
            before,
            after,
            max_count,
            pending: Vec::new(),
            last_emitted: None,
            match_count: 0,
            trailing_until: None,
            limit_reached: false,
            stopped: false,
        }
    }

    /// `-m` 窗口耗尽：runner 应停止读取该输入。
    pub fn stopped(&self) -> bool {
        self.stopped
    }

    /// 取前导窗口记录（runner 在 feed 返回后查询并发射）。
    pub fn pending_record(&self, line: u64) -> Option<&PendingRec> {
        self.pending.iter().find(|p| p.line == line)
    }

    /// 喂入一条记录，返回应执行的动作序列（顺序即发射顺序）。
    ///
    /// `global_emitted`：此前任何输入是否发过上下文模式的行（文件边界分隔）。
    pub fn feed(
        &mut self,
        line: u64,
        offset: u64,
        bytes: &[u8],
        selected: bool,
        global_emitted: bool,
    ) -> Vec<Action> {
        let mut actions = Vec::new();
        if self.stopped {
            return actions;
        }
        // 已达 -m 上限：只发尾随窗口，耗尽即停
        if self.limit_reached {
            match self.trailing_until {
                Some(tu) if line <= tu => {
                    actions.push(Action::Context { line });
                    self.last_emitted = Some(line);
                    if line >= tu {
                        self.stopped = true;
                    }
                }
                _ => {
                    self.stopped = true;
                }
            }
            return actions;
        }
        if selected {
            self.match_count += 1;
            // 分隔判定
            let first_group = self.last_emitted.is_none();
            let s_start = line.saturating_sub(self.before);
            if first_group {
                if global_emitted {
                    actions.push(Action::Separator);
                }
            } else if let Some(le) = self.last_emitted {
                if s_start > le + 1 {
                    actions.push(Action::Separator);
                }
            }
            // 前导窗口（去重：仅行号大于上次已发者）
            let lines: Vec<u64> = self.pending.iter().map(|p| p.line).collect();
            for pl in lines {
                if self.last_emitted.is_none_or(|le| pl > le) {
                    actions.push(Action::Context { line: pl });
                }
            }
            // 注意：不清空 pending——陈旧记录行号 ≤ last_emitted，去重保证
            // 不会重发；修剪由下方 push 时的容量控制完成。
            actions.push(Action::Match { line });
            self.last_emitted = Some(line);
            self.trailing_until = Some(line.saturating_add(self.after));
            if let Some(mc) = self.max_count {
                if self.match_count >= mc {
                    self.limit_reached = true;
                }
            }
        } else {
            let in_trailing = self.trailing_until.is_some_and(|tu| line <= tu);
            let dedup_ok = self.last_emitted.is_none_or(|le| line > le);
            if in_trailing && dedup_ok {
                actions.push(Action::Context { line });
                self.last_emitted = Some(line);
            } else {
                self.pending.push(PendingRec {
                    line,
                    offset,
                    bytes: bytes.to_vec(),
                });
                let before_usize = self.before.min(usize::MAX as u64) as usize;
                while self.pending.len() > before_usize {
                    self.pending.remove(0);
                }
            }
        }
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 用合成记录序列驱动状态机，返回 (动作, 行号) 序列。
    fn drive(
        lines: &[(u64, bool)],
        before: u64,
        after: u64,
        max: Option<u64>,
    ) -> Vec<(Action, u64)> {
        let mut e = ContextEngine::new(before, after, max);
        let mut out = Vec::new();
        for &(line, sel) in lines {
            for a in e.feed(line, 0, b"x", sel, false) {
                out.push((a, line));
            }
            if e.stopped() {
                break;
            }
        }
        out
    }

    #[test]
    fn t13_merge_overlapping_groups() {
        // T13：a x b x c，C1 → 两组重叠于第 3 行：合并、无分隔
        // 期望序列：Match(2), Ctx(1), Ctx(3)?? 顺序注意：前导先于匹配
        let acts = drive(
            &[(1, false), (2, true), (3, false), (4, true), (5, false)],
            1,
            1,
            None,
        );
        let kinds: Vec<_> = acts
            .iter()
            .map(|(a, l)| (std::mem::discriminant(a), *l))
            .collect();
        // 记录1 入窗；记录2 选中：前导 Ctx(1)、Match(2)；记录3 尾随 Ctx(3)；
        // 记录4 选中：s=3 ≤ le(3)+1 → 无分隔，前导去重（3 已发）、Match(4)；
        // 记录5 尾随 Ctx(5)
        assert_eq!(
            kinds,
            vec![
                (std::mem::discriminant(&Action::Context { line: 1 }), 2),
                (std::mem::discriminant(&Action::Match { line: 2 }), 2),
                (std::mem::discriminant(&Action::Context { line: 3 }), 3),
                (std::mem::discriminant(&Action::Match { line: 4 }), 4),
                (std::mem::discriminant(&Action::Context { line: 5 }), 5),
            ]
        );
    }

    #[test]
    fn gap_emits_separator() {
        // P8：a x b c d x e，C1 → 组 [1,3] 与 [5,7] 间隙 → 分隔
        let acts = drive(
            &[
                (1, false),
                (2, true),
                (3, false),
                (4, false),
                (5, false),
                (6, true),
                (7, false),
            ],
            1,
            1,
            None,
        );
        assert!(acts.iter().any(|(a, _)| matches!(a, Action::Separator)));
    }

    #[test]
    fn adjacent_groups_merge() {
        // P8 相邻：组 [1,3] 与 [4,5] → 无分隔
        let acts = drive(
            &[(1, false), (2, true), (3, false), (4, true), (5, false)],
            1,
            1,
            None,
        );
        assert!(!acts.iter().any(|(a, _)| matches!(a, Action::Separator)));
    }

    #[test]
    fn m_limit_trailing_then_stop() {
        // Y10：-m1 -A2 于 "x a b c" → x,a,b 后停（c 不读）
        let acts = drive(
            &[(1, true), (2, false), (3, false), (4, false)],
            0,
            2,
            Some(1),
        );
        // Match(1), Ctx(2), Ctx(3) 后 stopped；记录4 不应产生动作
        assert_eq!(acts.len(), 3);
        assert!(matches!(acts[0].0, Action::Match { line: 1 }));
        assert!(matches!(acts[2].0, Action::Context { line: 3 }));
    }

    #[test]
    fn m_limit_selected_in_window_emits_as_context() {
        // 实测：-m1 -C1 于 "x x y" → "1:x\n2-x"：上限后窗口内选中行仍作上下文
        let mut e = ContextEngine::new(1, 1, Some(1));
        let a1: Vec<Action> = e.feed(1, 0, b"x", true, false);
        assert_eq!(a1, vec![Action::Match { line: 1 }]);
        let a2: Vec<Action> = e.feed(2, 0, b"x", true, false); // 选中但在窗口内
        assert_eq!(a2, vec![Action::Context { line: 2 }]); // 作上下文（非 Match）
        assert!(e.stopped()); // 窗口耗尽（after=1 → tu=2）
        let a3: Vec<Action> = e.feed(3, 0, b"y", false, false);
        assert!(a3.is_empty()); // 已停
    }

    #[test]
    fn selected_in_window_without_limit_is_match() {
        // 实测：-C1（无 -m）于 "x x y" → 窗口内选中行触发新组（合并、无分隔）
        let acts = drive(&[(1, true), (2, true), (3, false)], 1, 1, None);
        assert!(
            acts.iter()
                .any(|(a, l)| matches!(a, Action::Match { line: 2 }) && *l == 2)
        );
        assert!(!acts.iter().any(|(a, _)| matches!(a, Action::Separator)));
    }

    #[test]
    fn leading_dedup_after_trailing() {
        // -C1 于 "a x b x c"：b(3) 作为组1尾随发出后，组2前导去重不重发
        let acts = drive(
            &[(1, false), (2, true), (3, false), (4, true), (5, false)],
            1,
            1,
            None,
        );
        let ctx3_count = acts
            .iter()
            .filter(|(a, l)| matches!(*a, Action::Context { line: 3 }) && *l == 3)
            .count();
        assert_eq!(ctx3_count, 1);
    }

    #[test]
    fn v_inversion_is_runner_side() {
        // -v 的选中集由 runner 计算（非选中行作为 selected 喂入），
        // 状态机本身对 -v 无感知——此测试固定该契约。
        let acts = drive(&[(1, true), (2, false), (3, true)], 1, 1, None);
        // selected 行：1、3；组 [1,2] 与 [2,3,4]→[2,3] 合并
        assert!(!acts.iter().any(|(a, _)| matches!(a, Action::Separator)));
    }

    #[test]
    fn huge_before_does_not_preallocate() {
        // 提示词第 6 节：上下文数字极大时内存随实际数据增长，不按 NUM 预分配
        let mut e = ContextEngine::new(u64::MAX, u64::MAX, None);
        for i in 1..=5u64 {
            let _ = e.feed(i, 0, b"x", i == 3, false);
        }
        assert!(e.pending.len() <= 5);
    }
}
