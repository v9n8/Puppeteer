#!/usr/bin/env bash
# Create the self-signed code-signing certificate the release workflow signs the
# macOS app with when no Apple Developer ID is set up (see docs/release.md).
#
# Usage: ./scripts/macos-signing-cert.sh <out-dir>
#
# Writes into <out-dir> (created, mode 700; must not already hold a certificate):
#   puppeteer-signing.p12          certificate + private key
#   puppeteer-signing.p12.base64   the same, base64, for the MACOS_CERTIFICATE secret
#   puppeteer-signing.password     the .p12 password, for MACOS_CERTIFICATE_PASSWORD
# Keep the folder: a release signed with a new certificate is a new app to
# macOS, so every user grants its permissions (Full Disk Access, ...) again.
set -euo pipefail

if [[ $# -ne 1 || "$1" == "-h" || "$1" == "--help" ]]; then
  sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'
  exit 1
fi

# The release workflow passes this name to codesign as the signing identity.
name="Puppeteer Self-Signed"
out="$1"
p12="$out/puppeteer-signing.p12"

if [[ -e "$p12" ]]; then
  echo "error: $p12 already exists; replacing it changes the app's identity" >&2
  exit 1
fi
mkdir -p "$out"
chmod 700 "$out"
umask 077

# LibreSSL ships with macOS and writes a .p12 that `security import` reads;
# OpenSSL 3+ defaults to algorithms older macOS releases reject.
ssl=/usr/bin/openssl
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

cat >"$tmp/cert.cnf" <<EOF
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = $name
[ext]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
subjectKeyIdentifier = hash
EOF

"$ssl" req -x509 -newkey rsa:2048 -nodes -days 7300 -sha256 \
  -config "$tmp/cert.cnf" -keyout "$tmp/key.pem" -out "$tmp/cert.pem" 2>/dev/null
"$ssl" rand -base64 24 | tr -d '\n' >"$out/puppeteer-signing.password"
"$ssl" pkcs12 -export -name "$name" -inkey "$tmp/key.pem" -in "$tmp/cert.pem" \
  -out "$p12" -passout "file:$out/puppeteer-signing.password"
base64 <"$p12" | tr -d '\n' >"$p12.base64"

"$ssl" x509 -in "$tmp/cert.pem" -noout -subject -enddate -fingerprint -sha1
echo
echo "Set the repo secrets (values are read from the files, never printed):"
echo "  gh secret set MACOS_CERTIFICATE < \"$p12.base64\""
echo "  gh secret set MACOS_CERTIFICATE_PASSWORD < \"$out/puppeteer-signing.password\""
