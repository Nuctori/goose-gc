//! 保守扫描（PDR §5.3/§5.4）：分配即户口，扫描即正义。

use crate::header::{header_of, header_of_mut, DropKind};
use crate::nest::{FreeBlock, NestInner, ObjectMeta};

/// 一次 collect 的 mark 统计（误标观测，PDR §8.2 leak_report）。
#[derive(Clone, Copy, Debug, Default)]
pub struct MarkStats {
    /// 扫描过的对象数。
    pub objects_scanned: u64,
    /// 读取的候选字总数。
    pub words_scanned: u64,
    /// 通过 16 对齐 + 堆区间 + 存活表命中的候选字（潜在引用边）。
    pub candidates: u64,
    /// 命中存活表但 magic 校验失败的候选字（被拦截的疑似误标）。
    pub magic_rejected: u64,
    /// 确认的引用边（magic 通过并压栈）。
    pub edges: u64,
}

/// 收集：从 Root Set 出发，逐字保守扫描对象内存，标记可达对象。
/// 迭代 mark（显式工作栈，HI-5/M-1：防环无限递归 + 深图栈溢出）。
pub fn collect(inner: &mut NestInner) {
    let mut stats = MarkStats::default();
    mark(&*inner, &mut stats);
    sweep(inner);
    inner.last_stats = stats;
}

/// P4：分代 minor 收集——只标记 young（age < OLD）+ dirty old 记录集，
/// 只 sweep young。old 对象不动（跨 minor 稳定存活）。
/// Lua 5.4/5.5 语义：young 存活晋升，old→young 引用由写记录集保活。
pub fn collect_minor(inner: &mut NestInner) {
    // P6-B1：dirty 在此消费（&mut 层 drain）——sweep 晋升的新 dirty 留到下轮。
    let dirty: Vec<u64> = inner.dirty.drain().collect();
    let mut stats = MarkStats::default();
    mark_minor(&*inner, &mut stats, dirty);
    sweep_minor(inner);
    inner.last_stats = stats;
}

/// minor 标记：只处理 young + dirty old（统一工作栈）。
/// 展开规则（不变量：old→young 引用只可能来自 with_mut 写 → dirty 集）：
///   - young（age < OLD）：标记 + 展开内容（找引用），发现 young 压栈
///   - old 且 dirty（未 visited）：展开内容（找 young 引用），不标记（不 sweep old）
///   - old 且非 dirty：跳过（不变量：无 young 引用）
///   - dirty old 展开发现的 young 压同一栈——主循环继续标记 + 展开（链式不漏）
///   - old 的 visited 借用 mark 位（major 全量复位；minor 不 sweep old，无冲突）
///
/// mark 模式：Major = 全量展开，Minor = 只 young + dirty old（经 mark_core 统一分派）。
#[derive(Clone, Copy)]
enum MarkMode<'a> {
    Major,
    Minor {
        dirty: &'a std::collections::HashSet<u64>,
    },
}

/// 统一 mark 主循环（P6 重构：mark / mark_minor 共用——消除重复的逐字扫描体）。
/// 栈内 id：young 一律标记 + 展开；old 仅 Minor 模式下 dirty 才展开（visited 借用 mark 位）。
fn mark_core(inner: &NestInner, stats: &mut MarkStats, mut stack: Vec<u64>, mode: MarkMode<'_>) {
    let heap_end = inner.base as usize + inner.cap;
    while let Some(id) = stack.pop() {
        let Some(&idx) = inner.id_index.get(&id) else {
            continue;
        };
        let meta = inner.objects[idx as usize];
        let hdr = unsafe { &mut *header_of_mut(meta.addr as *mut u8) };
        match mode {
            MarkMode::Major => {
                if hdr.mark != 0 {
                    continue; // 已标记（置位先行，防环）
                }
                hdr.mark = 1;
            }
            MarkMode::Minor { dirty } => {
                if hdr.age >= crate::header::Header::AGE_OLD {
                    // old：仅 dirty 且未 visited 才展开（找 young 引用）
                    if !dirty.contains(&id) || hdr.mark != 0 {
                        continue;
                    }
                    hdr.mark = 1; // visited（借用 mark 位）
                } else {
                    if hdr.mark != 0 {
                        continue;
                    }
                    hdr.mark = 1;
                }
            }
        }
        expand_children(inner, &mut stack, meta, hdr, stats, heap_end);
    }
}

/// 全量 mark（major）：复位全部 mark 位 + 展开所有可达对象。
fn mark(inner: &NestInner, stats: &mut MarkStats) {
    // F-A：先全量复位 mark 位——防上一轮 trace_fn panic 残留导致本轮跳扫
    for meta in &inner.objects {
        unsafe { (*header_of_mut(meta.addr as *mut u8)).mark = 0 };
    }
    let mut stack: Vec<u64> = inner.roots.iter().copied().collect();
    stack.extend(inner.pins.keys().copied());
    mark_core(inner, stats, stack, MarkMode::Major);
}

