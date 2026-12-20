# CLI preview design

**Reviewed; approved for implementation.** The browser previews are built in the web handlers today. Move the reading, planning and refusal logic into one function per operation that returns a preview or a refusal, and render it as HTML or terminal text. Both must refuse the same inputs with the same reasons.

## Commands

```text
zfsui plan scrub start|pause|stop POOL
zfsui plan trim start|suspend|cancel POOL
zfsui plan snapshot DATASET@NAME [--recursive]
zfsui plan set DATASET PROPERTY=VALUE
zfsui plan inherit DATASET PROPERTY
```

The two words map to the helper's operation names (`scrub pause` is `scrub.pause`). Arguments are validated as in the browser before any reading. A preview prints the target, effect lines, explanation, native command and the grant Apply would need, for example `sudo zfsui helper --datasets tank/media`. It cannot know which helper runs and says so.

| Exit | Meaning                                                  |
| ---- | -------------------------------------------------------- |
| 0    | The change is possible now                               |
| 1    | A required reading failed                                |
| 2    | Usage error                                              |
| 3    | Refused: the change is not possible in the current state |

Output follows the sanitizing rules of the monitoring commands. A refusal prints its reason on stderr and, where the browser shows one, the observed state on stdout. The command refuses root like `status` and never reads the helper socket, so nothing it prints depends on privileges.
