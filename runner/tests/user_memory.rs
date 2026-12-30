//! User-memory checks against the real kernel: lazy zero pages, the shared
//! read-only image cache, and `ram.free` accounting.

mod common;

use common::*;
use sver_vm::syscall::{APP_LAUNCH, APP_WAIT, YIELD};

const PAGE: u64 = 4096;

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
fn user_pages_are_allocated_on_first_touch() {
    // `small` has an image of text and one data page. `lazy` has the same
    // image plus 40 zero-filled BSS pages that no code touches at load.
    let mut small = Asm::new();
    small.print_ram_free("small: free ", CODE_BASE + 0x1000);
    small.print("small: ok\n");
    small.exit(0);
    small.spin();
    let (small_elf, _) = small.finish_layout(1, 0);

    let data = CODE_BASE + 0x1000;
    let mut lazy = Asm::new();
    lazy.print_ram_free("lazy: before ", data);
    lazy.store_touch(data + 0x1000);
    lazy.load_touch(data + 0x2000);
    lazy.store_touch(data + 40 * 0x1000);
    lazy.print_ram_free("lazy: after ", data);
    lazy.print("lazy: ok\n");
    lazy.exit(0);
    lazy.spin();
    let (lazy_elf, _) = lazy.finish_layout(1, 40);

    // Run one app per boot so console output cannot interleave.
    let small_volume = temp_volume("memory-small");
    install_app(&small_volume, "small", &app_manifest("Small"), &small_elf);
    boot(&small_volume, &["small"]);
    let (status, small_log) = run_kernel(&small_volume, 1.5);
    assert!(status.success(), "sver failed: {small_log}");
    assert!(
        small_log.contains("small: ok"),
        "small app did not finish: {small_log}"
    );
    assert!(
        !small_log.contains("kernel: app killed"),
        "an app was killed: {small_log}"
    );
    assert!(
        !small_log.contains("kernel: panic"),
        "kernel panicked: {small_log}"
    );
    assert!(
        !small_log.contains("kernel: trap"),
        "kernel trap: {small_log}"
    );

    let lazy_volume = temp_volume("memory-lazy");
    install_app(&lazy_volume, "lazy", &app_manifest("Lazy"), &lazy_elf);
    boot(&lazy_volume, &["lazy"]);
    let (status, log) = run_kernel(&lazy_volume, 1.5);
    assert!(status.success(), "sver failed: {log}");
    assert!(log.contains("lazy: ok"), "lazy app did not finish: {log}");
    assert!(
        !log.contains("kernel: app killed"),
        "an app was killed: {log}"
    );
    assert!(!log.contains("kernel: panic"), "kernel panicked: {log}");
    assert!(!log.contains("kernel: trap"), "kernel hit a trap: {log}");

    let small_free = ram_free(&small_log, "small: free ");
    let before = ram_free(&log, "lazy: before ");
    let after = ram_free(&log, "lazy: after ");
    // Both boots have the same number of image pages at load. The 40 BSS
    // pages of `lazy` are not reserved at load.
    assert_eq!(
        before, small_free,
        "lazy image reserved BSS pages at load: {log}"
    );
    // Three touched BSS pages were allocated on first use.
    assert_eq!(
        free_delta(before, after),
        -(3 * PAGE as i64),
        "expected three lazy pages to be allocated: {log}"
    );
}

