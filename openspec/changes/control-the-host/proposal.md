# Control the host

**Status: approved on 2026-12-30.** It builds on [ADR 0056](../../../docs/decisions/0056-host-control-grants.md).

## Why

Restarting Samba, reading why a share failed or shutting the host down needs a shell today.

## What Changes

- **Services** for storage and sharing on the Host page: state, start, stop, restart, reload and their log.
- **Power**: restart and shut down, with what is running at that moment.
- **Clock**: time zone and synchronization, with a warning if the clock is not in step.
- **Host name** with what depends on it.
- **Network** as it is: addresses, speed, gateway, name servers and the program that configures them.

Not in this change: changes to the network, firewall, packages, kernel, hardware sensors and services outside the list.

## Capabilities

### New Capabilities

- `host-control`: [Services, power, clock, name and network](specs/host-control/spec.md).

### Modified Capabilities

- `write-helper`: [Four grants](specs/write-helper/spec.md).

## Impact

Four helper options and four small operations with fixed commands. See the [tasks](tasks.md).
