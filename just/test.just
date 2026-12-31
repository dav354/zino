set default-list
set working-directory := '..'

lab := 'nix develop .#lab --command'

[doc('Rust tests of the workspace; pass extra cargo options')]
[group('rust')]
rust *args:
    cargo test --locked --workspace {{ args }}

[doc('Line coverage of the workspace tests')]
[group('rust')]
cov:
    cargo llvm-cov --locked --workspace --summary-only

# Each job copies the build, which is too much for a /tmp in memory.
[doc('Mutation testing of plans, helper, roles and sign-in, one job for each CPU; pass a smaller number first, then cargo-mutants options')]
[env('CARGO_PROFILE_DEV_DEBUG', '0')]
[env('NEXTEST_TEST_THREADS', '2')]
[env('RUSTFLAGS', '-Clink-arg=-fuse-ld=mold')]
[env('TMPDIR', '/var/tmp')]
[group('rust')]
mutants jobs=num_cpus() *args:
    cargo mutants --jobs {{ jobs }} --timeout 600 --test-tool nextest --package zino-core --package zino-helper --package zino-system --test-workspace true --file 'crates/core/src/{accounts,change,config,parameter,schedule,share}.rs' --file 'crates/core/src/{change,parameter,schedule,share}/**' --file 'crates/helper/src/**' --file 'crates/system/src/{accounts,pam,settings}.rs' {{ args }}

[arg('seconds', pattern='[0-9]+', help='for each target')]
[doc('Fuzz the helper protocol and the native output parsers')]
[group('rust')]
fuzz seconds='60':
    python3 fuzz/seeds.py
    for target in $(cargo fuzz list); do cargo fuzz run --sanitizer none $target -- -max_total_time={{ seconds }} -timeout=5 || exit 1; done

[doc('Browser tests on an invented NAS; pass extra Playwright options')]
[group('browser')]
browser *args:
    {{ lab }} cargo build --locked --example nas
    {{ lab }} playwright test --config tests/e2e/playwright.config.js {{ args }}

[doc('Browser tests in Firefox, without comparing images')]
[group('browser')]
firefox *args: (browser '--project=firefox' args)

[arg('system', long, pattern='debian|ubuntu|pve|pbs', help='what the guests run')]
[doc('Scenarios in throwaway guests, such as e2e, e2e-nfs or all')]
[group('guests')]
guests system='debian' *scenarios='e2e':
    {{ lab }} tests/vm/capture.py --system {{ system }} {{ scenarios }}
