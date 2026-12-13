#!/usr/bin/env bash
# Build the BPN plugin and stage a ready-to-install plugin folder:
#   <stage>/com.opencadstudio.bpn/{plugin.toml, libopencad_bpn.so|.dylib|opencad_bpn.dll}
#
#   bash plugins/opencad-bpn/tools/stage.sh <stage directory> [--debug] [--install]
#
# --install copies the folder into OpenCADStudio's user plugins directory
# (same place the Plugin Manager installs to; OCS_PLUGINS_DIR overrides it).
# Build with the same Rust toolchain as your OpenCADStudio binary: the host
# refuses plugins built with another compiler or CAD codec.
set -euo pipefail

if [[ $# -lt 1 ]]; then
  echo "usage: $0 <stage directory> [--debug] [--install]" >&2
  exit 2
fi
stage_root=$(mkdir -p "$1" && cd "$1" && pwd)
shift
profile=release
install=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --debug) profile=debug; shift ;;
    --install) install=1; shift ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

plugin_dir=$(cd "$(dirname "$0")/.." && pwd)
ocs_repo=$(cd "$plugin_dir/../.." && pwd)
cd "$plugin_dir"
args=(build --locked)
[[ $profile == release ]] && args+=(--release)
cargo "${args[@]}"

case "$(uname -s)" in
  Darwin) library="libopencad_bpn.dylib" ;;
  Linux) library="libopencad_bpn.so" ;;
  MINGW*|MSYS*|CYGWIN*) library="opencad_bpn.dll" ;;
  *) echo "unsupported platform" >&2; exit 2 ;;
esac
target_dir="${CARGO_TARGET_DIR:-$plugin_dir/target}"
source_library="$target_dir/$profile/$library"
[[ -f $source_library ]] || { echo "build did not produce $source_library" >&2; exit 1; }

stage="$stage_root/com.opencadstudio.bpn"
mkdir -p "$stage"
cp "$source_library" "$stage/$library"

rustc_version=$(rustc --version)
# The CAD codec source the host was built with, from the host's Cargo.lock.
acadrust_source=$(awk '
  /^\[\[package\]\]/ { name=""; next }
  /^name = "(acadrust|opencadcodec)"$/ { name="codec"; next }
  name=="codec" && /^source = / { gsub(/^source = "|"$/, ""); print; exit }
' "$ocs_repo/Cargo.lock")
[[ -n $acadrust_source ]] || { echo "could not find the acadrust source in $ocs_repo/Cargo.lock" >&2; exit 1; }
sed -e "s|__RUSTC_VERSION__|$rustc_version|" -e "s|__ACADRUST_SOURCE__|$acadrust_source|" plugin.toml > "$stage/plugin.toml"
if grep -q "__" "$stage/plugin.toml"; then
  echo "unresolved placeholder in plugin.toml" >&2
  exit 1
fi
echo "Staged $stage"

if [[ $install == 1 ]]; then
  # The folder OpenCADStudio reads, found the way it finds it: a variable
  # that is set counts even when empty.
  if [[ -n ${OCS_PLUGINS_DIR+set} ]]; then
    [[ -n $OCS_PLUGINS_DIR ]] || { echo "OCS_PLUGINS_DIR is set but empty, so OpenCADStudio loads no plugins; unset it or name a folder" >&2; exit 1; }
    dest="$OCS_PLUGINS_DIR"
  else
    case "$(uname -s)" in
      Darwin) dest="$HOME/Library/Application Support/OpenCADStudio/plugins" ;;
      MINGW*|MSYS*|CYGWIN*) dest="$(cygpath -u "$APPDATA")/OpenCADStudio/plugins" ;;
      *)
        if [[ -n ${XDG_CONFIG_HOME+set} && -z $XDG_CONFIG_HOME ]]; then
          echo "XDG_CONFIG_HOME is set but empty, so OpenCADStudio looks in OpenCADStudio/plugins under the folder it is started from; unset it or name a folder" >&2
          exit 1
        fi
        dest="${XDG_CONFIG_HOME:-$HOME/.config}/OpenCADStudio/plugins" ;;
    esac
  fi
  mkdir -p "$dest"
  rm -rf "$dest/com.opencadstudio.bpn"
  cp -R "$stage" "$dest/"
  echo "Installed into $dest/com.opencadstudio.bpn — restart OpenCADStudio and type BPNHELP."
fi
