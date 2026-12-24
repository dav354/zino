# Evidence

Maps each scenario to its tests. **Guest** ran in disposable virtual machines, **browser** uses the invented NAS.

## 1. Permissions of a filesystem

| Scenario            | Test                                                                                                                |
| ------------------- | ------------------------------------------------------------------------------------------------------------------- |
| Limited by the mask | Fixture only: `unusual_entries_stay_and_a_mask_takes_nothing_back`                                                  |
| Unknown number      | Fixture only: `unusual_entries_stay_and_a_mask_takes_nothing_back`                                                  |
| Two writers         | Guests `e2e-smb` and `e2e-nfs`, both locally and over the network                                                   |
| ACLs are off        | Guests `e2e-smb` and `e2e-nfs`, `acls_are_turned_on_where_the_review_said`                                          |
| Changed meanwhile   | `a_directory_changes_only_from_the_reviewed_state`, `the_owner_of_a_top_directory_changes_only_where_it_is_mounted` |

## 2. Existing files

| Scenario               | Test                                                                                                                           |
| ---------------------- | ------------------------------------------------------------------------------------------------------------------------------ |
| Stay in the filesystem | Guests `e2e-smb` and `e2e-nfs` with a link and a mounted `tmpfs`, `everything_inside_follows_the_top_directory`                |
| Stopped job            | Not in a guest: `a_change_of_permissions_can_be_stopped` stops the job, `everything_inside_follows_the_top_directory` the walk |

A file that disappears during the walk is covered only by a unit test of the single step.

## 3. Accounts and groups

| Scenario             | Test                                                                                              |
| -------------------- | ------------------------------------------------------------------------------------------------- |
| System group         | `a_request_past_serve_gets_no_way_to_root`, `a_refused_change_leads_back_to_its_form`             |
| Name that means root | `a_request_past_serve_gets_no_way_to_root`, `only_new_names_and_groups_of_people_can_change`      |
| Name in use          | `a_refused_change_leads_back_to_its_form`. No guest had an account source besides the local files |

Guest `e2e-smb` creates an account and a group with the native commands, joins them and checks the number, the login shell, the locked password and the missing home directory. Browser `shares.spec.js` also removes a member.

## 4. Runs

On 2026-12-24 the guests `e2e-smb` and `e2e-nfs` passed on Debian 13, Ubuntu 26.04 and Proxmox VE 9.3. Tests added after that changed no program code.

`cargo mutants` changed 460 places of this diff. The tests now miss 8 of them:

- Three calls that walk the files of a mounted filesystem. The guests cover them.
- Two flags for opening a file during the walk.
- The comparison of a reviewed account change in `serve`. The helper compares again and refuses it.
- Two match arms in `serve` whose fallback gives the same or a stricter answer.
