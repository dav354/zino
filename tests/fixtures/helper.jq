# Checks the foreground helper lab: what sudo passes, who reaches the socket,
# and which scrub and TRIM commands need root.

def check(message; condition): if condition then . else error(message) end;
def by_name(list): list | map({key: .name, value: .}) | from_entries;
def env: .stdout | split("\n") | map(select(contains("=")) | capture("^(?<k>[^=]+)=(?<v>.*)$")) |
    map({key: .k, value: .v}) | from_entries;

def check_helper:
    (.alice | tostring) as $alice |
    by_name(.sudo) as $s | by_name(.socket) as $k | by_name(.zpool) as $z |
    check("no probe hit its 30 s limit"; all(.sudo[], .socket[], .zpool[]; .exit != 124)) |
    check("sudo names the invoking account"; ($s["sudo-env"] | env) as $e |
        $e.SUDO_UID == $alice and $e.SUDO_USER == "alice" and $e.USER == "root") |
    check("sudo runs as root"; $s["sudo-uid"].stdout == "0\n") |
    check("a full sudo rule lets the caller set variables, even SUDO_UID";
        ($s["sudo-inject"] | env).ZFSUI_EVIL == "1" and ($s["sudo-forge"] | env).SUDO_UID == "1002") |
    check("a narrow rule allows its command only"; $s["sudo-narrow"].exit == 0 and
        $s["sudo-narrow-other"].exit != 0) |
    check("a narrow rule refuses caller variables";
        $s["sudo-narrow-inject"].exit != 0 and $s["sudo-narrow-forge"].exit != 0) |
    check("socket directory and file"; $k["socket-stat"].stdout == "755 root root\n600 alice root\n") |
    check("the operator connects"; $k["connect-alice"].stdout == "accepted\n") |
    check("other accounts cannot connect"; $k["connect-bob"].exit != 0 and
        ($k["connect-bob"].stdout | contains("Permission denied"))) |
    check("the operator cannot replace the socket"; $k["replace-alice"].exit != 0) |
    check("root connects but SO_PEERCRED says uid 0"; $k["connect-root"].stdout == "refused\n" and
        (.server | contains("peer uid=0"))) |
    check("the socket is removed on exit"; $k["socket-gone"].exit == 0) |
    check("the operator cannot scrub or trim without root";
        $z["scrub-alice"].exit != 0 and $z["trim-alice"].exit != 0 and $z["status-alice"].exit == 0) |
    check("scrub transitions"; ($z["scrub-start"].after.scan | .state == "SCANNING" and .scrub_pause == "0") and
        ($z["scrub-pause"].after.scan.scrub_pause != "0") and
        ($z["scrub-resume"].after.scan | .scrub_pause == "0" and .start_time == $z["scrub-start"].after.scan.start_time) and
        ($z["scrub-stop"].after.scan.state == "CANCELED")) |
    check("refused scrub requests"; $z["scrub-stop-idle"].exit != 0 and $z["scrub-again"].exit != 0 and
        $z["scrub-pause-again"].exit != 0 and $z["option-pool"].exit != 0) |
    check("TRIM transitions"; [$z["trim-start", "trim-suspend", "trim-resume", "trim-cancel"].after.trim |
        map(.trim_state) | unique] == [["ACTIVE"], ["SUSPENDED"], ["ACTIVE"], ["CANCELED"]]) |
    check("cancelling an idle TRIM fails"; $z["trim-cancel-idle"].exit != 0);
