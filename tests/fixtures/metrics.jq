# Checks the Linux metric sources an unprivileged reader saw in the Debian guest.
# Each phase ran a known workload between two readings; the deltas must match it.

def check(message; condition): if condition then . else error(message) end;
def text(file): .[file].stdout;
def uptime: text("/proc/uptime") | split(" ")[0] | tonumber;
# user nice system idle iowait irq softirq steal; guest time is already in user.
def ticks: text("/proc/stat") | split("\n")[0] | split(" ") | map(select(. != "")) | .[1:9] | map(tonumber);
def busy(b; a): [a, b] | (.[0] | to_entries | map(.value - b[.key])) as $d |
    ($d | add) as $total | ($total - $d[3] - $d[4]) / $total;
def disks: text("/proc/diskstats") | split("\n") | map(select(. != "") | split(" ") | map(select(. != "")) |
    {key: .[2], value: {read: (.[5] | tonumber) * 512, written: (.[9] | tonumber) * 512}}) | from_entries;
def net: text("/proc/net/dev") | split("\n")[2:] | map(select(. != "") | split(":") |
    {key: (.[0] | gsub(" "; "")), value: (.[1] | split(" ") | map(select(. != "")) |
        {rx: (.[0] | tonumber), tx: (.[8] | tonumber)})}) | from_entries;
def arc: text("/proc/spl/kstat/zfs/arcstats") | split("\n")[2:] | map(select(. != "") | split(" ") |
    map(select(. != "")) | {key: .[0], value: (.[2] | tonumber)}) | from_entries;
def avg10(kind): text("/proc/pressure/" + kind) | split("\n")[0] | capture("avg10=(?<v>[0-9.]+)").v | tonumber;

def check_metrics:
    (.phases | map({key: .name, value: .}) | from_entries) as $p |
    check("unexpected phases"; (.phases | map(.name)) == ["idle", "cpu", "raw-disk", "loopback", "pool"]) |
    check("four CPUs"; .cpus == 4) |
    check("every source readable without groups";
        all(.phases[] | .before, .after | .[]; .exit == 0 and .stderr == "")) |
    check("monotonic readings"; all(.phases[]; (.after | uptime) > (.before | uptime))) |
    check("one busy CPU of four is about 25 percent";
        busy($p.cpu.before | ticks; $p.cpu.after | ticks) | . > 0.2 and . < 0.35) |
    check("idle stays below 10 percent";
        busy($p.idle.before | ticks; $p.idle.after | ticks) < 0.1) |
    check("diskstats sectors are 512 bytes";
        ($p["raw-disk"].after | disks.vdd.written) - ($p["raw-disk"].before | disks.vdd.written) == 33554432) |
    check("partitions repeat their disk's I/O"; ($p.pool.before | disks) as $b | ($p.pool.after | disks) as $a |
        $a.vdb1.written - $b.vdb1.written == $a.vdb.written - $b.vdb.written and $a.vdb.written > $b.vdb.written) |
    check("a zvol is a separate stacked row"; $p.idle.before | disks | has("zd0")) |
    check("/sys/block lists whole devices with their removable flag";
        $p.idle.before | text("/sys/block") | split("\n") | map(select(. != "") | split(" ") |
        {key: .[0], value: .[1]}) | from_entries |
        .vdb == "0" and .zd0 == "0" and .fd0 == "1" and .sr0 == "1" and (has("vdb1") | not)) |
    check("loopback counts payload plus headers";
        (($p.loopback.after | net.lo.rx) - ($p.loopback.before | net.lo.rx)) as $rx |
        $rx >= 16777216 and $rx < 18000000) |
    check("ARC grows with pool reads"; ($p.pool.after | arc.size) > ($p.pool.before | arc.size) + 200000000) |
    check("ARC target and maximum"; $p.idle.before | arc | .c > 0 and .c_max >= .c) |
    check("pressure averages"; all(["cpu", "memory", "io"][]; . as $k | $p.idle.before | avg10($k) >= 0));
