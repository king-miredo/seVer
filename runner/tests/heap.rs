//! Heap memory syscall checks against the real kernel: grow, shrink, rounding,
//! limits and rollback when RAM runs out.

mod common;

use common::*;
use sver_vm::syscall::{ERR_BAD_COMMAND, ERR_NO_SPACE, MEM_GET_SIZE, MEM_SET_SIZE};

const PAGE: u64 = 4096;
const HEAP_BASE: u32 = 0x4100_0000;
const HEAP_MAX: u32 = 0x3f00_0000;

fn ram_free(log: &str, prefix: &str) -> u64 {
    let start = log
        .find(prefix)
        .unwrap_or_else(|| panic!("missing {prefix}: {log}"))
        + prefix.len();
    let rest = &log[start..];
    let end = rest.find('\n').unwrap_or(rest.len());
    rest[..end]
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("bad number after {prefix}: {log}"))
}

fn free_delta(before: u64, after: u64) -> i64 {
    after as i64 - before as i64
}

#[test]
fn heap_grows_rounds_and_frees() {
    let data = CODE_BASE + 0x1000;
    let mut app = Asm::new();
    app.print_ram_free("heap: before ", data);
    app.sys(MEM_GET_SIZE, [0, 0, 0, 0]);
    app.expect(0, "fail");
    app.sys(MEM_SET_SIZE, [2 * 4096, 0, 0, 0]);
    app.expect(2 * 4096, "fail");
    app.store_touch(HEAP_BASE);
    app.store_touch(HEAP_BASE + 2 * 4096 - 4);
    app.print_ram_free("heap: grow ", data);
    app.sys(MEM_GET_SIZE, [0, 0, 0, 0]);
    app.expect(2 * 4096, "fail");
    // 4097 bytes rounds up to two pages and changes nothing.
    app.sys(MEM_SET_SIZE, [4097, 0, 0, 0]);
    app.expect(2 * 4096, "fail");
    app.sys(MEM_GET_SIZE, [0, 0, 0, 0]);
    app.expect(2 * 4096, "fail");
    app.sys(MEM_SET_SIZE, [4096, 0, 0, 0]);
    app.expect(4096, "fail");
    app.print_ram_free("heap: shrink ", data);
    app.sys(MEM_GET_SIZE, [0, 0, 0, 0]);
    app.expect(4096, "fail");
    app.sys(MEM_SET_SIZE, [0, 0, 0, 0]);
    app.expect(0, "fail");
    app.print_ram_free("heap: free ", data);
    app.sys(MEM_GET_SIZE, [0, 0, 0, 0]);
    app.expect(0, "fail");
    app.print("heap: ok\n");
    app.exit(0);
    app.spin();
    app.label("fail");
    app.print("heap: FAIL\n");
    app.exit(1);
    app.spin();
    let (elf, _) = app.finish_layout(1, 0);

    let volume = temp_volume("heap-grow");
    install_app(&volume, "heap", &app_manifest("Heap"), &elf);
    boot(&volume, &["heap"]);
    let (status, log) = run_kernel(&volume, 1.5);
    assert!(status.success(), "sver failed: {log}");
    assert!(log.contains("heap: ok"), "heap app did not finish: {log}");
    assert!(!log.contains("heap: FAIL"), "heap app failed: {log}");
    assert!(!log.contains("kernel: panic"), "kernel panicked: {log}");
    assert!(!log.contains("kernel: trap"), "kernel hit a trap: {log}");

    let before = ram_free(&log, "heap: before ");
    let grown = ram_free(&log, "heap: grow ");
    let shrunk = ram_free(&log, "heap: shrink ");
    let freed = ram_free(&log, "heap: free ");
    // Growth allocates one leaf page table and two heap pages.
    assert_eq!(
        free_delta(before, grown),
        -(3 * PAGE as i64),
        "growth did not allocate a leaf table and two pages: {log}"
    );
    // Shrinking to one page frees only the second heap page.
    assert_eq!(
        free_delta(grown, shrunk),
        PAGE as i64,
        "shrink did not free one heap page: {log}"
    );
    // Shrinking to zero frees the last page and the empty leaf table.
    assert_eq!(
        free_delta(shrunk, freed),
        2 * PAGE as i64,
        "shrink to zero did not free the last page and leaf table: {log}"
    );
    assert_eq!(
        freed, before,
        "heap pages leaked after shrink to zero: {log}"
    );
}

#[test]
fn heap_limits_and_failed_growth_keep_the_old_heap() {
    let data = CODE_BASE + 0x1000;
    let mut app = Asm::new();
    app.print_ram_free("heap: before ", data);
    app.sys(MEM_SET_SIZE, [1, 0, 0, 0]);
    app.expect(4096, "fail");
    app.store_touch(HEAP_BASE);
    app.print_ram_free("heap: set ", data);
    // Over the limit: rejected with no change.
    app.sys(MEM_SET_SIZE, [HEAP_MAX + 1, 0, 0, 0]);
    app.expect(ERR_BAD_COMMAND, "fail");
    app.sys(MEM_GET_SIZE, [0, 0, 0, 0]);
    app.expect(4096, "fail");
    // Within the limit but larger than RAM: out of space, full rollback.
    app.sys(MEM_SET_SIZE, [HEAP_MAX, 0, 0, 0]);
    app.expect(ERR_NO_SPACE, "fail");
    app.sys(MEM_GET_SIZE, [0, 0, 0, 0]);
    app.expect(4096, "fail");
    // The old page still holds its data after the failed growth.
    app.lw_abs(7, HEAP_BASE);
    app.li(28, 0x5a5a_1234);
    app.bne(7, 28, "fail");
    app.print_ram_free("heap: failed ", data);
    app.sys(MEM_SET_SIZE, [0, 0, 0, 0]);
    app.expect(0, "fail");
    app.print_ram_free("heap: free ", data);
    app.print("heap: ok\n");
    app.exit(0);
    app.spin();
    app.label("fail");
    app.print("heap: FAIL\n");
    app.exit(1);
    app.spin();
    let (elf, _) = app.finish_layout(1, 0);

    let volume = temp_volume("heap-limits");
    install_app(&volume, "heap", &app_manifest("Heap"), &elf);
    boot(&volume, &["heap"]);
    let (status, log) = run_kernel(&volume, 2.0);
    assert!(status.success(), "sver failed: {log}");
    assert!(log.contains("heap: ok"), "heap app did not finish: {log}");
    assert!(!log.contains("heap: FAIL"), "heap app failed: {log}");
    assert!(!log.contains("kernel: panic"), "kernel panicked: {log}");
    assert!(!log.contains("kernel: trap"), "kernel hit a trap: {log}");

    let before = ram_free(&log, "heap: before ");
    let set = ram_free(&log, "heap: set ");
    let failed = ram_free(&log, "heap: failed ");
    let freed = ram_free(&log, "heap: free ");
    // One heap page and its leaf page table.
    assert_eq!(
        free_delta(before, set),
        -(2 * PAGE as i64),
        "set did not allocate a leaf table and one page: {log}"
    );
    assert_eq!(
        failed, set,
        "failed growth did not roll back all its pages: {log}"
    );
    assert_eq!(
        free_delta(set, freed),
        2 * PAGE as i64,
        "shrink to zero did not free the page and leaf table: {log}"
    );
    assert_eq!(
        freed, before,
        "heap pages leaked after failed growth: {log}"
    );
}
