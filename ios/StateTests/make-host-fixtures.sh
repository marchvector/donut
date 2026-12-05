#!/usr/bin/env bash
# Writes ios/StateTests/fixtures/hosts-<commit>.json: the bytes HostStore saved at each commit
# that changed the saved Host format, made by compiling that commit's own Host type and encoding
# the same two hosts with it (as much of them as that version had). Run it when Host's saved
# format changes, with the new commit added, and commit the new fixture with a check in main.swift.
#   6964a35  first format: id name host port user home? pin? startCommand?
#   303857a  + useMosh
#   af0ace1  + coreId (unchanged since)
set -euo pipefail
cd "$(dirname "$0")/../.."
out=ios/StateTests/fixtures; mkdir -p "$out"
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
for c in 6964a35 303857a af0ace1; do
  # remove(atOffsets:) is from SwiftUI, which the app imports elsewhere.
  { echo "import SwiftUI"; git show "$c:ios/Donut/Hosts/HostStore.swift"; } > "$work/HostStore.swift"
  case $c in
    6964a35) make='Host(id: a, name: "studio mac", host: "studio.tail1234.ts.net", port: 22, user: "tyler", home: "/Users/tyler", pin: "SHA256:Zm9vYmFyYmF6cXV4Zm9vYmFyYmF6cXV4Zm9vYmFyYmE", startCommand: "hc"),
              Host(id: b, name: "pi", host: "10.0.0.7", port: 2222, user: "pi", home: nil, pin: nil, startCommand: nil)' ;;
    *) make='Host(id: a, name: "studio mac", host: "studio.tail1234.ts.net", port: 22, user: "tyler", home: "/Users/tyler", pin: "SHA256:Zm9vYmFyYmF6cXV4Zm9vYmFyYmF6cXV4Zm9vYmFyYmE", startCommand: "hc"),
        Host(id: b, name: "pi", host: "10.0.0.7", port: 2222, user: "pi", useMosh: false)' ;;
  esac
  core=''; [[ $c == 6964a35 || $c == 303857a ]] || core='hosts[0].coreId = "core-7f3a"'
  cat > "$work/main.swift" <<EOF
import Foundation
struct HostTarget { init(host: String, port: UInt16, user: String, hostKeyPin: String?) {} }
let a = UUID(uuidString: "0D5E1A52-7C3B-4E8B-9A11-2B7F3C4D5E6F")!, b = UUID(uuidString: "9F8E7D6C-5B4A-4392-8170-6F5E4D3C2B1A")!
var hosts = [$make]
$core
FileHandle.standardOutput.write(try JSONEncoder().encode(hosts))
EOF
  swiftc -o "$work/gen" "$work/HostStore.swift" "$work/main.swift"
  "$work/gen" > "$out/hosts-$c.json"
  echo "$out/hosts-$c.json"
done
