# 0058. Keep the error text of a failed command in a private file

**Status:** Accepted; used by [Show native errors](../../openspec/changes/show-native-errors/proposal.md)

## Context

A native write has no output pipe, because a closed pipe would break it when the helper goes away ([ADR 0030](0030-native-writes-run-to-completion.md)). Its error text is lost, and the page can only say that the command failed.

## Decision

- The helper opens an unnamed file with `O_TMPFILE` in `/run/zino`, mode `0600`, and gives it to the command as standard error. Standard output still goes nowhere.
- The command writes on if the helper ends; the kernel removes the file with the last holder.
- After a failure the helper returns at most the last 4 KiB, as text without control characters. The page shows it as a quotation below its own explanation, never instead of it.
- A command that gets a secret on its standard input returns no text. The list of these commands stands beside the commands, and a new one has to say which kind it is.
- The text goes into the answer and, for a [change in the history](0053-history-in-the-journal.md), into the journal.

## Alternatives

- **A pipe that a second process empties** survives the helper, but is one more program as root.
- **A named file** stays behind after a crash and needs a cleanup.
- **`memfd_create`** is the same without a directory, but its size counts for no file system limit.
- **Our own explanation only** cannot foresee every message of OpenZFS.

## Consequences

The text is written for a terminal and in the language of the helper, which is `C`. It can name datasets and paths that the person may see anyway. `/run` is memory, so a command that writes without end would fill it; the size is checked while waiting, and the page then says that the text was cut, but the command is not stopped.
