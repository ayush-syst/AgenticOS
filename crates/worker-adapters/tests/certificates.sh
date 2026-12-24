#!/bin/sh
# Makes certificates.pem for the test in src/web.rs, in Git Bash. The key protects nothing.
set -e
cd "$(dirname "$0")"
t=$(mktemp -d)
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -keyout "$t/key" -out "$t/office" -days 36500 -subj "//CN=Test office" 2>/dev/null
make() { # name, first day, last day
  openssl req -new -key "$t/key" -subj "//CN=test" -out "$t/ask" 2>/dev/null
  printf 'subjectAltName=DNS:%s\nbasicConstraints=critical,CA:FALSE\n' "$1" > "$t/more"
  openssl x509 -req -in "$t/ask" -CA "$t/office" -CAkey "$t/key" -not_before "$2" -not_after "$3" -extfile "$t/more" 2>/dev/null
}
{
  echo "Only for a test. The key protects nothing. Made by certificates.sh."
  cat "$t/office"
  make localhost 20200101000000Z 21200101000000Z
  make other.example 20200101000000Z 21200101000000Z
  make localhost 20200101000000Z 20210101000000Z
  cat "$t/key"
} > certificates.pem
rm -r "$t"