/// minor 标记：只处理 young + dirty old（统一 mark_core）。
/// 展开规则（不变量：old→young 引用只可能来自 with_mut 写 → dirty 集）：
///   - young（age < OLD）：标记 + 展开；dirty old：展开（找 young 引用）
///   - 非 dirty old：跳过；dirty old 展开发现的 young 压同一栈，链式不漏
fn mark_minor(inner: &NestInner, stats: &mut MarkStats, dirty: Vec<u64>) {
    // 只复位 young 的 mark 位（old 的 mark 位在 major 后已清；minor 不碰 old）
    for meta in &inner.objects {
        let hdr = unsafe { &mut *header_of_mut(meta.addr as *mut u8) };
        if hdr.age < crate::header::Header::AGE_OLD {
            hdr.mark = 0;
        }
    }
    let mut stack: Vec<u64> = inner.roots.iter().copied().collect();
    stack.extend(inner.pins.keys().copied());
    stack.extend(dirty.iter().copied());
    let dirty_set: std::collections::HashSet<u64> = dirty.into_iter().collect();
    mark_core(inner, stats, stack, MarkMode::Minor { dirty: &dirty_set });
}

/// 展开对象内容找引用（保守逐字 / trace_fn 精确）；新发现的 young 压主栈标记。
#[allow(clippy::too_many_arguments)]
fn expand_children(
    inner: &NestInner,
    stack: &mut Vec<u64>,
    meta: ObjectMeta,
    hdr: &mut crate::header::Header,
    stats: &mut MarkStats,
    heap_end: usize,
) {
    let payload = meta.addr;
    let size = hdr.size as usize;
    let scan_end = (payload + round_up8(size)).min(heap_end);
    stats.objects_scanned += 1;

    if let Some(trace_fn) = hdr.trace_fn {
        let mut visitor = crate::trace::GcVisitor {
            stack,
            inner,
            edges: 0,
        };
        unsafe { trace_fn(payload as *mut u8, &mut visitor) };
        stats.edges += visitor.edges;
    } else {
        let mut off = 0usize;
        while payload + off + 8 <= scan_end {
            stats.words_scanned += 1;
            let word = unsafe { std::ptr::read_unaligned((payload + off) as *const u64) } as usize;
            if word & 0xF != 0 || word < inner.base as usize || word >= heap_end {
                off += 8;
                continue;
            }
            if let Some(&child_idx) = inner.addr_index.get(&word) {
                stats.candidates += 1;
                let hdr2 = unsafe { &*header_of(word as *const u8) };
                if hdr2.is_valid() {
                    stats.edges += 1;
                    // minor：只把 young 目标压主栈（old 目标无需标记——不 sweep old）
                    if hdr2.age < crate::header::Header::AGE_OLD {
                        let child_id = inner.objects[child_idx as usize].id;
                        stack.push(child_id);
                    }
                } else {
                    stats.magic_rejected += 1;
                }
            }
            off += 8;
        }
    }
}

/// minor sweep：只处理 young——未标记回收（free-list + drop），标记晋升。
/// old 不动；dirty 集清空（下轮重新记录）。
/// 统一 sweep 核心（P6 重构：sweep / sweep_minor 共用）。
/// `young_only`：major = 全对象回收 + 存活者 age 重置 young1；minor = 只回收 young + 晋升。
fn sweep_core(inner: &mut NestInner, young_only: bool) {
    // 收集待移除（逆序 = 逆分配序）
    let mut doomed: Vec<(usize, usize, Option<DropKind>)> = Vec::new(); // (payload, size, drop_fn)
    for meta in inner.objects.iter().rev() {
        let hdr = unsafe { &*header_of(meta.addr as *const u8) };
        let sweepable = !young_only || hdr.age < crate::header::Header::AGE_OLD;
        if sweepable && hdr.mark == 0 {
            doomed.push((meta.addr, meta.size, hdr.drop_fn));
        }
    }

    // 逆分配序调 drop_fn（HR-4：panic → abort，防半清状态）
    for (payload, _, drop_fn) in doomed {
        call_drop(drop_fn, payload as *mut u8);
    }

    // 保留标记对象 + 重置 mark；未标记块进 free-list（gen 递增）
    let mut freed: Vec<FreeBlock> = Vec::new();
    inner.objects.retain(|meta| {
        let hdr = unsafe { &mut *header_of_mut(meta.addr as *mut u8) };
        let sweepable = !young_only || hdr.age < crate::header::Header::AGE_OLD;
        let keep = !sweepable || hdr.mark != 0;
        if keep {
            hdr.mark = 0; // 统一复位（含 old visited 清理）
            if sweepable {
                if young_only {
                    // 晋升：young0 → young1 → old（存活过 minor 才晋升）
                    if hdr.age == crate::header::Header::AGE_YOUNG0 {
                        hdr.age = crate::header::Header::AGE_YOUNG1;
                    } else {
                        hdr.age = crate::header::Header::AGE_OLD;
                        // P6-B1：晋升入 dirty——对象可能在 young 期经 with_mut 写入了 young
                        // 引用（mark_dirty 当时只记 age >= OLD）；晋升后若不展开，下轮 minor
                        // 漏标其 young 目标（活对象被 sweep = UAF）。
                        inner.dirty.insert(meta.id);
                    }
                } else {
                    // major：存活者重置 age=young1（下轮 minor 可展开全部，防漏标）
                    hdr.age = crate::header::Header::AGE_YOUNG1;
                }
            }
        } else {
            let gen = hdr.generation.wrapping_add(1); // H-4：地址复用 → gen 递增
            freed.push(FreeBlock {
                addr: meta.obj,
                size: meta.size,
                gen,
            });
        }
        keep
    });

    if young_only {
        // P6-B1：dirty 不清——collect_minor 层 drain 消费旧记录，此处保留晋升新记录
    } else {
        inner.dirty.clear(); // major 全量后旧记录无用（且下轮 minor 无 young 引用残留）
    }

    // 仅在有回收时做元数据维护（无回收则 objects/索引不变，跳过 O(N) 重建）
    if !freed.is_empty() {
        inner.free_list.extend(freed);
        merge_free_list(&mut inner.free_list);
        // F-D：清理被回收对象的 root/pin/borrow 残留
        inner.roots.retain(|id| inner.id_index.contains_key(id));
        inner.pins.retain(|id, _| inner.id_index.contains_key(id));
        inner
            .borrows
            .retain(|id, _| inner.id_index.contains_key(id));
        rebuild_index(inner);
    }
}