#[test]
fn read_only_image_pages_are_shared_between_copies() {
    // `plain` has two read-only text pages and one file-backed data page. It
    // yields forever, so copies stay loaded while the launcher measures.
    let mut plain = Asm::new();
    plain.label("loop");
    plain.li(17, YIELD);
    plain.ecall();
    plain.j("loop");
    let (plain_elf, _) = plain.finish_layout(2, 0);

    let data = CODE_BASE + 0x1000;
    let mut launcher = Asm::new();
    launcher.print_ram_free("launcher: before ", data);
    let id = launcher.text("plain");
    for marker in ["launcher: first ", "launcher: second "] {
        launcher.li_target(10, Target::Str(id));
        launcher.li(11, 5);
        launcher.li(12, 0);
        launcher.li(13, 0);
        launcher.li(17, APP_LAUNCH);
        launcher.ecall();
        launcher.expect(0, "fail");
        launcher.print_ram_free(marker, data);
    }
    launcher.print("launcher: ok\n");
    launcher.exit(0);
    launcher.spin();
    launcher.label("fail");
    launcher.print("launcher: FAIL\n");
    launcher.exit(1);
    launcher.spin();
    let (launcher_elf, _) = launcher.finish_layout(1, 0);

    let volume = temp_volume("memory-shared");
    install_app(&volume, "plain", &app_manifest("Plain"), &plain_elf);
    install_app(
        &volume,
        "launcher",
        &app_manifest("Launcher"),
        &launcher_elf,
    );
    boot(&volume, &["launcher"]);

    let (status, log) = run_kernel(&volume, 1.5);
    assert!(status.success(), "sver failed: {log}");
    assert!(
        log.contains("launcher: ok"),
        "launcher did not finish: {log}"
    );
    assert!(!log.contains("launcher: FAIL"), "launcher failed: {log}");
    assert!(!log.contains("kernel: panic"), "kernel panicked: {log}");
    assert!(!log.contains("kernel: trap"), "kernel hit a trap: {log}");

    let before = ram_free(&log, "launcher: before ");
    let first = ram_free(&log, "launcher: first ");
    let second = ram_free(&log, "launcher: second ");
    // Two copies coexist. The first copy allocated one leaf page table, two
    // shared text pages and one private data page. The second copy allocated
    // its own leaf page table and only its data page; the text pages are shared.
    assert_eq!(
        free_delta(before, first),
        -(4 * PAGE as i64),
        "first copy did not allocate its image pages as expected: {log}"
    );
    assert_eq!(
        free_delta(first, second),
        -(2 * PAGE as i64),
        "second copy did not share read-only text pages: {log}"
    );
}

#[test]
fn shared_image_pages_are_freed_when_the_last_copy_exits() {
    // `plain` exits at once. The launcher loads two copies before either runs,
    // then waits for both, and checks that all child pages came back.
    let mut plain = Asm::new();
    plain.li(8, 5000);
    plain.label("spin");
    plain.li(17, YIELD);
    plain.ecall();
    plain.addi(8, 8, -1);
    plain.bne(8, 0, "spin");
    plain.exit(0);
    plain.spin();
    let (plain_elf, _) = plain.finish_layout(1, 0);

    let data = CODE_BASE + 0x1000;
    let mut launcher = Asm::new();
    launcher.print_ram_free("exit: before ", data);
    let id = launcher.text("plain");
    for marker in ["exit: first ", "exit: second "] {
        launcher.li_target(10, Target::Str(id));
        launcher.li(11, 5);
        launcher.li(12, 0);
        launcher.li(13, 0);
        launcher.li(17, APP_LAUNCH);
        launcher.ecall();
        launcher.expect(0, "fail");
        launcher.print_ram_free(marker, data);
    }
    for _ in 0..2 {
        launcher.li(10, data);
        launcher.li(11, 4);
        launcher.li(17, APP_WAIT);
        launcher.ecall();
        launcher.expect(0, "fail");
    }
    launcher.print_ram_free("exit: after ", data);
    launcher.print("exit: ok\n");
    launcher.exit(0);
    launcher.spin();
    launcher.label("fail");
    launcher.print("exit: FAIL\n");
    launcher.exit(1);
    launcher.spin();
    let (launcher_elf, _) = launcher.finish_layout(1, 0);

    let volume = temp_volume("memory-exit");
    install_app(&volume, "plain", &app_manifest("Plain"), &plain_elf);
    install_app(
        &volume,
        "launcher",
        &app_manifest("Launcher"),
        &launcher_elf,
    );
    boot(&volume, &["launcher"]);

    let (status, log) = run_kernel(&volume, 2.0);
    assert!(status.success(), "sver failed: {log}");
    assert!(log.contains("exit: ok"), "launcher did not finish: {log}");
    assert!(!log.contains("exit: FAIL"), "launcher failed: {log}");
    assert!(!log.contains("kernel: panic"), "kernel panicked: {log}");
    assert!(!log.contains("kernel: trap"), "kernel hit a trap: {log}");
    let before = ram_free(&log, "exit: before ");
    let first = ram_free(&log, "exit: first ");
    let second = ram_free(&log, "exit: second ");
    let after = ram_free(&log, "exit: after ");
    assert!(
        second < first,
        "two copies did not share their text page: {log}"
    );
    assert_eq!(
        after, before,
        "shared or leaf pages leaked after both copies exited: {log}"
    );
}
