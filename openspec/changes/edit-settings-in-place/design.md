# Design

## One field, two places

`view/setting.rs` holds a value of a table and its field. **Edit** at the end of a row is a link to an ordinary page. With scripts, HTMX asks for that page with the cell of the value as its target, and the server answers with the cell alone: the value and the field over it. Saving posts the same form to the same handler in both cases, so there is one validation. A saved change answers with the new cell and the bars of the drafts. The limits of the ARC stand in two tables, so their answer also brings the other cell.

The field and its hint lie over the table and take no room, so neither rows nor columns move. A small script only does what the server cannot: focus, the double click, Escape, Enter in a selection, and leaving. An unchanged field closes when the focus leaves it. A changed one stays with its text until Enter, **Save in the draft** or Escape, so nothing is saved or lost by a click elsewhere.

Whatever needs more room than a cell, such as a missing helper, opens in the dialog.

## A draft of its own for the NFS server

The settings do not join the draft of the shares. They are one plan with a restart, and that plan names the exports that begin or end with the restart. In a common draft, applying the exports would change exactly this part, so the settings would need a second plan after the first half was applied, and a result for "exports done, settings refused". With two drafts each review is complete, and the existing recheck answers when both change: if the applied exports change what the restart does, the settings are shown for review again instead of being applied.

A draft holds single settings, not the whole file. A review adds them to what counts after the next restart, so a change by hand in between is kept.
