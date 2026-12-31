set default-list
set working-directory := '..'

machine := 'nix develop .#lab --command tests/vm/machine.py'

[doc('Start it and install the working tree; the first time creates it')]
up:
    {{ machine }} up

[doc('Throw away every change in it, then the same as up')]
reset:
    {{ machine }} reset

[doc('Shut it down')]
stop:
    {{ machine }} stop

[doc('Say whether and where it runs')]
status:
    {{ machine }} status

[doc('Open a shell in it or run a command there')]
[positional-arguments]
ssh *command:
    {{ machine }} ssh "$@"