/// major sweep：全对象回收。
fn sweep(inner: &mut NestInner) {
    sweep_core(inner, false);
}

/// minor sweep：只处理 young（未标记回收 + 存活晋升）；old 不动。
fn sweep_minor(inner: &mut NestInner) {
    sweep_core(inner, true);
}

/// 拆巢：逆分配序 drop 全部对象（内存释放由 `Nest::destroy` 统一 munmap）。
pub fn destroy_all(inner: &mut NestInner) {
    let doomed: Vec<(usize, Option<DropKind>)> = inner
        .objects
        .iter()
        .rev()
        .map(|m| {
            let hdr = unsafe { &*header_of(m.addr as *const u8) };
            (m.addr, hdr.drop_fn)
        })
        .collect();

    for (payload, drop_fn) in doomed {
        call_drop(drop_fn, payload as *mut u8);
    }

    inner.objects.clear();
    inner.addr_index.clear();
    inner.id_index.clear();
    inner.roots.clear();
    inner.pins.clear();
    inner.borrows.clear();
    inner.dirty.clear();
    inner.free_list.clear();
    inner.bump = 0;
    inner.last_stats = MarkStats::default(); // LW-7：destroy 后不返回陈旧统计
}

/// 相邻块合并（地址连续 → 合成大块；gen 取较高者，保守方向安全）。
fn merge_free_list(list: &mut Vec<FreeBlock>) {
    if list.len() < 2 {
        return;
    }
    list.sort_by_key(|b| b.addr);
    let mut out: Vec<FreeBlock> = Vec::with_capacity(list.len());
    for blk in list.drain(..) {
        if let Some(last) = out.last_mut() {
            if last.addr + last.size == blk.addr {
                last.size += blk.size;
                last.gen = last.gen.max(blk.gen);
                continue;
            }
        }
        out.push(blk);
    }
    *list = out;
}

fn rebuild_index(inner: &mut NestInner) {
    inner.addr_index.clear();
    inner.id_index.clear();
    for (i, meta) in inner.objects.iter().enumerate() {
        inner.addr_index.insert(meta.addr, i as u32);
        inner.id_index.insert(meta.id, i as u32);
    }
}

#[inline]
fn call_drop(drop_fn: Option<DropKind>, payload: *mut u8) {
    // HR-4：drop_fn panic → 记录并 abort（防半清状态 double-drop）
    let result = match drop_fn {
        Some(DropKind::Rust(f)) => {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { f(payload) }))
        }
        Some(DropKind::C(f)) => {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { f(payload) }))
        }
        None => return,
    };
    if result.is_err() {
        eprintln!("GOOSE: drop_fn panicked — aborting（HR-4，防半清状态）");
        std::process::abort();
    }
}

#[inline]
fn round_up8(n: usize) -> usize {
    (n + 7) & !7
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_adjacent_blocks() {
        let mut list = vec![
            FreeBlock {
                addr: 0x1000,
                size: 32,
                gen: 1,
            },
            FreeBlock {
                addr: 0x1020,
                size: 16,
                gen: 3,
            },
            FreeBlock {
                addr: 0x2000,
                size: 8,
                gen: 2,
            },
        ];
        merge_free_list(&mut list);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].addr, 0x1000);
        assert_eq!(list[0].size, 48);
        assert_eq!(list[0].gen, 3, "gen 取较高者");
        assert_eq!(list[1].addr, 0x2000);
    }
}
