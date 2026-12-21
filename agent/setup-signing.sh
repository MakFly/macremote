#!/bin/sh
# Creates, once, the self-signed "MacRemote Signing" code-signing identity used by build.sh.
# It lives in its own keychain (signing/), with a random password stored next to it:
# the login keychain and the user's password are never touched.
#
# Why: macOS ties Screen Recording / input permissions to the app's signature. With an
# ad-hoc signature every rebuild looks like a new app and the permissions must be granted
# again; with a stable certificate they survive rebuilds.
set -e
cd "$(dirname "$0")"
mkdir -p signing && chmod 700 signing && cd signing
KC="$PWD/macremote-signing.keychain-db"

if [ -f "$KC" ] && [ -f cert.pem ]; then
  echo "signing identity already exists:"
  security find-identity -p codesigning "$KC" | grep "MacRemote Signing" || true
  exit 0
fi

[ -f pass ] || { openssl rand -hex 24 > pass; chmod 600 pass; }
PASS=$(cat pass)
openssl req -x509 -newkey rsa:2048 -keyout key.pem -out cert.pem -days 3650 -nodes \
  -subj "/CN=MacRemote Signing" \
  -addext "keyUsage=critical,digitalSignature" \
  -addext "extendedKeyUsage=critical,codeSigning"
chmod 600 key.pem
openssl pkcs12 -export -inkey key.pem -in cert.pem -out id.p12 -passout pass:"$PASS" -name "MacRemote Signing"
security create-keychain -p "$PASS" "$KC"
security set-keychain-settings "$KC"
security unlock-keychain -p "$PASS" "$KC"
security import id.p12 -k "$KC" -P "$PASS" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$PASS" "$KC" >/dev/null
rm -f id.p12
# "CSSMERR_TP_NOT_TRUSTED" below is expected: codesign does not need a trusted certificate.
security find-identity -p codesigning "$KC"
