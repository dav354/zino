# CLI preview design

**Proposed for review.** The browser previews are built in the web handlers today. Move the reading, planning and refusal logic into one function per operation that returns a preview or a refusal, and render it as HTML or terminal text. Both must refuse the same inputs with the same reasons.

## Commands

```text
zfsui plan scrub.start|scrub.pause|scrub.stop|trim.start|trim.suspend|trim.cancel POOL
zfsui plan snapshot DATASET@NAME [--recursive]
zfsui plan set DATASET PROPERTY=VALUE
zfsui plan inherit DATASET PROPERTY
```

Operation names match the helper's. Arguments are validated as in the browser before any reading. A preview prints the target, effect lines, explanation, native command and the grant Apply would need, for example `sudo zfsui helper --datasets tank/media`. It cannot know which helper runs and says so.

| Exit | Meaning                                                  |
| ---- | -------------------------------------------------------- |
| 0    | The change is possible now                               |
| 1    | A required reading failed                                |
| 2    | Usage error                                              |
| 3    | Refused: the change is not possible in the current state |

Output follows the sanitizing rules of the monitoring commands. Refusals go to stderr. The command refuses root like `status` and never reads the helper socket, so nothing it prints depends on privileges.

## Open questions

- Should a refused preview still print the current state on stdout?
- Is the `op.name` form (`scrub.pause`) acceptable for people, or should the CLI use `scrub pause`?
