#!/usr/bin/env bash
# Pack target/release/zino with all licences as target/zino_VERSION_ARCH.deb, without root.
# Needs build-essential, debhelper and libpam0g-dev, for the licences also the Rust component rust-src.
set -euo pipefail
export LC_ALL=C
cd "$(dirname "$0")/.."

rust=$(rustc --print sysroot)
mkdir -p target/licenses
RUST_SRC_PATH="$rust/lib/rustlib/src/rust/library" python3 .github/notices.py >target/licenses/LICENSES-crates.txt
cp "$rust/share/doc/rust/COPYRIGHT-library.html" target/licenses/LICENSES-rust.html

version=$(cargo metadata --locked --no-deps --format-version 1 | jq -r '.packages[] | select(.name == "zino").version')
# In Debian's order a tilde comes before the release, as the hyphen does in SemVer.
package=${version/-/\~}
cat >debian/changelog <<END
zino ($package) unstable; urgency=medium

  * See $(sed -n 's/^Homepage: //p' debian/control)/releases/tag/v$version

 -- $(sed -n 's/^Maintainer: //p' debian/control)  $(date --utc --date="@$(git log -1 --format=%ct)" '+%a, %d %b %Y %T +0000')
END
dpkg-buildpackage --build=binary --no-sign
# dpkg always writes beside the source. GitHub would change a tilde in a file name.
for file in ../zino_"$package"_*; do
    name=${file##*/}
    mv "$file" "target/${name/\~/-}"
done
