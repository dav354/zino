## 1. Move to Python

- [x] 1.1 Port the jq checks and compare both versions on randomly changed fixtures.
- [x] 1.2 Port the runner and the end-to-end guest without changing what they test.
- [x] 1.3 Run every scenario with the new runner. The shell version no longer passed `e2e`; see the [evidence](evidence.md).
- [x] 1.4 Update the lab guide, `just check`, the smoke workflow and links.

## 2. Prepared image

- [x] 2.1 Build and cache the image, and remove package installation from the scenarios.
- [x] 2.2 Run every scenario from the image and record the times.

## 3. Independent scenarios

- [x] 3.1 Split the end-to-end run into scenarios that each start from a fresh guest.
- [x] 3.2 Allow several scenarios at once with separate host ports.

## 4. Tooling and acceptance

- [x] 4.1 Format and lint Python with `ruff`.
- [x] 4.2 Format and lint the remaining shell scripts with `shfmt` and `shellcheck` in `treefmt`.
- [x] 4.3 Carry over harness changes made for the lifecycle acceptance, repeat the full run and request review.
- [x] 4.4 After merge, archive the change and add its baseline spec.
