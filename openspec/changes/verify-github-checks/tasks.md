## 1. GitHub smoke

- [ ] 1.1 Wait for maintainer-approved GitHub setup and permission to run checks. Review trigger permissions and pinned actions before remote use.
- [ ] 1.2 Verify push and pull request runs and failure propagation. Record revision, job results and links in `evidence.md`.

## 2. Guest isolation

- [ ] 2.1 Review runner assignment restrictions, selected revision, ephemeral isolation, KVM, cleanup and log retention with the maintainer. Stop if untrusted workflows can reach the runner.
- [ ] 2.2 Only after approval, add the guest job. Test the trust gate without exposing the runner to untrusted code. Verify success, missing capability, incomplete report and cleanup on failure.
- [ ] 2.3 Run local checks, record scenario evidence and update CI and lab documentation. Request review; after merge archive and update the baseline and links.
