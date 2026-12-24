#!/usr/bin/env bash
# Build the website into dist/. Needs only Bun.
set -euo pipefail
cd "$(dirname "$0")"
rm -rf dist
bun build ./index.html --outdir dist --minify
cp -R public/companion public/social.jpg public/still.jpg public/lucide-license.txt dist/
