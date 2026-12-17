#!/bin/bash
# Creates, once, the local code-signing identity "Verbatim Local Signing" in the login keychain.
#
# Why: an ad-hoc signature changes with every build, and macOS ties Microphone, Input Monitoring and
# Accessibility grants to it, so every `make install` silently loses them. Signed with this identity,
# every build has the same designated requirement (identifier + this certificate), and grants survive
# updates. `make app` uses the identity automatically once it exists; without it, builds stay ad hoc.
#
# What it touches: one private key and one self-signed certificate (CN "Verbatim Local Signing",
# code signing only, 10 years) in ~/Library/Keychains/login.keychain-db. Only /usr/bin/codesign is
# allowed to use the key; macOS may still ask once ("codesign wants to use key"): choose Always Allow.
# The key is generated in a private temporary directory that is deleted on exit.
# To remove it: security delete-identity -c "Verbatim Local Signing"
set -euo pipefail

if [[ ${1:-verbatim} == dictate ]]; then
    NAME="Dictate Local Signing"
    INSTALL="make install-dictate"
else
    NAME="Verbatim Local Signing"
    INSTALL="make install"
fi
KEYCHAIN="$HOME/Library/Keychains/login.keychain-db"

if security find-certificate -c "$NAME" "$KEYCHAIN" >/dev/null 2>&1; then
    echo "\"$NAME\" already exists in the login keychain."
    exit 0
fi

dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
chmod 700 "$dir"

/usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj "/CN=$NAME" \
    -addext "basicConstraints=critical,CA:false" \
    -addext "keyUsage=critical,digitalSignature" \
    -addext "extendedKeyUsage=critical,codeSigning" \
    -keyout "$dir/key.pem" -out "$dir/cert.pem" 2>/dev/null

security import "$dir/key.pem" -k "$KEYCHAIN" -t priv -T /usr/bin/codesign >/dev/null
security import "$dir/cert.pem" -k "$KEYCHAIN" -t cert >/dev/null

echo "Created \"$NAME\". Next: $INSTALL (then grant Microphone, Input Monitoring and Accessibility once)."
