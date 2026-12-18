# Use the same checks on the live tasks report and the saved fixture.
def check(message; condition): if condition then . else error(message) end;

def decode: try fromjson catch error("invalid status JSON");
def pool: .probes[0].stdout | decode | .pools.tank;
def scan: pool.scan_stats;
def leaves: [pool | .. | objects | select(.vdev_type? == "disk")];
def trimmed(state): leaves | map(select(.name != "vdd")) | length == 2 and all(.[]; .trim_state == state);
def unit: .probes[1].stdout | [splits("\n") | select(. != "") | capture("^(?<key>[^=]+)=(?<value>.*)$")] | from_entries;
def paused: .scrub_pause != "0";
def lines: [.stdout | splits("\n") | select(. != "") | fromjson];
def zed_classes: lines | map(.MESSAGE | capture("^eid=[0-9]+ class=(?<c>[a-z_]+) pool='tank'").c? // empty);

def check_tasks:
(.stages | map({key: .stage, value: .}) | from_entries) as $s |

check("unexpected reader, versions or permissions"; .timers_present and
    all(.baseline[]; .exit == 0 and .stderr == "") and
    (.baseline[0].stdout | test("^uid=[0-9]+\\(watcher\\) gid=([0-9]+)\\(watcher\\) groups=\\1\\(watcher\\)\n$")) and
    (.baseline[1].stdout | test("^zfs-[^\n]+\nzfs-kmod-[^\n]+\n$")) and
    .baseline[2].stdout == "666 root root\n" and
    .baseline[3].stdout == "1048576\n" and
    .baseline[5].stdout == "active\nactive\n" and
    .baseline[6].stdout == "/var/log/journal 2755 root systemd-journal\n/run/log/journal 2755 root systemd-journal\n"
) |
check("expected Debian's timer templates and cron job"; all(.schedules[]; .exit == 0) and
    (.schedules[0].stdout as $files |
        all("zfs-scrub-monthly@.timer", "zfs-scrub@.service", "zfs-trim-weekly@.timer", "zfs-trim@.service";
            . as $unit | $files | contains($unit))) and
    (.schedules[1].stdout | contains("ExecStop=-/bin/sh -c '/usr/sbin/zpool scrub -p %i")) and
    (.schedules[3].stdout | contains("/usr/lib/zfs-linux/scrub") and contains("/usr/lib/zfs-linux/trim")) and
    (.schedules[6].stdout | contains("Unit=zfs-scrub@tank.service") and contains("Unit=zfs-trim@tank.service"))
) |
check("unexpected stages"; (.stages | map(.stage)) == ["idle", "scrub-running", "scrub-paused", "scrub-cancelled",
    "timer-scrub-running", "timer-scrub-stopped", "timer-scrub-finished",
    "trim-running", "trim-suspended", "trim-finished", "resilver-running", "resilver-finished"] and
    all(.stages[].probes[]; .exit == 0 and .stderr == "")
) |
check("unexpected scrub states over SSH";
    ($s.idle | scan) == null and
    ($s["scrub-running"] | scan | .function == "SCRUB" and .state == "SCANNING" and (paused | not)) and
    ($s["scrub-paused"] | scan | .state == "SCANNING" and paused) and
    ($s["scrub-cancelled"] | scan | .state == "CANCELED" and .end_time != "0") and
    ($s["scrub-running"] | scan.start_time) == ($s["scrub-cancelled"] | scan.start_time)
) |
# Stopping the unit pauses the scrub; the next invocation resumes the same scrub.
check("unexpected scrub states under the timer unit";
    ($s["timer-scrub-running"] | (scan | .state == "SCANNING" and (paused | not)) and unit.ActiveState == "active") and
    ($s["timer-scrub-stopped"] | (scan | .state == "SCANNING" and paused) and unit.ActiveState == "inactive") and
    ($s["timer-scrub-finished"] | (scan | .state == "FINISHED") and unit.ActiveState == "inactive" and unit.Result == "success") and
    ([$s["timer-scrub-running", "timer-scrub-stopped", "timer-scrub-finished"] | scan.start_time] | unique | length == 1) and
    ($s["timer-scrub-running"] | scan.start_time) != ($s["scrub-running"] | scan.start_time) and
    ($s["timer-scrub-running"] | unit.InvocationID) != ($s["timer-scrub-finished"] | unit.InvocationID)
) |
check("unexpected TRIM states";
    ($s.idle | trimmed("UNTRIMMED")) and ($s["trim-running"] | trimmed("ACTIVE")) and
    ($s["trim-suspended"] | trimmed("SUSPENDED")) and ($s["trim-finished"] | trimmed("COMPLETE") and unit.Result == "success")
) |
check("unexpected resilver states";
    ($s["resilver-running"] | scan | .function == "RESILVER" and .state == "SCANNING") and
    ($s["resilver-finished"] | scan | .function == "RESILVER" and .state == "FINISHED") and
    ($s["resilver-finished"] | leaves | map(.name) | sort) == ["vdb", "vdd"]
) |
check("expected denied history and events, and no JSON events";
    (.history[0] | .exit == 1 and (.stderr | contains("permission denied"))) and
    (.events[0] | .exit == 255 and (.stderr | contains("cannot get event: permission denied"))) and
    (.events[1] | .exit == 2 and (.stderr | startswith("invalid option 'j'"))) and
    (.root_reference[0] | .exit == 0 and (.stdout | contains("sysevent.fs.zfs.scrub_start")))
) |
check("expected journal access only with systemd-journal";
    (.journal | map(.as)) == ["watcher", "watcher", "journal", "journal"] and
    all(.journal[0, 1]; .exit == 1 and .stdout == "" and (.stderr | contains("insufficient permissions"))) and
    all(.journal[2, 3]; .exit == 0)
) |
check("expected ZED events in the journal"; (.journal[2] | zed_classes) as $zed |
    ($zed | map(select(startswith("scrub_")))) ==
        ["scrub_start", "scrub_paused", "scrub_abort", "scrub_start", "scrub_paused", "scrub_resume", "scrub_finish"] and
    ($zed | map(select(startswith("resilver_")))) == ["resilver_start", "resilver_finish"] and
    all("trim_start", "trim_suspend", "trim_resume", "trim_finish"; . as $c | $zed | map(select(. == $c)) | length == 2)
) |
check("expected two scrub invocations and one TRIM invocation in the journal"; (.journal[3] | lines) as $units |
    ($units | map(select(.UNIT == "zfs-scrub@tank.service") | .INVOCATION_ID) | unique | length == 2) and
    ($units | map(select(.UNIT == "zfs-trim@tank.service") | .INVOCATION_ID) | unique | length == 1) and
    all($units[]; .__CURSOR | test("^s=[0-9a-f]+;i=[0-9a-f]+;"))
);
