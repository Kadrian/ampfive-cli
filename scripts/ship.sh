#!/bin/bash

# Releases the version in Cargo.toml: universal macOS binary -> GitHub release
# -> Homebrew formula in the tap. `--dry-run` stops before anything is pushed.

set -euo pipefail
cd "$(dirname "$0")/.."

repo=Kadrian/ampfive-cli
tap=Kadrian/homebrew-tap
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
tag="v$version"
tarball="ampfive-$version-macos.tar.gz"
out=$(mktemp -d)
dry_run=${1:-}

if [ "$dry_run" != "--dry-run" ]; then
  [ -z "$(git status --porcelain)" ] || { echo "commit your changes first" >&2; exit 1; }
  if git rev-parse -q --verify "refs/tags/$tag" >/dev/null; then
    echo "$tag exists already, bump the version in Cargo.toml" >&2
    exit 1
  fi
fi

cargo test --locked
targets=(aarch64-apple-darwin x86_64-apple-darwin)
rustup target add "${targets[@]}"
for target in "${targets[@]}"; do
  # The remap keeps the home directory, and with it the user name, out of
  # the paths rustc bakes into the binary.
  CARGO_TARGET_DIR=target RUSTFLAGS="--remap-path-prefix=$HOME=~" \
    cargo build --release --locked --target "$target"
done
lipo -create -output "$out/ampfive" target/*-apple-darwin/release/ampfive
codesign --force --sign - "$out/ampfive"
cp LICENSE "$out/"
tar -czf "$out/$tarball" -C "$out" ampfive LICENSE

cat > "$out/ampfive.rb" <<EOF
class Ampfive < Formula
  desc "Hierarchical todo list for the terminal: TUI and CLI in one binary"
  homepage "https://github.com/$repo"
  url "https://github.com/$repo/releases/download/$tag/$tarball"
  version "$version"
  sha256 "$(shasum -a 256 "$out/$tarball" | cut -d' ' -f1)"
  license "MIT"

  depends_on :macos

  def install
    bin.install "ampfive"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/ampfive --version")
  end
end
EOF

if [ "$dry_run" = "--dry-run" ]; then
  echo "dry run, nothing pushed: $out/$tarball, $out/ampfive.rb"
  exit 0
fi

git tag "$tag"
git push origin HEAD "$tag"
gh release create "$tag" "$out/$tarball" --repo "$repo" --title "$tag" --generate-notes

gh repo clone "$tap" "$out/tap" -- --depth 1
mkdir -p "$out/tap/Formula"
cp "$out/ampfive.rb" "$out/tap/Formula/"
git -C "$out/tap" add Formula/ampfive.rb
git -C "$out/tap" commit -m "ampfive $version"
git -C "$out/tap" push

echo "released $tag: brew install kadrian/tap/ampfive"
