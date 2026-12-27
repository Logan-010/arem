#!/usr/bin/env bash
set -euo pipefail

# Use the installed executables, with no dependency on a workspace target directory.
aremc=$1
aremgo=$2
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export CARGO_NET_OFFLINE=true

# The installed tool must supply Std's Rust crates without a Cargo cache or
# source replacement configuration in the consuming project.
cd "$work"
"$aremgo" new std-offline
(
    cd std-offline
    export CARGO_HOME="$work/empty-cargo-home"
    test "$("$aremgo" run)" = "Hello, Arem!"
)

mkdir -p "$work/Library/src" "$work/host/src"
cat > "$work/Library/Aremgo.toml" <<'EOF'
[package]
name = "library"
EOF
printf 'pub let value (_ : Unit) = 41i32\n' > "$work/Library/src/Number.arem"
git -C "$work/Library" init -q -b main
git -C "$work/Library" add .
git -C "$work/Library" -c user.name=Arem -c user.email=arem@example.invalid commit -qm original

cat > "$work/host/Cargo.toml" <<'EOF'
[package]
name = "smoke-host"
version = "0.1.0"
edition = "2024"
EOF
cat > "$work/host/src/lib.rs" <<'EOF'
pub fn increment(n: i32) -> i32 { n + 1 }
pub fn print_line(line: String) { println!("{line}"); }
EOF

cd "$work"
"$aremgo" new app
cat >> app/Aremgo.toml <<'EOF'
smoke-host = { path = "../host" }
EOF
cat >> app/Aremgo.toml <<EOF

[dependencies.Library]
git = "file://$work/Library"
branch = "main"
EOF
cat > app/src/Main.arem <<'EOF'
open Core.IO
open Library.Number
pure foreign increment : I32 -> I32 = rust "smoke_host::increment"
foreign print_line : String -> IO<Unit> = rust "smoke_host::print_line"
foreign pure macro equal = rust "core::assert_eq"
test result_is_pinned = (equal (increment (value ())) 42 : Unit)
let main =
  if increment (value ()) = 42 then print_line "Arem release smoke passed"
  else print_line "Unexpected dependency result"
EOF
printf 'let standalone = 42\n' > Standalone.arem
"$aremc" --check Standalone.arem
(
    cd app
    "$aremgo" check
    "$aremgo" build
    "$aremgo" test
    test "$("$aremgo" run)" = "Arem release smoke passed"
)

# Change the upstream branch and start with no generated artifacts or checkout cache.
printf 'pub let value (_ : Unit) = 0i32\n' > Library/src/Number.arem
git -C Library -c user.name=Arem -c user.email=arem@example.invalid commit -qam moved
mkdir clean-app
cp -R app/src app/Aremgo.toml app/Aremgo.lock clean-app/
(
    cd clean-app
    test "$("$aremgo" run)" = "Arem release smoke passed"
    cmp Aremgo.lock ../app/Aremgo.lock
)
printf 'Installed aremc and aremgo: offline Std, build, tests, and clean lockfile replay passed\n'
