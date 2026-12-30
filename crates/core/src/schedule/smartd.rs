//! What `smartd.conf` tells `-s` to do.

/// The schedule of every line. `smartd` reads none after `DEVICESCAN`.
pub fn self_tests(text: &str) -> Vec<String> {
    let text = text.replace("\\\n", " ");
    let mut tests = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default();
        let mut words = line.split_whitespace();
        let scans = line.trim_start().starts_with("DEVICESCAN");
        if words.any(|word| word == "-s") {
            tests.extend(words.next().map(describe));
        }
        if scans {
            break;
        }
    }
    tests
}

/// `short daily at 02:00, long on Saturday at 03:00`, or the expression itself if any part of it
/// is not a plain date.
fn describe(expression: &str) -> String {
    let inner = expression
        .strip_prefix('(')
        .and_then(|e| e.strip_suffix(')'));
    let parts = inner.unwrap_or(expression).split('|').map(plain);
    let parts = parts.collect::<Option<Vec<_>>>();
    parts.map_or_else(|| expression.to_owned(), |parts| parts.join(", "))
}

/// One test such as `L/../../6/03`: its kind, month, day, day of the week and hour.
fn plain(test: &str) -> Option<String> {
    let fields: Vec<_> = test.split('/').collect();
    let [kind, "..", day, weekday, hour] = fields[..] else {
        return None;
    };
    let kind = match kind {
        "S" => "short",
        "L" => "long",
        "C" => "conveyance",
        "O" => "offline",
        _ => return None,
    };
    let number = |text: &str, last: u8| {
        let digits = text.len() == 2 && text.bytes().all(|b| b.is_ascii_digit());
        text.parse::<u8>().ok().filter(|n| digits && *n <= last)
    };
    let hour = number(hour, 23)?;
    let when = match (day, weekday) {
        ("..", ".") => "daily".into(),
        ("..", weekday) => {
            let names = [
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
                "Sunday",
            ];
            let index = names
                .iter()
                .zip(1..)
                .find(|(_, n)| *weekday == n.to_string());
            format!("on {}", index?.0)
        }
        (day, ".") => format!(
            "on day {} of the month",
            number(day, 31).filter(|n| *n > 0)?
        ),
        _ => return None,
    };
    Some(format!("{kind} {when} at {hour:02}:00"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lines_that_smartd_reads_schedule_tests() {
        let text = "# -s (L/01/./6/03)\n/dev/sda -a \\\n -s (S/../.././02) -m root\n\
                    DEVICESCAN -d removable -m root\n/dev/sdb -a -s (L/../../6/03)\n";
        assert_eq!(self_tests(text), ["short daily at 02:00"]);
    }

    #[test]
    fn plain_dates_are_put_into_words_and_others_stay() {
        for (expression, words) in [
            (
                "(S/../.././02|L/../../6/03)",
                "short daily at 02:00, long on Saturday at 03:00",
            ),
            ("L/../15/./23", "long on day 15 of the month at 23:00"),
            ("(C/../../7/00)", "conveyance on Sunday at 00:00"),
            ("O/../.././05", "offline daily at 05:00"),
        ] {
            assert_eq!(describe(expression), words);
        }
        for expression in [
            "(S/../.././02|L/../../[26]/03)",
            "(S/../.././(02|14))",
            "(L/01/01/./03)",
            "(L/../01/1/03)",
            "(S/../.././..)",
            "(S/../.././24)",
            "(S/../.././2)",
            "(S/../.././+2)",
            "(L/../00/./03)",
            "(L/../../8/03)",
            "(L/../../6/03:001-004)",
            "(n/../../6/03)",
            "(S/../.././02",
        ] {
            assert_eq!(describe(expression), expression);
        }
    }
}
