#!/usr/bin/env bash
# Prints the license texts of all third-party software compiled into the plugin: the crates
# of every release target (without build-time crates such as proc macros) and the Rust
# standard library. Required by the licenses of those dependencies (ADR 0004 of Runnel).
# Fails if a crate has no license file. Needs jq.
set -euo pipefail

cd "$(dirname "$0")/.."
name=$(basename "$(ls ./*.plugin.yaml)" .plugin.yaml)
targets=${TARGETS:-"x86_64-pc-windows-msvc x86_64-unknown-linux-musl"}

cat <<HEADER
Third-party software notices for the Runnel plugin $name
$(printf '=%.0s' $(seq 1 $((44 + ${#name}))))

The plugin includes the following third-party software. Their license texts follow.
HEADER

# Plain text for the names (CI sets CARGO_TERM_COLOR=always, which colors cargo tree).
export CARGO_TERM_COLOR=never
metadata=$(cargo metadata --format-version 1 --locked)
own=$(jq -r '.resolve.root' <<<"$metadata")
# Union of the crates of all release targets (some are platform-specific).
for t in $targets; do
	cargo tree --locked -e normal,no-proc-macro --target "$t" --prefix none --format '{p}' | sed 's/ (.*//; s/ (\*)$//'
done | sort -u | while read -r crate version; do
	[[ -z "$crate" ]] && continue
	dir=$(jq -r --arg n "$crate" --arg v "${version#v}" \
		'.packages[] | select(.name == $n and .version == $v) | .manifest_path' <<<"$metadata" | xargs dirname)
	id=$(jq -r --arg n "$crate" --arg v "${version#v}" '.packages[] | select(.name == $n and .version == $v) | .id' <<<"$metadata")
	[[ "$id" == "$own" ]] && continue
	license=$(jq -r --arg n "$crate" --arg v "${version#v}" '.packages[] | select(.name == $n and .version == $v) | .license // "unknown"' <<<"$metadata")
	printf '\n\n--------------------------------------------------------------------------------\n'
	printf '%s %s (%s)\n' "$crate" "$version" "$license"
	printf -- '--------------------------------------------------------------------------------\n\n'
	found=0
	# License files at the top of the crate and one level below (e.g. assets/LICENSE_FOXIT of
	# hayro-interpret for the fonts it embeds), but no source files.
	while IFS= read -r f; do
		[[ "$f" == "$dir"/* && "$(dirname "$f")" != "$dir" ]] && printf '[%s]\n' "${f#"$dir"/}"
		cat "$f"
		echo
		found=1
	done < <(find "$dir" -maxdepth 2 -type f \( -iname 'LICEN[CS]E*' -o -iname '*_LICEN[CS]E*' -o -iname 'COPYING*' -o -iname 'NOTICE*' \) \
		! -name '*.rs' ! -path "$dir/src/*" ! -path "$dir/tests/*" | sort)
	# A crate without a license file: the text from its repository, kept in licenses/<crate>.txt.
	if [[ $found -eq 0 && -f "licenses/$crate.txt" ]]; then
		printf '[licenses/%s.txt of plugin-%s]\n' "$crate" "$name"
		cat "licenses/$crate.txt"
		found=1
	fi
	if [[ $found -eq 0 ]]; then
		echo "ERROR: no license file found for $crate $version" >&2
		exit 1
	fi
done

sysroot=$(rustc --print sysroot)
printf '\n\n--------------------------------------------------------------------------------\n'
printf 'Rust standard library %s (MIT OR Apache-2.0), Copyright (c) The Rust Project Contributors\n' "$(rustc --version | cut -d' ' -f2)"
printf -- '--------------------------------------------------------------------------------\n\n'
cat "$sysroot/share/doc/rust/licenses/MIT.txt"
