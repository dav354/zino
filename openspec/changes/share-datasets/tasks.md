# Tasks

One pull request per section. Each ends with fixtures, guest scenarios with a second machine, browser tests and updated docs.

## 1. See shares

- [ ] 1.1 Read exports, active exports, the Samba configuration and `sharenfs` and `sharesmb`; detect the packages.
- [ ] 1.2 Match paths to datasets and tell apart managed, OpenZFS, external and conflicting shares.
- [ ] 1.3 Add **Shares** to the tree and **Sharing** to the dataset.

## 2. NFS exports and the draft

- [ ] 2.1 Add `--shares`, the typed request and the owned file with restoring.
- [ ] 2.2 Add the draft with its bar, review, apply and discard.
- [ ] 2.3 Add the export form with explanations and warnings.
- [ ] 2.4 Set owner, group and mode of the top directory.
- [ ] 2.5 Share again after unlocking, and refuse to destroy a filesystem with a managed share.

## 3. SMB shares and accounts

- [ ] 3.1 Add the include check and the owned file with the check of the whole configuration.
- [ ] 3.2 Add the share form with access per account and group.
- [ ] 3.3 Add `--smb-users`, the account list and passwords at Apply.
- [ ] 3.4 Show connections and disconnect changed shares.

## 4. Finish

- [ ] 4.1 Reboot, remove Zino and reach both shares from the second machine, also on Ubuntu and Proxmox VE.
- [ ] 4.2 Record the evidence, update the docs and archive the change.
