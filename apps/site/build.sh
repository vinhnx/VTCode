#!/usr/bin/env bash
# Build the website into dist/. Needs only Bun.
set -euo pipefail
cd "$(dirname "$0")"
rm -rf dist
bun build ./index.html --outdir dist --minify
bun ./inline-css.ts
cp -R public/companion public/social.png public/still.jpg public/lucide-license.txt dist/
