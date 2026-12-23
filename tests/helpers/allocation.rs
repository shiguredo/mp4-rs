//! テスト中だけスレッドごとの割り当て量を数えるアロケーターと計測関数

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

thread_local! {
    /// 現在のスレッドで割り当て量を数えるかどうか
    static COUNT_ALLOCATIONS: Cell<bool> = const { Cell::new(false) };

    /// 現在のスレッドで数えた割り当てバイト数の合計
    static ALLOCATED_BYTES: Cell<usize> = const { Cell::new(0) };

    /// 現在のスレッドで数えた割り当て中のバイト数
    static LIVE_BYTES: Cell<usize> = const { Cell::new(0) };

    /// 現在のスレッドで数えた割り当て中のバイト数の最大値
    static PEAK_BYTES: Cell<usize> = const { Cell::new(0) };
}

/// テスト中だけスレッドごとの割り当て量を数えるアロケーター
struct CountingAllocator;

// 安全性: すべての割り当て操作を標準ライブラリの `System` に委譲する。
// `GlobalAlloc` の契約は `System` が満たし、追加の操作は割り当て量の記録だけである。
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_allocation(layout.size());
        // 安全性: `System` に委譲する。レイアウトの妥当性は呼び出し側の `GlobalAlloc` 契約による。
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record_allocation(layout.size());
        // 安全性: `System` に委譲する。レイアウトの妥当性は呼び出し側の `GlobalAlloc` 契約による。
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        record_deallocation(layout.size());
        // 安全性: `System` に委譲する。ポインターとレイアウトの妥当性は呼び出し側の契約による。
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record_reallocation(layout.size(), new_size);
        // 安全性: `System` に委譲する。ポインターとレイアウトの妥当性は呼び出し側の契約による。
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL_ALLOCATOR: CountingAllocator = CountingAllocator;

/// 現在のスレッドが割り当て量を数えていれば、割り当てたバイト数を加算する
fn record_allocation(size: usize) {
    let _ = COUNT_ALLOCATIONS.try_with(|counting| {
        if counting.get() {
            let _ = ALLOCATED_BYTES.try_with(|allocated| {
                allocated.set(allocated.get().saturating_add(size));
            });
            let _ = LIVE_BYTES.try_with(|live| {
                let new_live = live.get().saturating_add(size);
                live.set(new_live);
                let _ = PEAK_BYTES.try_with(|peak| peak.set(peak.get().max(new_live)));
            });
        }
    });
}

/// 現在のスレッドが割り当て量を数えていれば、解放したバイト数を引く
fn record_deallocation(size: usize) {
    let _ = COUNT_ALLOCATIONS.try_with(|counting| {
        if counting.get() {
            let _ = LIVE_BYTES.try_with(|live| live.set(live.get().saturating_sub(size)));
        }
    });
}

/// 現在のスレッドが割り当て量を数えていれば、再確保の前後のサイズを反映する
///
/// `ALLOCATED_BYTES` には再確保後のサイズを加算し、`LIVE_BYTES` / `PEAK_BYTES` は
/// 旧サイズを引いて新サイズを足した論理的なサイズで更新する。再確保中に旧領域と
/// 新領域が一時的に同時に存在する場合のバイト数は含まない。
fn record_reallocation(old_size: usize, new_size: usize) {
    let _ = COUNT_ALLOCATIONS.try_with(|counting| {
        if counting.get() {
            let _ = ALLOCATED_BYTES.try_with(|allocated| {
                allocated.set(allocated.get().saturating_add(new_size));
            });
            let _ = LIVE_BYTES.try_with(|live| {
                let new_live = live.get().saturating_sub(old_size).saturating_add(new_size);
                live.set(new_live);
                let _ = PEAK_BYTES.try_with(|peak| peak.set(peak.get().max(new_live)));
            });
        }
    });
}

/// 割り当て量の計測中だけ有効にし、終了時に必ず無効へ戻す
struct AllocationCountingGuard;

impl Drop for AllocationCountingGuard {
    fn drop(&mut self) {
        let _ = COUNT_ALLOCATIONS.try_with(|counting| counting.set(false));
    }
}

/// 現在のスレッドで発生した割り当てバイト数の合計と、割り当て中の論理バイト数の最大値を測る
///
/// 戻り値は `(f の戻り値, 割り当てバイト数の合計, 割り当て中の論理バイト数の最大値)` である。
/// 計測開始前に確保した領域は 0 から数え直し、計測中に解放した分は `LIVE_BYTES` から
/// 差し引く（0 未満にはならない）。計測開始前に確保した領域を計測中に解放すると、その分が
/// 計測中の割り当てを打ち消して最大値を過小評価し得るため、計測対象の処理は計測前に確保した
/// 領域を解放しないこと。
pub(crate) fn measure_thread_allocations_and_peak<T>(f: impl FnOnce() -> T) -> (T, usize, usize) {
    ALLOCATED_BYTES.with(|allocated| allocated.set(0));
    LIVE_BYTES.with(|live| live.set(0));
    PEAK_BYTES.with(|peak| peak.set(0));
    COUNT_ALLOCATIONS.with(|counting| counting.set(true));
    let _guard = AllocationCountingGuard;
    let result = f();
    let allocated = ALLOCATED_BYTES.with(|allocated| allocated.get());
    let peak = PEAK_BYTES.with(|peak| peak.get());
    (result, allocated, peak)
}
