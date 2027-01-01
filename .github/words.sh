#!/bin/bash
# words.sh <folder>: brings the lists of English words for the spelling in the browser, and their licence.
set -euo pipefail
bring() { # our name, package, version, what it has to be
  curl -fsSL --retry 3 -o /tmp/words.tgz "https://registry.npmjs.org/$2/-/$2-$3.tgz"
  echo "$4  /tmp/words.tgz" | sha256sum -c --quiet
  rm -rf /tmp/words; mkdir /tmp/words; tar -xzf /tmp/words.tgz -C /tmp/words
  cp /tmp/words/package/index.dic "$OUT/words-$1.txt"
  cp /tmp/words/package/index.aff "$OUT/words-$1-rules.txt"
  cp /tmp/words/package/license "$OUT/words-$1-license.txt"
}
OUT=$1
bring us dictionary-en 4.0.0 160cba5e6c0230d43d70b0c929e498566ff2c3c4bcf840318d98ce28e31ee756
bring gb dictionary-en-gb 3.0.0 67b3ac7f78c31408927b9e4e4f55bbd6a338ae6596a5c09bd937e471694fa218
