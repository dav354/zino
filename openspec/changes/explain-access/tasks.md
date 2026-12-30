# Tasks

One pull request per section.

## 1. Permissions and the host itself

- [ ] 1.1 The chain of checks as pure functions: mounted, `readonly`, every directory above, owner, ACL and mask. Property tests against the existing rules.
- [ ] 1.2 The form and the answer on the **Sharing** tab, also without scripts.

## 2. SMB

- [ ] 2.1 Share active, account allowed, SMB password, read or write, and a list of the options that make the answer unknown. Check it against the manual of each supported Samba version.
- [ ] 2.2 Permissions of a share kept by Samba itself (`sharesec`): find out who may read them, else count them as unknown.

## 3. NFS

- [ ] 3.1 The options of each entry, squashing, and the number of the account.

## 4. Proof

- [ ] 4.1 Guest scenario that tries each combination from a second machine and compares.
- [ ] 4.2 Update the CLI guide, record the evidence, reconcile the baseline specs and archive the change.
